use std::{collections::HashMap, fs::File, path::Path};

use mcap::MessageStream;
use memmap2::Mmap;
use rospeek_core::{
    BagReader, BagStats, DefinitionEncoding, MessageDefinition, RawMessage, RosPeekResult,
    StorageType, Topic, ns_to_iso, size_gb, to_duration_sec,
};

pub struct McapReader {
    mmap: Mmap,
    stats: BagStats,
    definitions: HashMap<String, MessageDefinition>,
}

impl McapReader {
    fn as_stream(&self) -> RosPeekResult<MessageStream<'_>> {
        Ok(MessageStream::new(&self.mmap)?)
    }
}

impl BagReader for McapReader {
    fn open<P: AsRef<Path>>(path: P) -> RosPeekResult<Self> {
        let fd = File::open(path.as_ref())?;
        let mmap = unsafe { Mmap::map(&fd) }?;

        // TODO(kto2828): Implement stats calculation
        let mut start_ns = u64::MAX;
        let mut end_ns = u64::MIN;
        let mut definitions = HashMap::new();

        let stream = MessageStream::new(&mmap)?;

        for message_result in stream.into_iter() {
            let message = message_result?;

            let log_time = message.log_time;

            if log_time < start_ns {
                start_ns = log_time;
            }
            if log_time > end_ns {
                end_ns = log_time;
            }

            if let Some(schema) = &message.channel.schema
                && !definitions.contains_key(&schema.name)
                && let Some(definition) = to_definition(schema)
            {
                definitions.insert(schema.name.clone(), definition);
            }
        }

        let stats = BagStats {
            path: path.as_ref().display().to_string(),
            size_bytes: size_gb(path),
            storage_type: StorageType::Mcap,
            duration_sec: to_duration_sec(start_ns, end_ns),
            start_time: ns_to_iso(start_ns),
            end_time: ns_to_iso(end_ns),
        };

        Ok(Self {
            mmap,
            stats,
            definitions,
        })
    }

    fn stats(&self) -> &BagStats {
        &self.stats
    }

    fn topics(&self) -> RosPeekResult<Vec<Topic>> {
        let stream = self.as_stream()?;

        let topic_map: Result<HashMap<String, Topic>, anyhow::Error> = stream.into_iter().try_fold(
            HashMap::<String, Topic>::new(),
            |mut acc, message_result| {
                let message = message_result?;
                let topic_name = message.channel.topic.clone();

                acc.entry(topic_name.clone())
                    .and_modify(|topic| topic.count += 1)
                    .or_insert_with(|| Topic {
                        id: message.channel.id,
                        name: topic_name,
                        type_name: message
                            .channel
                            .schema
                            .as_ref()
                            .map(|s| s.name.clone())
                            .unwrap_or_default(),
                        count: 1,
                        serialization_format: message.channel.message_encoding.clone(),
                        offered_qos_profiles: None,
                    });

                Ok(acc)
            },
        );

        topic_map.map(|map| map.into_values().collect())
    }

    fn message_definition(&self, type_name: &str) -> RosPeekResult<Option<MessageDefinition>> {
        Ok(self.definitions.get(type_name).cloned())
    }

    fn read_messages(&self, topic_name: &str) -> RosPeekResult<Vec<RawMessage>> {
        self.read_messages_range(topic_name, None, None, None, None)
    }

    fn read_messages_range(
        &self,
        topic_name: &str,
        start_ns: Option<u64>,
        end_ns: Option<u64>,
        limit: Option<usize>,
        offset: Option<usize>,
    ) -> RosPeekResult<Vec<RawMessage>> {
        let stream = self.as_stream()?;
        let mut results = Vec::new();
        let mut skipped = 0usize;

        for message_result in stream.into_iter() {
            let message = match message_result {
                Ok(message) => message,
                Err(e) => return Err(anyhow::Error::from(e)),
            };

            if message.channel.topic != topic_name {
                continue;
            }

            let ts = message.publish_time;
            if let Some(start) = start_ns
                && ts < start
            {
                continue;
            }
            if let Some(end) = end_ns
                && ts > end
            {
                continue;
            }

            if let Some(offset) = offset
                && skipped < offset
            {
                skipped += 1;
                continue;
            }

            results.push(RawMessage {
                timestamp: ts,
                topic_id: message.channel.id,
                data: message.data.into(),
            });

            if let Some(limit) = limit
                && results.len() >= limit
            {
                break;
            }
        }

        Ok(results)
    }
}

/// Converts an MCAP schema to a message definition.
///
/// Returns `None` if the encoding is unsupported or the schema is empty, which means that
/// the recorder could not find the definition.
fn to_definition(schema: &mcap::Schema) -> Option<MessageDefinition> {
    let encoding = DefinitionEncoding::from_name(&schema.encoding)?;
    if schema.data.is_empty() {
        return None;
    }
    Some(MessageDefinition {
        type_name: schema.name.clone(),
        encoding,
        // comments in the definition are not guaranteed to be valid UTF-8
        text: String::from_utf8_lossy(&schema.data).into_owned(),
    })
}
