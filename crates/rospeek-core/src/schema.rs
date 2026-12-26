use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, bail, ensure};

use crate::{
    BagReader, DefinitionEncoding, MessageDefinition, RosPeekResult,
    definition::{MAX_DEPTH, is_primitive, normalize_type_name, parse_ros2idl, parse_ros2msg},
};

/// Returns `true` if the decoder handles the type without its schema.
fn is_builtin(type_name: &str) -> bool {
    matches!(
        type_name,
        "builtin_interfaces/msg/Time" | "builtin_interfaces/msg/Duration"
    )
}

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
            // every value needs at least one byte, otherwise broken lengths of arrays exhaust memory
            ensure!(
                !schema.fields.is_empty(),
                "{} has no fields",
                schema.type_name
            );
            for field in &schema.fields {
                ensure!(
                    !matches!(field.field_type, FieldType::Array(_, 0)),
                    "Length of {} in {} must not be 0",
                    field.name,
                    schema.type_name
                );
                let name = field.type_name();
                if !is_primitive(name) && !is_builtin(name) && !schemas.contains_key(name) {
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
        measure_depth(&root, &schemas, &mut Vec::new(), &mut HashMap::new())?;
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

/// Returns the depth of nested types from the schema, or an error if they are recursive or too deep.
///
/// # Arguments
/// * `parents` - Names of the types from the root to the parent of the schema.
/// * `depths` - Depths of the types already measured, so that shared types are visited only once.
fn measure_depth<'a>(
    schema: &'a MessageSchema,
    schemas: &'a HashMap<String, Arc<MessageSchema>>,
    parents: &mut Vec<&'a str>,
    depths: &mut HashMap<&'a str, usize>,
) -> RosPeekResult<usize> {
    let name = schema.type_name.as_str();
    if let Some(start) = parents.iter().position(|parent| *parent == name) {
        bail!(
            "Recursive types are not supported: {} -> {name}",
            parents[start..].join(" -> ")
        );
    }

    let depth = match depths.get(name) {
        Some(depth) => *depth,
        None => {
            // checked before going deeper, because this function is also recursive
            ensure_depth(parents.len() + 1)?;
            parents.push(name);
            let mut depth = 1;
            for field in &schema.fields {
                let type_name = field.type_name();
                if is_builtin(type_name) {
                    continue;
                }
                if let Some(nested) = schemas.get(type_name) {
                    depth = depth.max(1 + measure_depth(nested, schemas, parents, depths)?);
                }
            }
            parents.pop();
            depths.insert(name, depth);
            depth
        }
    };
    ensure_depth(parents.len() + depth)?;
    Ok(depth)
}

fn ensure_depth(depth: usize) -> RosPeekResult<()> {
    ensure!(
        depth <= MAX_DEPTH,
        "Types nested deeper than {MAX_DEPTH} levels are not supported"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses types of `foo_msgs`, the first of which is the root.
    fn parse<T: AsRef<str>>(types: &[(T, T)]) -> RosPeekResult<SchemaSet> {
        let separator = "=".repeat(80);
        let mut text = types[0].1.as_ref().to_string();
        for (name, fields) in &types[1..] {
            let (name, fields) = (name.as_ref(), fields.as_ref());
            text += &format!("\n{separator}\nMSG: foo_msgs/{name}\n{fields}");
        }
        SchemaSet::from_definition(&MessageDefinition {
            type_name: format!("foo_msgs/msg/{}", types[0].0.as_ref()),
            encoding: DefinitionEncoding::Ros2Msg,
            text,
        })
    }

    fn parse_idl(text: String) -> RosPeekResult<SchemaSet> {
        SchemaSet::from_definition(&MessageDefinition {
            type_name: "foo_msgs/msg/Foo".to_string(),
            encoding: DefinitionEncoding::Ros2Idl,
            text,
        })
    }

    fn error(result: RosPeekResult<SchemaSet>) -> String {
        format!("{:#}", result.unwrap_err())
    }

    /// Creates types from `T0`, each of which has two fields of the next one.
    fn chain(length: usize) -> Vec<(String, String)> {
        let fields = |i| match i + 1 == length {
            true => "uint8 x".to_string(),
            false => format!("T{0} a\nT{0} b", i + 1),
        };
        (0..length).map(|i| (format!("T{i}"), fields(i))).collect()
    }

    #[test]
    fn test_recursive_types() {
        for field in ["Foo child", "Foo[2] child", "Foo[] child"] {
            assert_eq!(
                error(parse(&[("Foo", field)])),
                "Recursive types are not supported: foo_msgs/msg/Foo -> foo_msgs/msg/Foo"
            );
        }
        // the root is not a part of the cycle
        assert_eq!(
            error(parse(&[
                ("Foo", "A a"),
                ("A", "uint8 x\nB b"),
                ("B", "A[] a")
            ])),
            "Recursive types are not supported: foo_msgs/msg/A -> foo_msgs/msg/B -> foo_msgs/msg/A"
        );

        let idl = "module foo_msgs { module msg { struct Foo { sequence<Foo> child; }; }; };";
        assert!(error(parse_idl(idl.to_string())).contains("Recursive types"));
    }

    #[test]
    fn test_shared_types() {
        // used many times, but not recursive
        parse(&[
            ("Foo", "A a\nB b\nB[] c"),
            ("A", "B b\nB c"),
            ("B", "uint8 x"),
        ])
        .unwrap();
    }

    #[test]
    fn test_depth() {
        // the number of paths doubles at every level, so that types must be visited only once
        parse(&chain(MAX_DEPTH)).unwrap();
        for length in [MAX_DEPTH + 1, 100_000] {
            assert!(error(parse(&chain(length))).contains("deeper than 64"));
        }

        // too deep only through the second field, whose type is already measured
        let mut types = chain(MAX_DEPTH - 1);
        types.insert(0, ("Foo".to_string(), "T0 a\nA b".to_string()));
        parse(&[&types[..], &[("A".to_string(), "uint8 x".to_string())]].concat()).unwrap();
        types.push(("A".to_string(), "T0 x".to_string()));
        assert!(error(parse(&types)).contains("deeper than 64"));
    }

    #[test]
    fn test_nested_idl() {
        let modules = "module a { ".repeat(100_000);
        assert!(error(parse_idl(modules)).contains("deeper than 64"));
        let sequences = format!("struct Foo {{ {}", "sequence<".repeat(100_000));
        assert!(error(parse_idl(sequences)).contains("Nested sequence"));
    }

    #[test]
    fn test_types_without_data() {
        assert!(error(parse(&[("Foo", "uint8[0] x")])).contains("must not be 0"));
        let idl = "module foo_msgs { module msg { struct Foo { }; }; };";
        assert!(error(parse_idl(idl.to_string())).contains("has no fields"));
        // `.msg` without fields is valid
        parse(&[("Foo", "")]).unwrap();
    }
}
