use std::{
    collections::{BTreeMap, HashMap},
    ops::ControlFlow,
    str::FromStr,
};

use anyhow::bail;

use crate::{BagReader, CdrDecoder, FieldPath, FieldType, RosPeekResult, SchemaSet, Segment};

/// Text to search for, which ignores the case of ASCII letters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchText(String);

impl FromStr for SearchText {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> RosPeekResult<Self> {
        if text.is_empty() {
            bail!("Text to search for is empty");
        }
        Ok(Self(text.to_string()))
    }
}

impl SearchText {
    /// Returns the byte offset of the first occurrence.
    ///
    /// # Examples
    /// ```
    /// use rospeek_core::SearchText;
    ///
    /// let text: SearchText = "motor".parse().unwrap();
    /// assert_eq!(text.find("Left Motor"), Some(5));
    /// assert_eq!(text.find("battery"), None);
    /// ```
    pub fn find(&self, value: &str) -> Option<usize> {
        value
            .as_bytes()
            .windows(self.0.len())
            .position(|window| window.eq_ignore_ascii_case(self.0.as_bytes()))
    }

    /// Returns the length in bytes, which is the same as the one of matched parts.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

/// Messages to search.
#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub text: SearchText,
    /// Topics to search, or empty to search all topics.
    pub topics: Vec<String>,
    /// The start time to search messages from.
    pub since: Option<u64>,
    /// The end time to search messages to.
    pub until: Option<u64>,
}

/// String field that includes the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMatch {
    pub topic: String,
    pub timestamp: u64,
    pub field: FieldPath,
    pub value: String,
}

/// Topic that could not be searched, at least partially.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedTopic {
    pub topic: String,
    pub reason: String,
}

/// Searches string fields of all topics by reading the bag once.
///
/// # Arguments
/// * `reader` - The bag reader to read messages from.
/// * `query` - The text and the messages to search.
/// * `on_match` - Called for each match as soon as it is found, and stops the search by
///   [`ControlFlow::Break`].
///
/// # Returns
/// Topics that could not be searched, such as the ones without their definitions.
pub fn search_text(
    reader: &dyn BagReader,
    query: &SearchQuery,
    on_match: &mut dyn FnMut(TextMatch) -> ControlFlow<()>,
) -> RosPeekResult<Vec<SkippedTopic>> {
    let mut skipped = Vec::new();
    // in the order of topics, which is kept by readers that cannot read them at once
    let mut topics = Vec::new();
    let mut layouts = HashMap::new();
    for topic in reader.topics()? {
        let is_target = query.topics.is_empty() || query.topics.contains(&topic.name);
        if !is_target || topic.count == 0 {
            continue;
        }
        match SchemaSet::load(reader, &topic.type_name) {
            Ok(set) => {
                let layout = Layout::new(&set);
                // messages without strings never match
                if layout.has_string() {
                    topics.push(topic.name.clone());
                    layouts.insert(topic.name, layout);
                }
            }
            Err(e) => skipped.push(SkippedTopic {
                topic: topic.name,
                reason: format!("{e:#}"),
            }),
        }
    }

    // number of messages that cannot be decoded, and the first error
    let mut failures = BTreeMap::<String, (usize, String)>::new();
    let topics: Vec<_> = topics.iter().map(String::as_str).collect();
    let _ = reader.visit_messages(
        &topics,
        query.since,
        query.until,
        &mut |topic, timestamp, data| {
            let Some(layout) = layouts.get(topic) else {
                return ControlFlow::Continue(());
            };
            let mut flow = ControlFlow::Continue(());
            let result = visit_strings(layout, data, &mut |path, bytes| {
                let value = String::from_utf8_lossy(bytes);
                if query.text.find(&value).is_some() {
                    flow = on_match(TextMatch {
                        topic: topic.to_string(),
                        timestamp,
                        field: FieldPath::from_segments(path.iter().map(Segment::from).collect()),
                        value: value.into_owned(),
                    });
                }
                flow
            });
            if let Err(e) = result {
                failures
                    .entry(topic.to_string())
                    .or_insert_with(|| (0, format!("{e:#}")))
                    .0 += 1;
            }
            flow
        },
    )?;

    skipped.extend(failures.into_iter().map(|(topic, (count, error))| {
        let unit = if count == 1 { "message" } else { "messages" };
        SkippedTopic {
            topic,
            reason: format!("{count} {unit} could not be decoded: {error}"),
        }
    }));
    Ok(skipped)
}

/// Fields of a message type and its dependencies, whose types are looked up beforehand because it is
/// slow to do so for every value.
struct Layout {
    /// The first one is the message type itself.
    types: Vec<Vec<LayoutField>>,
}

struct LayoutField {
    name: String,
    length: Length,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Length {
    One,
    Array(usize),
    Sequence,
}

#[derive(Clone, Copy)]
enum Kind {
    /// Type without strings, such as numbers.
    Fixed {
        align: usize,
        size: usize,
    },
    String,
    /// `wchar` or `wstring`, which cannot be decoded.
    Wide,
    /// Index of the type.
    Nested(usize),
}

impl Layout {
    fn new(schemas: &SchemaSet) -> Self {
        let mut names = vec![schemas.root().type_name.as_str()];
        let mut types = Vec::new();
        // names are added while their fields are converted
        while let Some(schema) = names
            .get(types.len())
            .and_then(|name| schemas.schemas().get(*name))
        {
            let mut fields = Vec::new();
            for field in &schema.fields {
                let (type_name, length) = match &field.field_type {
                    FieldType::Object(name) => (name, Length::One),
                    FieldType::Array(name, length) => (name, Length::Array(*length)),
                    FieldType::Sequence(name) => (name, Length::Sequence),
                };
                let kind = to_kind(type_name).unwrap_or_else(|| {
                    let index = names.iter().position(|name| name == type_name);
                    Kind::Nested(index.unwrap_or_else(|| {
                        names.push(type_name);
                        names.len() - 1
                    }))
                });
                fields.push(LayoutField {
                    name: field.name.clone(),
                    length,
                    kind,
                });
            }
            types.push(fields);
        }
        Self { types }
    }

    /// Returns whether messages have any strings, including the ones that cannot be decoded.
    fn has_string(&self) -> bool {
        self.types
            .iter()
            .flatten()
            .any(|field| matches!(field.kind, Kind::String | Kind::Wide))
    }
}

/// Returns `None` if the type is nested.
fn to_kind(type_name: &str) -> Option<Kind> {
    let fixed = |align, size| Some(Kind::Fixed { align, size });
    match type_name {
        "boolean" | "octet" | "char" | "int8" | "uint8" => fixed(1, 1),
        "int16" | "uint16" => fixed(2, 2),
        "int32" | "uint32" | "float" => fixed(4, 4),
        "int64" | "uint64" | "double" => fixed(8, 8),
        "builtin_interfaces/msg/Time" | "builtin_interfaces/msg/Duration" => fixed(4, 8),
        "string" => Some(Kind::String),
        "wchar" | "wstring" => Some(Kind::Wide),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum PathPart<'a> {
    Name(&'a str),
    Index(usize),
}

impl From<&PathPart<'_>> for Segment {
    fn from(part: &PathPart) -> Self {
        match part {
            PathPart::Name(name) => Segment::Name(name.to_string()),
            PathPart::Index(index) => Segment::Index(*index),
        }
    }
}

/// Callback with the path and the bytes of a string.
type StringCallback<'a> = dyn FnMut(&[PathPart], &[u8]) -> ControlFlow<()> + 'a;

/// Visits strings of a message with their paths, without decoding other fields.
fn visit_strings(layout: &Layout, data: &[u8], visit: &mut StringCallback) -> RosPeekResult<()> {
    let decoder = CdrDecoder::new(data);
    decoder.ensure_not_compressed()?;
    let mut visitor = StringVisitor {
        types: &layout.types,
        decoder,
        path: Vec::new(),
        visit,
    };
    visitor.visit_fields(0).map(|_| ())
}

struct StringVisitor<'a, 'b> {
    types: &'a [Vec<LayoutField>],
    decoder: CdrDecoder<'a>,
    path: Vec<PathPart<'a>>,
    visit: &'b mut StringCallback<'b>,
}

impl StringVisitor<'_, '_> {
    fn visit_fields(&mut self, type_index: usize) -> RosPeekResult<ControlFlow<()>> {
        for field in &self.types[type_index] {
            self.path.push(PathPart::Name(&field.name));
            let flow = match field.length {
                Length::One => self.visit_value(field.kind)?,
                Length::Array(length) => self.visit_elements(field.kind, length)?,
                Length::Sequence => {
                    let length = self.decoder.decode_u32()? as usize;
                    self.visit_elements(field.kind, length)?
                }
            };
            self.path.pop();
            if flow.is_break() {
                return Ok(flow);
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    fn visit_elements(&mut self, kind: Kind, length: usize) -> RosPeekResult<ControlFlow<()>> {
        // numbers are skipped at once, because images and point clouds have millions of them
        if let Kind::Fixed { align, size } = kind {
            self.decoder.skip(align, size, length)?;
            return Ok(ControlFlow::Continue(()));
        }
        for index in 0..length {
            self.path.push(PathPart::Index(index));
            let flow = self.visit_value(kind)?;
            self.path.pop();
            if flow.is_break() {
                return Ok(flow);
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    fn visit_value(&mut self, kind: Kind) -> RosPeekResult<ControlFlow<()>> {
        match kind {
            Kind::Fixed { align, size } => {
                self.decoder.skip(align, size, 1)?;
                Ok(ControlFlow::Continue(()))
            }
            Kind::String => {
                let bytes = self.decoder.decode_string_bytes()?;
                Ok((self.visit)(&self.path, bytes))
            }
            Kind::Wide => bail!("Decoding `wchar` and `wstring` is not supported"),
            Kind::Nested(index) => self.visit_fields(index),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DefinitionEncoding, MessageDefinition};

    fn schemas() -> SchemaSet {
        let separator = "=".repeat(80);
        let text = format!(
            "uint8 id\nfloat64[] values\nBar[] bars\nstring[2] names\nbuiltin_interfaces/Time[] times\nstring last\n\
             {separator}\nMSG: foo_msgs/Bar\nuint8 x\nstring name\nint16[3] y"
        );
        SchemaSet::from_definition(&MessageDefinition {
            type_name: "foo_msgs/msg/Foo".to_string(),
            encoding: DefinitionEncoding::Ros2Msg,
            text,
        })
        .unwrap()
    }

    /// Writes CDR with the padding relative to the end of the header.
    #[derive(Default)]
    struct Writer(Vec<u8>);

    impl Writer {
        fn put(&mut self, bytes: &[u8]) -> &mut Self {
            while !self.0.len().is_multiple_of(bytes.len()) {
                self.0.push(0xff);
            }
            self.0.extend(bytes);
            self
        }

        fn string(&mut self, text: &[u8]) -> &mut Self {
            self.put(&(text.len() as u32 + 1).to_le_bytes());
            self.0.extend(text);
            self.0.push(0);
            self
        }

        fn finish(&self) -> Vec<u8> {
            [&[0, 1, 0, 0][..], &self.0].concat()
        }
    }

    fn message(values: &[f64], last: &[u8]) -> Vec<u8> {
        let mut writer = Writer::default();
        writer.put(&[1]).put(&(values.len() as u32).to_le_bytes());
        for value in values {
            writer.put(&value.to_le_bytes());
        }
        writer.put(&2_u32.to_le_bytes());
        for name in ["a", "bcd"] {
            writer.put(&[2]).string(name.as_bytes());
            for y in [1_i16, 2, 3] {
                writer.put(&y.to_le_bytes());
            }
        }
        writer.string(b"e").string(b"");
        writer.put(&1_u32.to_le_bytes());
        writer.put(&5_i32.to_le_bytes()).put(&6_u32.to_le_bytes());
        writer.string(last);
        writer.finish()
    }

    fn strings(data: &[u8]) -> (Vec<(String, String)>, RosPeekResult<()>) {
        let mut found = Vec::new();
        let result = visit_strings(&Layout::new(&schemas()), data, &mut |path, bytes| {
            let path = FieldPath::from_segments(path.iter().map(Segment::from).collect());
            let value = String::from_utf8_lossy(bytes).into_owned();
            found.push((path.to_string(), value));
            ControlFlow::Continue(())
        });
        (found, result)
    }

    #[test]
    fn test_visit_strings() {
        // the padding depends on the number of elements
        for values in [&[][..], &[1.0], &[1.0, 2.0]] {
            let data = message(values, b"f");
            let (found, result) = strings(&data);
            result.unwrap();
            let expected = [
                ("bars[0].name", "a"),
                ("bars[1].name", "bcd"),
                ("names[0]", "e"),
                ("names[1]", ""),
                ("last", "f"),
            ];
            assert_eq!(
                found,
                expected.map(|(path, value)| (path.to_string(), value.to_string()))
            );

            // paths and values are the same as the ones of the decoder
            let decoded = CdrDecoder::from_schemas(&schemas())
                .reset(&data)
                .decode(schemas().root())
                .unwrap();
            for (path, value) in found {
                let path: FieldPath = path.parse().unwrap();
                assert_eq!(path.select(&decoded), Some(value.into()));
            }
        }
    }

    #[test]
    fn test_visit_strings_of_broken_message() {
        let data = message(&[1.0], b"f");
        for size in 0..data.len() {
            assert!(strings(&data[..size]).1.is_err(), "{size}");
        }
        // strings before the broken part are still found
        assert_eq!(strings(&data[..data.len() - 1]).0.len(), 4);

        // the length must not be trusted
        let mut broken = data.clone();
        broken[8..12].fill(0xff);
        assert!(strings(&broken).1.is_err());

        let (found, result) = strings(&message(&[], b"\xff motor"));
        result.unwrap();
        assert_eq!(found[4].1, "\u{fffd} motor");
    }

    #[test]
    fn test_has_string() {
        let has = |text: &str| {
            let schemas = SchemaSet::from_definition(&MessageDefinition {
                type_name: "foo_msgs/msg/Foo".to_string(),
                encoding: DefinitionEncoding::Ros2Msg,
                text: text.to_string(),
            })
            .unwrap();
            Layout::new(&schemas).has_string()
        };
        let nested = |field: &str| {
            let separator = "=".repeat(80);
            format!("uint8 a\nBar[] bars\n{separator}\nMSG: foo_msgs/Bar\n{field}")
        };
        assert!(has("string a"));
        assert!(has("uint8 a\nstring[] b"));
        assert!(has(&nested("string x")));
        assert!(!has(&nested("uint8 x")));
        assert!(!has("builtin_interfaces/Time stamp"));
    }

    #[test]
    fn test_find() {
        let text: SearchText = "Motor".parse().unwrap();
        assert_eq!(text.find("left MOTOR"), Some(5));
        assert_eq!(text.find("moto"), None);
        assert!("".parse::<SearchText>().is_err());
        let text: SearchText = "é".parse().unwrap();
        assert_eq!(text.find("aé"), Some(1));
        assert_eq!(text.find("É"), None);
    }
}
