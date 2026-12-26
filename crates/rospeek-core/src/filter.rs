use std::{cmp::Ordering, fmt, str::FromStr};

use anyhow::{Context, bail};
use serde_json::Value;

use crate::{FieldPath, RosPeekResult, SchemaSet};

/// Quotes that can be around a text.
const QUOTES: [char; 2] = ['"', '\''];

/// Condition on a field of a message, such as `status.level >= 1` or `child_frame_id == base_link`.
///
/// If the field is in an array without an index, or is an array itself, a message matches when any
/// of the elements does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    field: FieldPath,
    operator: Operator,
    value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
    Eq,
    Ne,
    Ge,
    Le,
    Gt,
    Lt,
}

impl Operator {
    /// Longer symbols are first, so that `>=` is not regarded as `>`.
    const ALL: [Self; 6] = [Self::Eq, Self::Ne, Self::Ge, Self::Le, Self::Gt, Self::Lt];

    fn symbol(self) -> &'static str {
        match self {
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Ge => ">=",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Lt => "<",
        }
    }

    fn accepts(self, ordering: Ordering) -> bool {
        match self {
            Self::Eq => ordering.is_eq(),
            Self::Ne => ordering.is_ne(),
            Self::Ge => ordering.is_ge(),
            Self::Le => ordering.is_le(),
            Self::Gt => ordering.is_gt(),
            Self::Lt => ordering.is_lt(),
        }
    }
}

impl FromStr for Filter {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> RosPeekResult<Self> {
        const EXPECTED: &str = "expected such as `status.level >= 1`";
        const OPERATORS: &str = "use one of ==, !=, >=, <=, > and <";

        // paths never have these characters, while values can
        let start = text
            .find(['=', '!', '<', '>'])
            .with_context(|| format!("No operator, {EXPECTED}"))?;
        let (field, rest) = text.split_at(start);
        let (operator, value) = Operator::ALL
            .into_iter()
            .find_map(|operator| Some((operator, rest.strip_prefix(operator.symbol())?)))
            .with_context(|| format!("Unknown operator, {OPERATORS}"))?;
        let value = value.trim();
        if value.is_empty() {
            bail!("No value, {EXPECTED}");
        }
        if !value.starts_with(QUOTES) {
            // they would be a part of the text, and silently match nothing or everything
            if value.starts_with('=') {
                bail!("Unknown operator, {OPERATORS}");
            }
            if value.contains("&&") || value.contains("||") {
                bail!("Only one condition is allowed, quote the value if it is a text");
            }
        }
        Ok(Self {
            field: field.parse()?,
            operator,
            value: value.to_string(),
        })
    }
}

impl fmt::Display for Filter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {} {}",
            self.field,
            self.operator.symbol(),
            self.value
        )
    }
}

impl Filter {
    /// Prepares to match messages of the schema. Returns an error if they never have the field, or
    /// the value is not for the type of the field.
    pub fn compile(&self, schemas: &SchemaSet) -> RosPeekResult<Matcher> {
        let field_type = self.field.resolve(schemas)?;
        let type_name = field_type.type_name();
        let fields = schemas.fields_of(type_name);
        let is_equality = matches!(self.operator, Operator::Eq | Operator::Ne);

        let operand = match type_name {
            "string" | "wstring" | "char" | "wchar" => {
                let text =
                    unquote(&self.value).with_context(|| format!("Invalid quotes in `{self}`"))?;
                Some(Operand::Text(text.to_string()))
            }
            "boolean" => self.value.parse().ok().map(Operand::Bool),
            "float" => parse_f32(&self.value).map(Operand::Float),
            "double" => parse_f64(&self.value).map(Operand::Float),
            _ if !fields.is_empty() => {
                let names: Vec<_> = fields.iter().map(|it| it.name.as_str()).collect();
                bail!(
                    "Cannot compare {}, use one of its fields: {}",
                    self.field,
                    names.join(", ")
                );
            }
            _ => (self.value.parse().ok().map(Operand::Int))
                .or_else(|| parse_f64(&self.value).map(to_exact)),
        };
        let Some(operand) = operand else {
            bail!("Invalid value in `{self}`, expected {type_name}");
        };
        if matches!(operand, Operand::Text(_) | Operand::Bool(_)) && !is_equality {
            bail!("Invalid operator in `{self}`, use == or != for {type_name}");
        }
        Ok(Matcher {
            field: self.field.clone(),
            operator: self.operator,
            operand,
        })
    }
}

/// [`Filter`] for messages of a specific type.
#[derive(Debug, Clone)]
pub struct Matcher {
    field: FieldPath,
    operator: Operator,
    operand: Operand,
}

#[derive(Debug, Clone)]
enum Operand {
    Bool(bool),
    Int(i128),
    Float(f64),
    Text(String),
}

impl Matcher {
    /// Returns whether a decoded message matches. Elements out of the array never match, and neither
    /// do NaN and infinity, which are decoded as null.
    pub fn is_match(&self, message: &Value) -> bool {
        self.field.any(message, &|value| {
            self.operand
                .compare(value)
                .is_some_and(|ordering| self.operator.accepts(ordering))
        })
    }
}

impl Operand {
    /// Returns the order of the value to this, or `None` if they are not comparable.
    fn compare(&self, value: &Value) -> Option<Ordering> {
        match self {
            Self::Bool(operand) => Some(value.as_bool()?.cmp(operand)),
            // 64-bit integers are not exact as f64
            Self::Int(operand) => {
                let value = (value.as_i64().map(i128::from)).or(value.as_u64().map(i128::from));
                Some(value?.cmp(operand))
            }
            Self::Float(operand) => value.as_f64()?.partial_cmp(operand),
            Self::Text(operand) => Some(value.as_str()?.cmp(operand)),
        }
    }
}

fn parse_f64(text: &str) -> Option<f64> {
    text.parse().ok().filter(|value: &f64| value.is_finite())
}

/// Parses as the nearest `f32`, so that 0.1 is equal to the field of 0.1.
fn parse_f32(text: &str) -> Option<f64> {
    let nearest = text.parse::<f32>().ok()?;
    if nearest.is_finite() {
        Some(nearest.into())
    } else {
        // out of the range of f32, but still comparable
        parse_f64(text)
    }
}

/// Uses an integer if possible such as for 1e18, because 64-bit integers are not exact as f64.
fn to_exact(value: f64) -> Operand {
    if value.fract() == 0.0 && value.abs() < 1e30 {
        Operand::Int(value as i128)
    } else {
        Operand::Float(value)
    }
}

/// Removes the quotes around the text if any. Returns `None` if they are not a pair, or the text
/// has the same quote inside.
fn unquote(text: &str) -> Option<&str> {
    let Some(quote) = QUOTES.into_iter().find(|quote| text.starts_with(*quote)) else {
        return Some(text);
    };
    let inner = text.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.contains(quote)).then_some(inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DefinitionEncoding, MessageDefinition};
    use serde_json::json;

    fn schemas() -> SchemaSet {
        let separator = "=".repeat(80);
        SchemaSet::from_definition(&MessageDefinition {
            type_name: "foo_msgs/msg/Foo".to_string(),
            encoding: DefinitionEncoding::Ros2Msg,
            text: format!(
                "string name\nbool ok\nfloat32 f\nfloat64 d\nuint64 id\nuint8[] data\nBar[] bars\n\
                 {separator}\nMSG: foo_msgs/Bar\nint32 x"
            ),
        })
        .unwrap()
    }

    fn is_match(filter: &str, message: &Value) -> bool {
        let filter: Filter = filter.parse().unwrap();
        filter.compile(&schemas()).unwrap().is_match(message)
    }

    #[test]
    fn test_parse() {
        for text in [
            "a.b[0] >= 1",
            "a == b == c",
            "a == 'b && c'",
            "a != ''",
            "a < -1",
        ] {
            assert_eq!(text.parse::<Filter>().unwrap().to_string(), text);
        }
        assert_eq!("a>=1".parse::<Filter>().unwrap().to_string(), "a >= 1");
        for (text, error) in [
            ("a", "No operator"),
            ("a = 1", "Unknown operator"),
            ("a ! 1", "Unknown operator"),
            ("a === b", "Unknown operator"),
            ("a == b && c == d", "Only one condition"),
            ("a > 1 || a < 0", "Only one condition"),
            ("a >=", "No value"),
            (">= 1", "Invalid field"),
        ] {
            let actual = text.parse::<Filter>().unwrap_err().to_string();
            assert!(actual.starts_with(error), "{text}: {actual}");
        }
    }

    #[test]
    fn test_match_numbers() {
        // f32 is decoded with its error as f64
        let message = json!({"f": 0.1f32, "d": -1.5, "id": u64::MAX});
        for (filter, expected) in [
            ("d == -1.5", true),
            ("d != -1.5", false),
            ("d >= -1.5", true),
            ("d > -1.5", false),
            ("d <= -1.5", true),
            ("d < -1.5", false),
            ("d < 0", true),
            ("f == 0.1", true),
            ("f > 0.1", false),
            ("f < 1e300", true),
            ("id == 18446744073709551615", true),
            ("id == 18446744073709551614", false),
            ("id > 1.5", true),
            ("id > -1", true),
        ] {
            assert_eq!(is_match(filter, &message), expected, "{filter}");
        }
        // rounded to 1.7e18 as f64
        let message = json!({"id": 1_700_000_000_000_000_001_u64});
        assert!(is_match("id > 1.7e18", &message));
        assert!(!is_match("id == 1.7e18", &message));
        assert!(is_match("id < 1e300", &message));
        // NaN and infinity are decoded as null
        assert!(!is_match("d != 0", &json!({"d": null})));
    }

    #[test]
    fn test_match_others() {
        let message = json!({"name": "a b", "ok": true});
        for filter in [
            "name == a b",
            "name == 'a b'",
            "name == \"a b\"",
            "ok == true",
        ] {
            assert!(is_match(filter, &message), "{filter}");
        }
        assert!(is_match("name != a", &message));
        assert!(is_match("ok != false", &message));
        assert!(is_match("name == ''", &json!({"name": ""})));
        assert!(is_match("name == \"'\"", &json!({"name": "'"})));
    }

    #[test]
    fn test_match_arrays() {
        let message = json!({"data": [1, 2], "bars": [{"x": 3}, {"x": 4}]});
        for (filter, expected) in [
            ("data == 2", true),
            ("data > 2", false),
            ("data != 1", true),
            ("data[0] == 2", false),
            ("data[9] != 2", false),
            ("bars.x == 4", true),
            ("bars[0].x == 4", false),
        ] {
            assert_eq!(is_match(filter, &message), expected, "{filter}");
        }
        assert!(!is_match("data != 1", &json!({"data": []})));
    }

    #[test]
    fn test_compile_errors() {
        for (filter, expected) in [
            ("foo == 1", "Field not found: foo, "),
            ("bars == 1", "Cannot compare bars, use one of its fields: x"),
            ("d == x", "Invalid value in `d == x`, expected double"),
            ("d == nan", "Invalid value in `d == nan`, expected double"),
            ("id == x", "Invalid value in `id == x`, expected uint64"),
            ("ok == 1", "Invalid value in `ok == 1`, expected boolean"),
            ("name == 'a", "Invalid quotes in `name == 'a`"),
            ("name == '", "Invalid quotes in `name == '`"),
            (
                "name == 'a' && name != 'b'",
                "Invalid quotes in `name == 'a' && name != 'b'`",
            ),
            (
                "name > a",
                "Invalid operator in `name > a`, use == or != for string",
            ),
        ] {
            let error = filter.parse::<Filter>().unwrap().compile(&schemas());
            let error = error.unwrap_err().to_string();
            assert!(error.starts_with(expected), "{filter}: {error}");
        }
    }
}
