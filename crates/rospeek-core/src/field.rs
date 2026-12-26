use std::{fmt, str::FromStr};

use anyhow::bail;
use serde_json::Value;

use crate::{FieldType, RosPeekResult, SchemaSet};

/// Path to a field of a message, such as `pose.position.x` or `status[0].level`.
///
/// An array without an index refers to all of its elements, such as `status.level`.
///
/// # Examples
/// ```
/// use rospeek_core::FieldPath;
/// use serde_json::json;
///
/// let message = json!({"status": [{"level": 0}, {"level": 2}]});
///
/// let path: FieldPath = "status[1].level".parse().unwrap();
/// assert_eq!(path.select(&message), Some(json!(2)));
///
/// let path: FieldPath = "status.level".parse().unwrap();
/// assert_eq!(path.select(&message), Some(json!([0, 2])));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldPath(Vec<Segment>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Segment {
    Name(String),
    Index(usize),
}

impl FromStr for FieldPath {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> RosPeekResult<Self> {
        let mut segments = Vec::new();
        for part in text.trim().split('.') {
            let (name, indices) = part.split_at(part.find('[').unwrap_or(part.len()));
            if name.is_empty() || name.contains(']') {
                bail!("Invalid field, expected such as `pose.position.x` or `status[0].level`");
            }
            segments.push(Segment::Name(name.to_string()));

            let mut rest = indices;
            while !rest.is_empty() {
                let index = rest
                    .strip_prefix('[')
                    .and_then(|rest| rest.split_once(']'))
                    .and_then(|(index, after)| Some((index.parse().ok()?, after)));
                let Some((index, after)) = index else {
                    bail!("Invalid index `{indices}`, expected such as `[0]`");
                };
                segments.push(Segment::Index(index));
                rest = after;
            }
        }
        Ok(Self(segments))
    }
}

impl fmt::Display for FieldPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, segment) in self.0.iter().enumerate() {
            match segment {
                Segment::Name(name) if i == 0 => write!(f, "{name}")?,
                Segment::Name(name) => write!(f, ".{name}")?,
                Segment::Index(index) => write!(f, "[{index}]")?,
            }
        }
        Ok(())
    }
}

impl FieldPath {
    pub(crate) fn from_segments(segments: Vec<Segment>) -> Self {
        Self(segments)
    }

    /// Returns an error if messages of the schema never have the field.
    pub fn validate(&self, schemas: &SchemaSet) -> RosPeekResult<()> {
        self.resolve(schemas).map(|_| ())
    }

    /// Returns the type of the field, or an error if messages of the schema never have it.
    pub(crate) fn resolve(&self, schemas: &SchemaSet) -> RosPeekResult<FieldType> {
        let mut field_type = FieldType::Object(schemas.root().type_name.clone());

        for segment in &self.0 {
            match segment {
                Segment::Name(name) => {
                    let type_name = field_type.type_name();
                    let fields = schemas.fields_of(type_name);
                    if fields.is_empty() {
                        bail!("Field not found: {self}, because {type_name} has no fields");
                    }
                    let Some(field) = fields.iter().find(|field| field.name == *name) else {
                        let names: Vec<_> = fields.iter().map(|it| it.name.as_str()).collect();
                        bail!(
                            "Field not found: {self}, fields of {type_name} are: {}",
                            names.join(", ")
                        );
                    };
                    field_type = field.field_type.clone();
                }
                Segment::Index(index) => {
                    field_type = match field_type {
                        FieldType::Object(_) => {
                            bail!("Field not found: {self}, because [{index}] is not for an array")
                        }
                        FieldType::Array(_, length) if *index >= length => {
                            bail!(
                                "Field not found: {self}, because the array has {length} elements"
                            )
                        }
                        FieldType::Array(name, _) | FieldType::Sequence(name) => {
                            FieldType::Object(name)
                        }
                    }
                }
            }
        }
        Ok(field_type)
    }

    /// Returns the value of the field in a decoded message, or `None` if the array is shorter than
    /// the index. Elements of an array without an index are never skipped, but become null.
    pub fn select(&self, message: &Value) -> Option<Value> {
        select(message, &self.0)
    }

    /// Returns whether any value of the field satisfies the condition, including all elements of
    /// arrays without an index.
    pub(crate) fn any(&self, message: &Value, condition: &impl Fn(&Value) -> bool) -> bool {
        any(message, &self.0, condition)
    }
}

fn any(value: &Value, segments: &[Segment], condition: &impl Fn(&Value) -> bool) -> bool {
    match (segments.split_first(), value) {
        (None | Some((Segment::Name(_), _)), Value::Array(elements)) => elements
            .iter()
            .any(|element| any(element, segments, condition)),
        (None, value) => condition(value),
        (Some((Segment::Name(name), rest)), value) => {
            value.get(name).is_some_and(|it| any(it, rest, condition))
        }
        (Some((Segment::Index(index), rest)), value) => {
            value.get(index).is_some_and(|it| any(it, rest, condition))
        }
    }
}

fn select(value: &Value, segments: &[Segment]) -> Option<Value> {
    let Some((segment, rest)) = segments.split_first() else {
        return Some(value.clone());
    };
    match (segment, value) {
        (Segment::Name(_), Value::Array(elements)) => Some(
            elements
                .iter()
                .map(|element| select(element, segments).unwrap_or(Value::Null))
                .collect(),
        ),
        (Segment::Name(name), value) => select(value.get(name)?, rest),
        (Segment::Index(index), value) => select(value.get(index)?, rest),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DefinitionEncoding, MessageDefinition};
    use serde_json::json;

    fn path(text: &str) -> FieldPath {
        text.parse().unwrap()
    }

    #[test]
    fn test_parse() {
        for text in ["a", "a.b", "a[0]", "a[0].b[12].c"] {
            assert_eq!(path(text).to_string(), text);
        }
        assert_eq!(path(" a.b "), path("a.b"));
        for text in [
            "", ".", "a.", "a..b", "[0]", "a[", "a[]", "a[-1]", "a[x]", "a[0]b", "a]",
        ] {
            assert!(text.parse::<FieldPath>().is_err(), "{text}");
        }
    }

    #[test]
    fn test_select() {
        let message = json!({"status": [
            {"level": 0, "values": [{"key": "a"}, {"key": "b"}]},
            {"level": 2, "values": []},
        ]});

        assert_eq!(path("status[1].level").select(&message), Some(json!(2)));
        assert_eq!(path("status[2].level").select(&message), None);
        assert_eq!(path("status.level").select(&message), Some(json!([0, 2])));
        // elements stay grouped by their parents
        assert_eq!(
            path("status.values.key").select(&message),
            Some(json!([["a", "b"], []]))
        );
        assert_eq!(
            path("status.values[1].key").select(&message),
            Some(json!(["b", null]))
        );
    }

    #[test]
    fn test_validate() {
        let separator = "=".repeat(80);
        let text = format!(
            "builtin_interfaces/Time stamp\nBar[] bars\nfloat64[3] xyz\n\
             {separator}\nMSG: foo_msgs/Bar\nint32 x"
        );
        let schemas = SchemaSet::from_definition(&MessageDefinition {
            type_name: "foo_msgs/msg/Foo".to_string(),
            encoding: DefinitionEncoding::Ros2Msg,
            text,
        })
        .unwrap();

        for text in [
            "stamp",
            "stamp.sec",
            "bars",
            "bars.x",
            "bars[9].x",
            "xyz[2]",
        ] {
            path(text).validate(&schemas).unwrap();
        }
        for (text, reason) in [
            ("foo", "fields of foo_msgs/msg/Foo are: stamp, bars, xyz"),
            ("bars.y", "fields of foo_msgs/msg/Bar are: x"),
            ("bars[0].x.y", "because int32 has no fields"),
            ("stamp[0]", "because [0] is not for an array"),
            ("bars[0][1]", "because [1] is not for an array"),
            ("xyz[3]", "because the array has 3 elements"),
        ] {
            let error = path(text).validate(&schemas).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("Field not found: {text}, {reason}")
            );
        }
    }
}
