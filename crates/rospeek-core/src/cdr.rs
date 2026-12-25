use std::{
    collections::{BTreeSet, HashMap},
    io::{Cursor, Read},
    sync::Arc,
};

use anyhow::{Context, bail};
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};
use serde_json::{Value, json};

use crate::{
    BagReader, FieldType, MessageField, MessageSchema, RosPeekResult, SchemaSet, Topic,
    flatten_json,
};

/// First bytes of data compressed by zstd. CDR-encoded data never starts with them, because its
/// first byte is always 0.
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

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
    /// Whether the data was compressed by `ros2 bag record --compression-mode message`.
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
        if self.is_compressed {
            bail!("Message is compressed, run `ros2 bag convert` first");
        }
        self.decode_fields(schema)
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

    fn decode_u32(&mut self) -> RosPeekResult<u32> {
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
        let len = self.decode_u32()? as usize;
        let mut buf = vec![0u8; len];
        self.cursor.read_exact(&mut buf)?;
        if buf.last() == Some(&0) {
            buf.pop(); // null terminator (optional in ROS 2)
        }
        Ok(String::from_utf8(buf)?)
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

fn find_topic(reader: &dyn BagReader, topic: &str) -> RosPeekResult<Topic> {
    reader
        .topics()?
        .into_iter()
        .find(|t| t.name == topic)
        .ok_or_else(|| anyhow::anyhow!("Topic not found: {topic}"))
}

/// Decodes messages for a given topic into JSON parallel.
///
/// # Arguments
/// * `reader` - The bag reader to read messages from.
/// * `topic` - The topic to decode messages for.
/// * `since` - The start time to decode messages from.
/// * `until` - The end time to decode messages to.
/// * `limit` - Optional maximum number of messages to decode.
/// * `offset` - Optional number of messages to skip after filtering.
///
/// # Returns
/// A vector of JSON values representing the decoded messages.
pub fn try_decode_json(
    reader: &dyn BagReader,
    topic: &str,
    since: Option<u64>,
    until: Option<u64>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> RosPeekResult<Vec<serde_json::Value>> {
    let topic_info = find_topic(reader, topic)?;

    let schemas = SchemaSet::load(reader, &topic_info.type_name)?;

    let messages = reader.read_messages_range(topic, since, until, limit, offset)?;

    let values = messages
        .par_iter()
        .map_init(
            || CdrDecoder::from_schemas(&schemas),
            |decoder, msg| decoder.reset(&msg.data).decode(schemas.root()),
        )
        .collect::<RosPeekResult<Vec<_>>>()?;

    Ok(values)
}

/// Decode a topic into a CSV format.
///
/// # Arguments
/// * `reader` - The bag reader to read messages from.
/// * `topic` - The topic to decode.
/// * `since` - The start time to decode messages from.
/// * `until` - The end time to decode messages to.
/// * `limit` - Optional maximum number of messages to decode.
/// * `offset` - Optional number of messages to skip after filtering.
///
/// # Returns
/// A tuple containing the column names and rows of the decoded CSV.
pub fn try_decode_csv(
    reader: &dyn BagReader,
    topic: &str,
    since: Option<u64>,
    until: Option<u64>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> RosPeekResult<(BTreeSet<String>, Vec<Vec<String>>)> {
    let json_values = try_decode_json(reader, topic, since, until, limit, offset)?;

    let objects = json_values
        .iter()
        .filter_map(Value::as_object)
        .map(flatten_json)
        .collect::<RosPeekResult<Vec<_>>>()?;

    // messages can have different columns, because empty arrays are not included
    let columns: BTreeSet<_> = objects
        .iter()
        .flat_map(|object| object.keys().cloned())
        .collect();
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

pub fn try_decode_binary<'a>(
    decoder: &mut CdrDecoder<'a>,
    schema: &MessageSchema,
    data: &'a [u8],
) -> RosPeekResult<String> {
    let value = decoder.reset(data).decode(schema)?;

    Ok(serde_json::to_string_pretty(&value)?)
}
