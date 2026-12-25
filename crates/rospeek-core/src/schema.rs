use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, bail};

use crate::{
    BagReader, DefinitionEncoding, MessageDefinition, RosPeekResult,
    definition::{is_primitive, normalize_type_name, parse_ros2idl, parse_ros2msg},
};

#[derive(Debug, Clone)]
pub struct MessageSchema {
    /// Name of ROS message type, such ash `foo_msgs/msg/Foo`.
    pub type_name: String,
    /// Vector of message fields.
    pub fields: Vec<MessageField>,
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
    pub(crate) fn type_name(&self) -> &str {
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
    /// Loads the schema of a message type from the definition embedded in the bag.
    ///
    /// # Arguments
    /// * `reader` - The bag reader to get the embedded definition from.
    /// * `type_name` - Name of ROS message type, such as `foo_msgs/msg/Foo`.
    pub fn load(reader: &dyn BagReader, type_name: &str) -> RosPeekResult<Self> {
        let definition = reader
            .message_definition(type_name)?
            .with_context(|| format!("No definition of {type_name} is embedded in the bag"))?;
        Self::from_definition(&definition)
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
            .get(&normalize_type_name(type_name)?)
            .with_context(|| format!("Definition of {type_name} is missing"))?
            .clone();
        Ok(Self { root, schemas })
    }

    /// Returns the schema of the message type itself.
    pub fn root(&self) -> &MessageSchema {
        &self.root
    }

    /// Returns whether the message starts with a stamp, which is `std_msgs/msg/Header` or a field
    /// named `stamp`. Such a stamp can be read by [`read_stamp`](crate::read_stamp).
    pub fn is_stamped(&self) -> bool {
        self.root.fields.first().is_some_and(|field| {
            let FieldType::Object(type_name) = &field.field_type else {
                return false;
            };
            type_name == "std_msgs/msg/Header"
                || (type_name == "builtin_interfaces/msg/Time" && field.name == "stamp")
        })
    }

    /// Returns the fields of a message type, which are empty for primitive types.
    pub(crate) fn fields_of(&self, type_name: &str) -> Vec<MessageField> {
        let field = |name: &str, type_name: &str| MessageField {
            name: name.to_string(),
            field_type: FieldType::Object(type_name.to_string()),
        };
        match type_name {
            // the decoder handles these types without their schemas
            "builtin_interfaces/msg/Time" | "builtin_interfaces/msg/Duration" => {
                vec![field("sec", "int32"), field("nanosec", "uint32")]
            }
            _ => self
                .schemas
                .get(type_name)
                .map(|schema| schema.fields.clone())
                .unwrap_or_default(),
        }
    }

    pub(crate) fn schemas(&self) -> &HashMap<String, Arc<MessageSchema>> {
        &self.schemas
    }
}
