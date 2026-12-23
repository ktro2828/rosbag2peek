use std::{
    collections::HashMap,
    env,
    fs::read_to_string,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, anyhow, bail};

use crate::{
    BagReader, DefinitionEncoding, MessageDefinition, RosPeekResult,
    definition::{is_primitive, parse_ros2idl, parse_ros2msg},
};

#[derive(Debug, Clone)]
pub struct MessageSchema {
    /// Name of ROS message type, such ash `foo_msgs/msg/Foo`.
    pub type_name: String,
    /// Vector of message fields.
    pub fields: Vec<MessageField>,
}

impl TryFrom<&str> for MessageSchema {
    type Error = anyhow::Error;

    /// Performs to try converting `type_name` into `MessageSchema` by looking up the corresponding IDL file.
    ///
    /// # Arguments
    /// * `type_name` - Name of ROS message, such as `foo_msgs/msg/Foo`.
    ///
    /// # Examples
    /// ```
    /// let schema = rospeek_core::MessageSchema::try_from("std_msgs/msg/Float64").unwrap();
    /// ```
    fn try_from(type_name: &str) -> Result<Self, Self::Error> {
        let idl = find_ros_idl_path(type_name)
            .with_context(|| format!("IDL file not found for {type_name}"))?;
        parse_idl_to_schema(idl, type_name)
    }
}

#[derive(Debug, Clone)]
pub struct MessageField {
    /// Name of field.
    pub name: String,
    /// Field type
    pub field_type: FieldType,
}

impl MessageField {
    pub fn type_name(&self) -> &str {
        self.field_type.type_name()
    }

    pub fn is_iterable(&self) -> bool {
        self.field_type.is_iterable()
    }
}

#[derive(Debug, Clone)]
pub enum FieldType {
    /// Primitive or nested structures, where `T`: (type_name)
    Object(String),
    /// Sequential objects, where `sequence<T>`: (type_name)
    Sequence(String),
    /// Array objects, where `T[N]`: (type_name, length)
    Array(String, usize),
}

impl FieldType {
    fn type_name(&self) -> &str {
        match self {
            FieldType::Object(n) => n,
            FieldType::Sequence(n) => n,
            FieldType::Array(n, _) => n,
        }
    }

    fn is_iterable(&self) -> bool {
        !matches!(self, FieldType::Object(_))
    }
}

/// Schema of a message type and the ones of its dependencies.
#[derive(Debug, Clone)]
pub struct SchemaSet {
    root: Arc<MessageSchema>,
    schemas: HashMap<String, Arc<MessageSchema>>,
}

impl SchemaSet {
    /// Loads the schema of a message type.
    ///
    /// The definition embedded in the bag is used if it exists, because it is the one at the time
    /// of recording. Otherwise, the IDL file is looked up from the ROS environment.
    ///
    /// # Arguments
    /// * `reader` - The bag reader to get the embedded definition from.
    /// * `type_name` - Name of ROS message type, such as `foo_msgs/msg/Foo`.
    pub fn load(reader: &dyn BagReader, type_name: &str) -> RosPeekResult<Self> {
        match reader.message_definition(type_name)? {
            Some(definition) => Self::from_definition(&definition),
            None => MessageSchema::try_from(type_name)
                .map(Self::from)
                .with_context(|| format!("No definition of {type_name} is embedded in the bag")),
        }
    }

    /// Parses an embedded message definition, which must include all dependencies.
    pub fn from_definition(definition: &MessageDefinition) -> RosPeekResult<Self> {
        let type_name = &definition.type_name;
        let schemas = match definition.encoding {
            DefinitionEncoding::Ros2Msg => parse_ros2msg(&definition.text, type_name),
            DefinitionEncoding::Ros2Idl => parse_ros2idl(&definition.text),
        }
        .with_context(|| format!("Failed to parse the definition of {type_name}"))?;

        let schemas: HashMap<_, _> = schemas
            .into_iter()
            .map(|schema| (schema.type_name.clone(), Arc::new(schema)))
            .collect();

        for schema in schemas.values() {
            for field in &schema.fields {
                let name = field.type_name();
                // the decoder handles these types without their schemas
                let is_builtin = matches!(
                    name,
                    "builtin_interfaces/msg/Time" | "builtin_interfaces/msg/Duration"
                );
                if !is_primitive(name) && !is_builtin && !schemas.contains_key(name) {
                    bail!(
                        "Definition of {name} used in {} is missing",
                        schema.type_name
                    );
                }
            }
        }

        let root = schemas
            .get(type_name)
            .with_context(|| format!("Definition of {type_name} is missing"))?
            .clone();
        Ok(Self { root, schemas })
    }

    /// Returns the schema of the message type itself.
    pub fn root(&self) -> &MessageSchema {
        &self.root
    }

    pub(crate) fn schemas(&self) -> &HashMap<String, Arc<MessageSchema>> {
        &self.schemas
    }
}

impl From<MessageSchema> for SchemaSet {
    /// Creates a set without dependencies, which are looked up from the ROS environment on decoding.
    fn from(schema: MessageSchema) -> Self {
        let root = Arc::new(schema);
        Self {
            schemas: HashMap::from([(root.type_name.clone(), root.clone())]),
            root,
        }
    }
}

/// Performs to try looking up the corresponding IDL file.
///
/// # Arguments
/// * `type_name` - Name of ROS message type, such as `foo_msgs/msg/Foo`.
///
/// # Examples
/// ```
/// let path = rospeek_core::find_ros_idl_path("std_msgs/msg/Float64").unwrap();
///
/// let expect = rospeek_core::read_to_filepath("/opt/ros/$ROS_DISTRO/share/std_msgs/msg/Float64.idl").unwrap();
/// assert_eq!(path, expect);
/// ```
pub fn find_ros_idl_path(type_name: &str) -> Option<PathBuf> {
    let mut type_name_parts = type_name.split('/');
    let package = type_name_parts.next()?;
    let msg_or_srv = type_name_parts.next()?;
    let msg_name = type_name_parts.next()?;

    if msg_or_srv != "msg" {
        return None;
    }

    let ament_paths = env::var("AMENT_PREFIX_PATH").ok()?;
    for base_path in ament_paths.split(':') {
        let candidate = PathBuf::from(base_path)
            .join("share")
            .join(package)
            .join(msg_or_srv)
            .join(format!("{msg_name}.idl"));
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

/// Performs to try parsing IDL and convert to `MessageSchema`.
///
/// # Arguments
/// * `idl` - IDL definition in string.
/// * `type_name` - Name of ROS message type, such as `foo_msgs/msg/Foo`.
///
/// # Examples
/// ```
/// let schema = rospeek_core::parse_idl_to_schema("/opt/ros/$ROS_DISTRO/share/std_msgs/msg/Float64.idl", "std_msgs/msg/Float64").unwrap();
///
/// assert_eq!(schema.type_name, "std_msgs/msg/Float64".to_string());
/// assert_eq!(schema.fields.len(), 1);
/// assert_eq!(schema.fields[0].name, "data".to_string());
/// assert_eq!(schema.fields[0].type_name(), "double".to_string());
/// ```
pub fn parse_idl_to_schema<P: AsRef<Path>>(
    idl: P,
    type_name: &str,
) -> RosPeekResult<MessageSchema> {
    let idl_path = read_to_filepath(idl.as_ref())?;
    let idl_str = read_to_string(&idl_path)?;

    parse_ros2idl(&idl_str)?
        .into_iter()
        .find(|schema| schema.type_name == type_name)
        .with_context(|| format!("{type_name} is not defined in {}", idl_path.display()))
}

/// Reads a file path from a string, expanding any shell variables.
///
/// # Arguments
/// * `path` - The path to the file to read.
///
/// # Returns
/// A `RosPeekResult` containing the path to the file.
///
/// # Examples
/// ```
/// let filepath = rospeek_core::read_to_filepath("$HOME/Documents/example.txt").unwrap();
/// println!("Filepath: {:?}", filepath);
/// ```
pub fn read_to_filepath<P: AsRef<Path>>(path: P) -> RosPeekResult<PathBuf> {
    let path_str = path
        .as_ref()
        .to_str()
        .ok_or_else(|| anyhow!("Path contains invalid UTF-8"))?;
    let expanded = shellexpand::full(path_str)?;
    Ok(PathBuf::from(expanded.as_ref()))
}
