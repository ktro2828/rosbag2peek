use std::{
    collections::{BTreeSet, HashMap},
    io::{Cursor, Read},
    sync::Arc,
};

use anyhow::{Context, bail};
use rayon::iter::{IndexedParallelIterator, IntoParallelRefIterator, ParallelIterator};
use serde_json::{Map, Value, json};

use crate::{
    BagReader, FieldPath, FieldType, Filter, MessageField, MessageSchema, RosPeekResult, SchemaSet,
    Topic, flatten_json,
};

/// First bytes of data compressed by zstd. CDR-encoded data never starts with them, because its
/// first byte is always 0.
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];
/// Number of messages decoded in parallel before checking whether the limit is reached. It starts from
/// the minimum, and is doubled up to the maximum while matched messages are not enough.
const MIN_CHUNK: usize = 64;
const MAX_CHUNK: usize = 1024;

/// Name of the recorded time in decoded messages.
const LOG_TIME: &str = "log_time";

#[derive(Debug)]
enum Endianness {
    Little, // Little-endian 0x01
    Big,    // Big-endian 0x00
}

impl From<&[u8]> for Endianness {
    fn from(bytes: &[u8]) -> Self {
        match bytes.get(1).copied().unwrap_or(0x01) {
            0x00 => Endianness::Big,
            0x01 => Endianness::Little,
            _ => Endianness::Little,
        }
    }
}

/// Skips the first 4 bytes, which are the header. Broken data without it is regarded as empty.
fn skip_header(data: &[u8]) -> &[u8] {
    data.get(4..).unwrap_or_default()
}

/// Reads the stamp at the beginning of CDR-encoded data in nanoseconds, without decoding the rest.
///
/// # Arguments
/// * `data` - CDR-encoded data of a message type for which [`SchemaSet::is_stamped`] is true. Only
///   the first 12 bytes are used.
///
/// # Returns
/// The stamp, or `None` if the data is too short or is not CDR, such as compressed messages.
pub fn read_stamp(data: &[u8]) -> Option<i64> {
    // the first 2 bytes are the encoding, which is big-endian or little-endian CDR
    if !matches!(data, [0, 0 | 1, ..]) {
        return None;
    }
    let sec = data.get(4..8)?.try_into().ok()?;
    let nanosec = data.get(8..12)?.try_into().ok()?;
    let (sec, nanosec) = match Endianness::from(data) {
        Endianness::Little => (i32::from_le_bytes(sec), u32::from_le_bytes(nanosec)),
        Endianness::Big => (i32::from_be_bytes(sec), u32::from_be_bytes(nanosec)),
    };
    if nanosec >= 1_000_000_000 {
        return None;
    }
    Some(i64::from(sec) * 1_000_000_000 + i64::from(nanosec))
}

pub struct CdrDecoder<'a> {
    endianness: Endianness,
    cursor: Cursor<&'a [u8]>,
    is_compressed: bool,
    schemas: HashMap<String, Arc<MessageSchema>>,
}

impl<'a> CdrDecoder<'a> {
    /// Creates a new decoder from CDR-encoded data.
    ///
    /// # Arguments
    /// * `data` - CDR-encoded data
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            endianness: Endianness::from(data),
            cursor: Cursor::new(skip_header(data)),
            is_compressed: data.starts_with(&ZSTD_MAGIC),
            schemas: HashMap::new(),
        }
    }

    /// Creates a new decoder from schemas.
    ///
    /// # Arguments
    /// * `schemas` - Schemas of ROS message and its dependencies
    pub fn from_schemas(schemas: &SchemaSet) -> Self {
        Self {
            endianness: Endianness::Little,
            cursor: Cursor::new(&[]),
            is_compressed: false,
            schemas: schemas.schemas().clone(),
        }
    }

    /// Resets cursor from CDR-encoded data.
    ///
    /// # Arguments
    /// * `data` - CDR-encoded data
    pub fn reset(&mut self, data: &'a [u8]) -> &mut Self {
        self.endianness = Endianness::from(data);
        self.cursor = Cursor::new(skip_header(data));
        self.is_compressed = data.starts_with(&ZSTD_MAGIC);
        self
    }

    /// Performs decoding CDR-encoded data for the corresponding schema.
    ///
    /// # Arguments
    /// * `schema` - ROS message schema
    pub fn decode(&mut self, schema: &MessageSchema) -> RosPeekResult<serde_json::Value> {
        self.ensure_not_compressed()?;
        self.decode_fields(schema)
    }

    pub(crate) fn ensure_not_compressed(&self) -> RosPeekResult<()> {
        if self.is_compressed {
            bail!("Message is compressed, run `ros2 bag convert` first");
        }
        Ok(())
    }

    fn decode_fields(&mut self, schema: &MessageSchema) -> RosPeekResult<serde_json::Value> {
        let mut object = serde_json::Map::new();

        for field in schema.fields.iter() {
            let value = if field.is_iterable() {
                self.decode_iterable(field)?
            } else {
                self.decode_primitive(field)?
            };
            object.insert(field.name.clone(), value);
        }
        Ok(serde_json::Value::Object(object))
    }

    fn decode_primitive(&mut self, field: &MessageField) -> RosPeekResult<serde_json::Value> {
        match field.type_name() {
            // === primitive types ===
            // NOTE: https://design.ros2.org/articles/idl_interface_definition.html
            // TODO(ktro2828): [wchar, wstring] is not supported yet
            "boolean" => Ok(json!(self.decode_bool()?)),
            "octet" => Ok(json!(self.decode_u8()?)),
            "char" => Ok(json!(self.decode_char()?)),
            "float" => Ok(json!(self.decode_f32()?)),
            "double" => Ok(json!(self.decode_f64()?)),
            "int8" => Ok(json!(self.decode_i8()?)),
            "uint8" => Ok(json!(self.decode_u8()?)),
            "int16" => Ok(json!(self.decode_i16()?)),
            "uint16" => Ok(json!(self.decode_u16()?)),
            "int32" => Ok(json!(self.decode_i32()?)),
            "uint32" => Ok(json!(self.decode_u32()?)),
            "int64" => Ok(json!(self.decode_i64()?)),
            "uint64" => Ok(json!(self.decode_u64()?)),
            "string" => Ok(json!(self.decode_string()?)),
            unsupported @ ("wchar" | "wstring") => {
                bail!("Decoding `{unsupported}` is not supported: {}", field.name)
            }
            // === special ROS 2 types ===
            "builtin_interfaces/msg/Time" | "builtin_interfaces/msg/Duration" => {
                let sec = self.decode_i32()?;
                let nanosec = self.decode_u32()?;
                Ok(json!({"sec": sec, "nanosec": nanosec}))
            }
            // === nested structures ===
            _ => {
                let nested_schema = self.get_schema(field.type_name())?;
                self.decode_fields(nested_schema.as_ref())
            }
        }
    }

    fn decode_iterable(&mut self, field: &MessageField) -> RosPeekResult<serde_json::Value> {
        let length = match field.field_type {
            FieldType::Array(_, n) => n,
            FieldType::Sequence(_) => self.decode_u32()? as usize,
            _ => 0,
        };

        // the length can be broken, while an element has at least one byte
        let remaining = self.cursor.get_ref().len() - self.cursor.position() as usize;
        let mut items = Vec::with_capacity(length.min(remaining));
        for _ in 0..length {
            items.push(self.decode_primitive(field)?);
        }
        Ok(json!(items))
    }

    fn get_schema(&self, type_name: &str) -> RosPeekResult<Arc<MessageSchema>> {
        self.schemas
            .get(type_name)
            .cloned()
            .with_context(|| format!("Schema of {type_name} is not found"))
    }

    // === Decode methods for each primitive ===

    fn align_to(&mut self, align: usize) -> RosPeekResult<()> {
        let pos = self.cursor.position() as usize;
        let padding = (align - (pos % align)) % align;
        if padding > 0 {
            let mut buf = vec![0u8; padding];
            self.cursor.read_exact(&mut buf)?;
        }
        Ok(())
    }

    fn decode_bytes<const N: usize>(&mut self) -> RosPeekResult<[u8; N]> {
        let mut buf = [0u8; N];
        self.cursor.read_exact(&mut buf)?;
        Ok(buf)
    }

    fn decode_bool(&mut self) -> RosPeekResult<bool> {
        let b = self.decode_u8()?;
        Ok(b != 0)
    }

    fn decode_u8(&mut self) -> RosPeekResult<u8> {
        let mut buf = [0u8; 1];
        self.cursor.read_exact(&mut buf)?;
        Ok(buf[0])
    }

    fn decode_i8(&mut self) -> RosPeekResult<i8> {
        self.decode_u8().map(|v| v as i8)
    }

    fn decode_u16(&mut self) -> RosPeekResult<u16> {
        self.align_to(2)?;
        let buf = self.decode_bytes::<2>()?;
        Ok(match self.endianness {
            Endianness::Big => u16::from_be_bytes(buf),
            Endianness::Little => u16::from_le_bytes(buf),
        })
    }

    fn decode_i16(&mut self) -> RosPeekResult<i16> {
        self.align_to(2)?;
        let buf = self.decode_bytes::<2>()?;
        Ok(match self.endianness {
            Endianness::Big => i16::from_be_bytes(buf),
            Endianness::Little => i16::from_le_bytes(buf),
        })
    }

    pub(crate) fn decode_u32(&mut self) -> RosPeekResult<u32> {
        self.align_to(4)?;
        let buf = self.decode_bytes::<4>()?;
        Ok(match self.endianness {
            Endianness::Big => u32::from_be_bytes(buf),
            Endianness::Little => u32::from_le_bytes(buf),
        })
    }

    fn decode_i32(&mut self) -> RosPeekResult<i32> {
        self.align_to(4)?;
        let buf = self.decode_bytes::<4>()?;
        Ok(match self.endianness {
            Endianness::Big => i32::from_be_bytes(buf),
            Endianness::Little => i32::from_le_bytes(buf),
        })
    }

    fn decode_u64(&mut self) -> RosPeekResult<u64> {
        self.align_to(8)?;
        let buf = self.decode_bytes::<8>()?;
        Ok(match self.endianness {
            Endianness::Big => u64::from_be_bytes(buf),
            Endianness::Little => u64::from_le_bytes(buf),
        })
    }

    fn decode_i64(&mut self) -> RosPeekResult<i64> {
        self.align_to(8)?;
        let buf = self.decode_bytes::<8>()?;
        Ok(match self.endianness {
            Endianness::Big => i64::from_be_bytes(buf),
            Endianness::Little => i64::from_le_bytes(buf),
        })
    }

    fn decode_f32(&mut self) -> RosPeekResult<f32> {
        self.align_to(4)?;
        let buf = self.decode_bytes::<4>()?;
        Ok(match self.endianness {
            Endianness::Big => f32::from_be_bytes(buf),
            Endianness::Little => f32::from_le_bytes(buf),
        })
    }

    fn decode_f64(&mut self) -> RosPeekResult<f64> {
        self.align_to(8)?;
        let buf = self.decode_bytes::<8>()?;
        Ok(match self.endianness {
            Endianness::Big => f64::from_be_bytes(buf),
            Endianness::Little => f64::from_le_bytes(buf),
        })
    }

    fn decode_char(&mut self) -> RosPeekResult<char> {
        let code = self.decode_u8()?; // char in IDL is ASCII
        Ok(code as char)
    }

    fn decode_string(&mut self) -> RosPeekResult<String> {
        Ok(String::from_utf8(self.decode_string_bytes()?.to_vec())?)
    }

    /// Reads a string without copying it, which may not be valid UTF-8.
    pub(crate) fn decode_string_bytes(&mut self) -> RosPeekResult<&'a [u8]> {
        let len = self.decode_u32()? as usize;
        let bytes = self.read_slice(len)?;
        // null terminator (optional in ROS 2)
        Ok(bytes.strip_suffix(&[0]).unwrap_or(bytes))
    }

    /// Skips values whose type has the alignment and size.
    pub(crate) fn skip(&mut self, align: usize, size: usize, count: usize) -> RosPeekResult<()> {
        // nothing is written for empty arrays, not even the padding
        if count > 0 {
            self.align_to(align)?;
            self.read_slice(size.saturating_mul(count))?;
        }
        Ok(())
    }

    fn read_slice(&mut self, len: usize) -> RosPeekResult<&'a [u8]> {
        let data = *self.cursor.get_ref();
        let start = self.cursor.position() as usize;
        let bytes = data
            .get(start..)
            .and_then(|rest| rest.get(..len))
            .context("Message is shorter than expected")?;
        self.cursor.set_position((start + len) as u64);
        Ok(bytes)
    }
}

/// Decodes a numeric field of all messages in parallel.
///
/// # Arguments
/// * `reader` - The bag reader to read messages from.
/// * `topic` - The topic to decode messages for.
/// * `path` - Path to the field, such as `pose.position.x` or `status[0].level`.
///
/// # Returns
/// Pairs of the timestamp and the value in the order of time. Booleans become 0 or 1, and messages without the field,
/// such as the ones with a shorter array, are skipped.
pub fn try_decode_series(
    reader: &dyn BagReader,
    topic: &str,
    path: &str,
) -> RosPeekResult<Vec<(u64, f64)>> {
    let topic_info = find_topic(reader, topic)?;
    let schemas = SchemaSet::load(reader, &topic_info.type_name)?;
    let messages = reader.read_messages(topic)?;
    let pointer = format!("/{}", path.replace(['.', '['], "/").replace(']', ""));

    let values = messages
        .par_iter()
        .map_init(
            || CdrDecoder::from_schemas(&schemas),
            |decoder, msg| {
                let value = decoder.reset(&msg.data).decode(schemas.root())?;
                let number = match value.pointer(&pointer) {
                    Some(Value::Bool(flag)) => Some(f64::from(*flag)),
                    Some(value) => value.as_f64(),
                    None => None,
                };
                Ok(number.map(|number| (msg.timestamp, number)))
            },
        )
        .collect::<RosPeekResult<Vec<_>>>()?;

    // messages are not always stored in the order of time
    let mut series: Vec<_> = values.into_iter().flatten().collect();
    series.sort_by_key(|(timestamp, _)| *timestamp);
    Ok(series)
}

/// Finds messages that match the condition in parallel.
///
/// # Arguments
/// * `reader` - The bag reader to read messages from.
/// * `topic` - The topic to find messages of.
/// * `filter` - The condition to match.
///
/// # Returns
/// Pairs of the timestamp and the offset of messages, in the order of time and then the offset.
pub fn try_find_messages(
    reader: &dyn BagReader,
    topic: &str,
    filter: &Filter,
) -> RosPeekResult<Vec<(u64, usize)>> {
    let topic_info = find_topic(reader, topic)?;
    let schemas = SchemaSet::load(reader, &topic_info.type_name)?;
    let matcher = filter.compile(&schemas)?;

    let mut found = reader
        .read_messages(topic)?
        .par_iter()
        .enumerate()
        .map_init(
            || CdrDecoder::from_schemas(&schemas),
            |decoder, (offset, msg)| {
                let message = decoder.reset(&msg.data).decode(schemas.root())?;
                Ok(matcher
                    .is_match(&message)
                    .then_some((msg.timestamp, offset)))
            },
        )
        .filter_map(Result::transpose)
        .collect::<RosPeekResult<Vec<_>>>()?;
    // messages are not always stored in the order of time
    found.sort_unstable();
    Ok(found)
}

fn find_topic(reader: &dyn BagReader, topic: &str) -> RosPeekResult<Topic> {
    reader
        .topics()?
        .into_iter()
        .find(|t| t.name == topic)
        .ok_or_else(|| anyhow::anyhow!("Topic not found: {topic}"))
}

/// Messages of a topic to decode, and their fields to keep.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// Fields to keep, or empty to keep whole messages.
    pub fields: Vec<FieldPath>,
    /// Whether to add the time when messages were recorded as `log_time`, which is
    /// [`RawMessage::timestamp`](crate::RawMessage::timestamp).
    pub log_time: bool,
    /// Conditions that messages must match all of.
    pub filters: Vec<Filter>,
    /// The start time to decode messages from.
    pub since: Option<u64>,
    /// The end time to decode messages to.
    pub until: Option<u64>,
    /// Maximum number of messages to decode.
    pub limit: Option<usize>,
    /// Number of messages to skip after filtering.
    pub offset: Option<usize>,
}

/// Decodes messages of a topic in parallel, and converts each of them with its timestamp.
fn decode_messages<T: Send>(
    reader: &dyn BagReader,
    topic: &str,
    query: &Query,
    convert: impl Fn(u64, Value) -> RosPeekResult<T> + Sync,
) -> RosPeekResult<Vec<T>> {
    let topic_info = find_topic(reader, topic)?;
    let schemas = SchemaSet::load(reader, &topic_info.type_name)?;
    for field in &query.fields {
        field.validate(&schemas)?;
    }
    if query.log_time {
        // only the exact name is overwritten, unlike `log_time.sec`
        let root = schemas.root();
        let is_used = if query.fields.is_empty() {
            root.fields.iter().any(|field| field.name == LOG_TIME)
        } else {
            query.fields.iter().any(|it| it.to_string() == LOG_TIME)
        };
        if is_used {
            bail!(
                "The recorded time cannot be added, because {} has {LOG_TIME}",
                root.type_name
            );
        }
    }
    let matchers = query
        .filters
        .iter()
        .map(|filter| filter.compile(&schemas))
        .collect::<RosPeekResult<Vec<_>>>()?;

    // matched messages are unknown until they are decoded, so the reader cannot page them
    let is_filtered = !matchers.is_empty();
    let (limit, offset) = if is_filtered {
        (None, None)
    } else {
        (query.limit, query.offset)
    };
    let messages = reader.read_messages_range(topic, query.since, query.until, limit, offset)?;

    let mut to_skip = query.offset.filter(|_| is_filtered).unwrap_or(0);
    let mut to_take = query.limit.unwrap_or(usize::MAX);
    let mut output = Vec::new();
    let mut rest = messages.as_slice();
    let mut chunk_size = MIN_CHUNK;
    while !rest.is_empty() && to_take > 0 {
        // stop soon after enough messages matched, because decoded ones can be large
        let size = to_skip.saturating_add(to_take).max(chunk_size);
        chunk_size = (chunk_size * 2).min(MAX_CHUNK);
        let (chunk, after) = rest.split_at(size.min(rest.len()));
        rest = after;

        let converted = chunk
            .par_iter()
            .map_init(
                || CdrDecoder::from_schemas(&schemas),
                |decoder, msg| {
                    let message = decoder.reset(&msg.data).decode(schemas.root())?;
                    if matchers.iter().all(|matcher| matcher.is_match(&message)) {
                        convert(msg.timestamp, message).map(Some)
                    } else {
                        Ok(None)
                    }
                },
            )
            .collect::<Vec<RosPeekResult<_>>>();

        for message in converted {
            if to_take == 0 {
                // the rest is not needed even if it is broken
                break;
            }
            let Some(matched) = message? else {
                continue;
            };
            if to_skip > 0 {
                to_skip -= 1;
            } else {
                output.push(matched);
                to_take -= 1;
            }
        }
    }
    Ok(output)
}

/// Decodes messages for a given topic into JSON parallel.
///
/// # Arguments
/// * `reader` - The bag reader to read messages from.
/// * `topic` - The topic to decode messages for.
/// * `query` - The messages and fields to decode.
///
/// # Returns
/// A vector of JSON values representing the decoded messages. If fields are given, each value is an
/// object from their paths to their values, which are null if arrays are shorter than the index.
pub fn try_decode_json(
    reader: &dyn BagReader,
    topic: &str,
    query: &Query,
) -> RosPeekResult<Vec<serde_json::Value>> {
    decode_messages(reader, topic, query, |timestamp, message| {
        let mut output = if query.fields.is_empty() {
            message
        } else {
            query
                .fields
                .iter()
                .map(|field| {
                    let value = field.select(&message).unwrap_or(Value::Null);
                    (field.to_string(), value)
                })
                .collect()
        };
        if query.log_time {
            output[LOG_TIME] = json!(timestamp);
        }
        Ok(output)
    })
}

/// Decode a topic into a CSV format.
///
/// # Arguments
/// * `reader` - The bag reader to read messages from.
/// * `topic` - The topic to decode.
/// * `query` - The messages and fields to decode.
///
/// # Returns
/// A tuple containing the column names and rows of the decoded CSV. Columns are in the order of the
/// given fields, or in the alphabetical order if whole messages are decoded. The recorded time is the
/// first one.
pub fn try_decode_csv(
    reader: &dyn BagReader,
    topic: &str,
    query: &Query,
) -> RosPeekResult<(Vec<String>, Vec<Vec<String>>)> {
    let objects = decode_messages(reader, topic, query, |timestamp, message| {
        let mut row = match message.as_object() {
            Some(object) if query.fields.is_empty() => flatten_json(object)?,
            _ => Map::new(),
        };
        if query.log_time {
            row.insert(LOG_TIME.to_string(), json!(timestamp));
        }
        for field in &query.fields {
            if let Some(value) = field.select(&message) {
                // flattened one by one, because values of overlapping fields would be merged
                row.extend(flatten_json(&Map::from_iter([(field.to_string(), value)]))?);
            }
        }
        Ok(row)
    })?;

    // messages can have different columns, because empty arrays are not included
    let mut names: BTreeSet<_> = objects.iter().flat_map(|object| object.keys()).collect();
    let mut columns = Vec::new();
    if query.log_time {
        names.retain(|name| *name != LOG_TIME);
        columns.push(LOG_TIME.to_string());
    }
    columns.extend(if query.fields.is_empty() {
        names.into_iter().cloned().collect()
    } else {
        to_columns(&query.fields, &names)
    });
    let rows = objects
        .iter()
        .map(|object| {
            columns
                .iter()
                .map(|col| object.get(col).map(|v| v.to_string()).unwrap_or_default())
                .collect()
        })
        .collect();
    Ok((columns, rows))
}

/// Returns column names in the order of fields. Every field has a column even without any values.
fn to_columns(fields: &[FieldPath], names: &BTreeSet<&String>) -> Vec<String> {
    let mut columns = Vec::new();
    for field in fields {
        let field = field.to_string();
        let prefix = format!("{field}.");
        let mut matched: Vec<_> = names
            .iter()
            .filter(|name| **name == &field || name.starts_with(&prefix))
            .map(|name| name.to_string())
            .collect();
        if matched.is_empty() {
            matched.push(field);
        }
        for name in matched {
            if !columns.contains(&name) {
                columns.push(name);
            }
        }
    }
    columns
}

pub fn try_decode_binary<'a>(
    decoder: &mut CdrDecoder<'a>,
    schema: &MessageSchema,
    data: &'a [u8],
) -> RosPeekResult<String> {
    let value = decoder.reset(data).decode(schema)?;

    Ok(serde_json::to_string_pretty(&value)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_to_columns() {
        let names = ["a.x", "a.y", "ab", "b"].map(String::from);
        let columns = |fields: &[&str]| {
            let fields: Vec<_> = fields.iter().map(|it| it.parse().unwrap()).collect();
            to_columns(&fields, &names.iter().collect())
        };
        assert_eq!(columns(&["b", "a"]), ["b", "a.x", "a.y"]);
        assert_eq!(columns(&["a.y", "a"]), ["a.y", "a.x"]);
        assert_eq!(columns(&["c", "b"]), ["c", "b"]);
    }
}
