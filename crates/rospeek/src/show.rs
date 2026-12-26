use std::{
    fmt::Write as _,
    io::{self, Write},
    ops::ControlFlow,
};

use anyhow::bail;
use rospeek_app::format::format_exact_time;
use rospeek_core::{BagReader, CdrDecoder, FieldPath, Matcher, Query, RosPeekResult, SchemaSet};
use serde_json::Value;

use crate::report;

/// Maximum number of elements to show for each array.
const MAX_ELEMENTS: usize = 100;
/// Maximum number of elements to show for all arrays of a message, because arrays can be nested.
const MAX_TOTAL_ELEMENTS: usize = 1000;
/// Maximum number of characters to show for each string.
const MAX_CHARS: usize = 1000;

/// Writes the time, the size and the content of messages as soon as they are read.
///
/// # Arguments
/// * `query` - The messages and fields to show.
/// * `brief` - Whether to omit the content.
///
/// # Returns
/// The result of writing, and the one of reading.
pub(crate) fn write_messages(
    out: &mut dyn Write,
    reader: &dyn BagReader,
    topic: &str,
    query: &Query,
    brief: bool,
) -> (io::Result<()>, RosPeekResult<()>) {
    let mut written = Ok(());
    let read = visit_messages(reader, topic, query, brief, &mut |message| {
        written = write_message(out, &message);
        // the next match can be far away, so do not leave this one in the buffer
        if written.is_ok() && !query.filters.is_empty() {
            written = out.flush();
        }
        match written {
            Ok(()) => ControlFlow::Continue(()),
            Err(_) => ControlFlow::Break(()),
        }
    });
    (written, read)
}

struct Message {
    /// Number of messages before this one, which reaches it if passed to `--offset`.
    index: usize,
    timestamp: u64,
    size: usize,
    content: Option<String>,
}

fn write_message(out: &mut dyn Write, message: &Message) -> io::Result<()> {
    let time = format_exact_time(message.timestamp);
    writeln!(out, "[{}] {time}, {} bytes", message.index, message.size)?;
    match &message.content {
        Some(content) => writeln!(out, "{content}"),
        None => Ok(()),
    }
}

fn visit_messages(
    reader: &dyn BagReader,
    topic: &str,
    query: &Query,
    brief: bool,
    visit: &mut dyn FnMut(Message) -> ControlFlow<()>,
) -> RosPeekResult<()> {
    let first = query.offset.unwrap_or(0);
    let end = first.saturating_add(query.limit.unwrap_or(usize::MAX));
    let decoder = match brief && query.filters.is_empty() {
        true => None,
        false => Decoder::load(reader, topic, query)?,
    };
    if first == end {
        return Ok(());
    }

    let mut index = 0;
    let mut result = Ok(());
    let _ = reader.visit_messages(
        &[topic],
        query.since,
        query.until,
        &mut |_, timestamp, data| {
            let mut content = None;
            // skipped messages are decoded only if necessary to know whether they match
            if let Some(decoder) = &decoder
                && (index >= first || !decoder.matchers.is_empty())
            {
                match decoder.decode(data) {
                    Ok(message) if !decoder.is_match(&message) => return ControlFlow::Continue(()),
                    Ok(_) if brief || index < first => {}
                    Ok(message) => content = Some(to_text(&message, &query.fields)),
                    Err(e) if decoder.matchers.is_empty() => {
                        content = Some(format!("cannot be decoded: {e:#}\n"));
                    }
                    Err(e) => {
                        result = Err(e);
                        return ControlFlow::Break(());
                    }
                }
            }
            index += 1;
            if index <= first {
                return ControlFlow::Continue(());
            }
            let flow = visit(Message {
                index: index - 1,
                timestamp,
                size: data.len(),
                content,
            });
            if index == end {
                ControlFlow::Break(())
            } else {
                flow
            }
        },
    )?;
    result
}

struct Decoder {
    schemas: SchemaSet,
    matchers: Vec<Matcher>,
}

impl Decoder {
    /// Returns `None` if the type cannot be decoded and the query does not depend on the content.
    fn load(reader: &dyn BagReader, topic: &str, query: &Query) -> RosPeekResult<Option<Self>> {
        let topics = reader.topics()?;
        let Some(topic) = topics.iter().find(|it| it.name == topic) else {
            bail!("Topic not found: {topic}");
        };
        let schemas = match SchemaSet::load(reader, &topic.type_name) {
            Ok(schemas) => schemas,
            Err(e) if query.fields.is_empty() && query.filters.is_empty() => {
                report(format_args!(
                    "warning: {} cannot be decoded: {e:#}",
                    topic.name
                ));
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        for field in &query.fields {
            field.validate(&schemas)?;
        }
        let matchers = query.filters.iter().map(|filter| filter.compile(&schemas));
        Ok(Some(Self {
            matchers: matchers.collect::<RosPeekResult<_>>()?,
            schemas,
        }))
    }

    fn decode(&self, data: &[u8]) -> RosPeekResult<Value> {
        CdrDecoder::from_schemas(&self.schemas)
            .reset(data)
            .decode(self.schemas.root())
    }

    fn is_match(&self, message: &Value) -> bool {
        self.matchers
            .iter()
            .all(|matcher| matcher.is_match(message))
    }
}

/// Formats a decoded message as YAML, whose long arrays and strings are cut.
fn to_text(message: &Value, fields: &[FieldPath]) -> String {
    let mut formatter = Formatter {
        out: String::new(),
        remaining: MAX_TOTAL_ELEMENTS,
    };
    if fields.is_empty() {
        formatter.write_value(message, 0);
    }
    for field in fields {
        let value = field.select(message).unwrap_or(Value::Null);
        formatter.write_field(&field.to_string(), &value, 0);
    }
    formatter.out
}

struct Formatter {
    out: String,
    /// Number of elements that can still be shown.
    remaining: usize,
}

impl Formatter {
    fn write_field(&mut self, name: &str, value: &Value, indent: usize) {
        let _ = write!(self.out, "{:indent$}{name}:", "");
        if is_nested(value) {
            self.out.push('\n');
            self.write_value(value, indent + 2);
        } else {
            self.out.push(' ');
            self.write_inline(value);
            self.out.push('\n');
        }
    }

    /// Writes an object or an array in lines.
    fn write_value(&mut self, value: &Value, indent: usize) {
        match value {
            Value::Object(object) => {
                for (name, value) in object {
                    self.write_field(name, value, indent);
                }
            }
            Value::Array(array) => {
                for (index, element) in array.iter().enumerate() {
                    if !self.take_element(index) {
                        let _ = writeln!(self.out, "{:indent$}- {}", "", omitted(array));
                        break;
                    }
                    let start = self.out.len() + indent;
                    if is_nested(element) {
                        self.write_value(element, indent + 2);
                    } else {
                        let _ = write!(self.out, "{:1$}", "", indent + 2);
                        self.write_inline(element);
                        self.out.push('\n');
                    }
                    // the first line has the mark of the element instead of the indent
                    self.out.replace_range(start..=start, "-");
                }
            }
            _ => {}
        }
    }

    /// Writes a scalar, or an array of scalars.
    fn write_inline(&mut self, value: &Value) {
        match value {
            Value::Array(array) => {
                self.out.push('[');
                for (index, element) in array.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(", ");
                    }
                    if !self.take_element(index) {
                        self.out.push_str(&omitted(array));
                        break;
                    }
                    self.write_inline(element);
                }
                self.out.push(']');
            }
            Value::String(text) => write_string(&mut self.out, text),
            Value::Object(_) => self.out.push_str("{}"),
            value => {
                let _ = write!(self.out, "{value}");
            }
        }
    }

    /// Returns whether the element at the index of an array can be shown, and counts it.
    fn take_element(&mut self, index: usize) -> bool {
        let is_shown = index < MAX_ELEMENTS && self.remaining > 0;
        self.remaining -= usize::from(is_shown);
        is_shown
    }
}

/// Writes a quoted string, whose control characters are escaped because they can control the
/// terminal.
fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars().take(MAX_CHARS) {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    if text.chars().nth(MAX_CHARS).is_some() {
        out.push('…');
    }
    out.push('"');
}

/// Returns whether the value is written in lines.
fn is_nested(value: &Value) -> bool {
    match value {
        Value::Object(object) => !object.is_empty(),
        Value::Array(array) => array.iter().any(is_nested),
        _ => false,
    }
}

fn omitted(array: &[Value]) -> String {
    format!("... ({} in total)", array.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text(message: Value) -> String {
        to_text(&message, &[])
    }

    #[test]
    fn test_to_text() {
        let message = json!({
            "empty": [],
            "names": ["a", "b"],
            "pose": {"position": {"x": 1.0, "y": null}},
            "status": [{"level": 0, "values": [{"key": "a"}, {"key": "b"}]}, {"level": 1, "values": []}],
            "valid": true,
        });
        let expected = r#"empty: []
names: ["a", "b"]
pose:
  position:
    x: 1.0
    y: null
status:
  - level: 0
    values:
      - key: "a"
      - key: "b"
  - level: 1
    values: []
valid: true
"#;
        assert_eq!(text(message.clone()), expected);

        // in the order of the fields
        let fields =
            ["valid", "status[1].level", "status.values.key"].map(|it| it.parse().unwrap());
        assert_eq!(
            to_text(&message, &fields),
            "valid: true\nstatus[1].level: 1\nstatus.values.key: [[\"a\", \"b\"], []]\n"
        );
    }

    #[test]
    fn test_long_values() {
        let line = text(json!({"data": vec![0; MAX_ELEMENTS]}));
        assert!(line.ends_with(" 0]\n"), "{line}");
        let line = text(json!({"data": vec![0; 921_600]}));
        assert!(line.ends_with(" 0, ... (921600 in total)]\n"), "{line}");
        let lines = text(json!({"a": vec![json!({"b": 1}); 101]}));
        assert_eq!(lines.lines().count(), 102);
        assert!(lines.ends_with("\n  - ... (101 in total)\n"), "{lines}");

        // nested arrays share the limit, and other fields are still shown
        let nested = vec![json!({"b": vec![0; 100], "c": vec![vec![0; 100]; 100]}); 100];
        let lines = text(json!({"a": nested, "z": [1, 2], "zz": 3}));
        assert!(lines.matches('0').count() < MAX_TOTAL_ELEMENTS + 100);
        assert!(
            lines.ends_with("\n  - ... (100 in total)\nz: [... (2 in total)]\nzz: 3\n"),
            "{lines}"
        );

        assert_eq!(
            text(json!({"a": "é".repeat(MAX_CHARS)}))
                .matches('é')
                .count(),
            MAX_CHARS
        );
        assert!(text(json!({"a": "é".repeat(MAX_CHARS + 1)})).ends_with("é…\"\n"));
    }

    #[test]
    fn test_strings() {
        assert_eq!(
            text(json!({"a": "say \"hi\"\\\n\t\u{1b}[31m\u{9b}é"})),
            "a: \"say \\\"hi\\\"\\\\\\n\\t\\u001b[31m\\u009bé\"\n"
        );
    }
}
