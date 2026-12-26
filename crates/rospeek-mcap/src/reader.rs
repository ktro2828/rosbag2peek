use std::{
    collections::{BTreeMap, HashMap, HashSet},
    convert::Infallible,
    fs::File,
    ops::ControlFlow,
    path::Path,
    sync::Arc,
};

use mcap::{Channel, Message, MessageStream, Summary};
use memmap2::Mmap;
use rospeek_core::{
    BagReader, BagStats, DefinitionEncoding, MessageDefinition, MessageInfo, MessageVisitor,
    RawMessage, RosPeekResult, StampReader, StorageType, Topic, ns_to_iso, size_gb,
    to_duration_sec,
};

pub struct McapReader {
    mmap: Mmap,
    stats: BagStats,
    topics: Vec<Topic>,
    definitions: HashMap<String, MessageDefinition>,
}

impl McapReader {
    fn as_stream(&self) -> RosPeekResult<MessageStream<'_>> {
        Ok(MessageStream::new(&self.mmap)?)
    }

    /// Converts all messages without keeping them, and groups the results by the topic name.
    fn map_messages<T>(
        &self,
        convert: impl Fn(&Message) -> T,
    ) -> RosPeekResult<HashMap<String, Vec<T>>> {
        let mut topics = HashMap::<String, Vec<T>>::new();
        for message in self.as_stream()? {
            let message = message?;
            let topic = &message.channel.topic;
            if let Some(values) = topics.get_mut(topic) {
                values.push(convert(&message));
            } else {
                topics.insert(topic.clone(), vec![convert(&message)]);
            }
        }
        Ok(topics)
    }
}

impl BagReader for McapReader {
    fn open<P: AsRef<Path>>(path: P) -> RosPeekResult<Self> {
        let fd = File::open(path.as_ref())?;
        let mmap = unsafe { Mmap::map(&fd) }?;

        let overview = match Overview::from_summary(&mmap) {
            Some(overview) => overview,
            None => Overview::from_messages(&mmap)?,
        };
        let (start_ns, end_ns) = (overview.start_ns, overview.end_ns);

        let stats = BagStats {
            path: path.as_ref().display().to_string(),
            size_bytes: size_gb(path),
            storage_type: StorageType::Mcap,
            duration_sec: to_duration_sec(start_ns, end_ns),
            start_time: ns_to_iso(start_ns),
            end_time: ns_to_iso(end_ns),
            start_ns,
            end_ns,
        };

        let topics = overview.topics();
        let definitions = overview.definitions();

        Ok(Self {
            mmap,
            stats,
            topics,
            definitions,
        })
    }

    fn stats(&self) -> &BagStats {
        &self.stats
    }

    fn topics(&self) -> RosPeekResult<Vec<Topic>> {
        Ok(self.topics.clone())
    }

    fn message_definition(&self, type_name: &str) -> RosPeekResult<Option<MessageDefinition>> {
        Ok(self.definitions.get(type_name).cloned())
    }

    fn read_messages(&self, topic_name: &str) -> RosPeekResult<Vec<RawMessage>> {
        self.read_messages_range(topic_name, None, None, None, None)
    }

    fn read_timestamps(&self) -> RosPeekResult<HashMap<String, Vec<u64>>> {
        self.map_messages(|message| message.log_time)
    }

    fn read_message_infos(
        &self,
        with_stamps: bool,
    ) -> RosPeekResult<HashMap<String, Vec<MessageInfo>>> {
        let stamps = match with_stamps {
            true => StampReader::new(self)?,
            false => StampReader::default(),
        };
        self.map_messages(|message| {
            let Ok(stamp) = stamps.read(&message.channel.topic, || {
                Ok::<_, Infallible>(&message.data)
            });
            MessageInfo {
                log_time: message.log_time,
                size: message.data.len() as u64,
                stamp,
            }
        })
    }

    fn visit_messages(
        &self,
        topic_names: &[&str],
        start_ns: Option<u64>,
        end_ns: Option<u64>,
        visit: &mut MessageVisitor,
    ) -> RosPeekResult<ControlFlow<()>> {
        if topic_names.is_empty() {
            return Ok(ControlFlow::Continue(()));
        }
        let topic_names: HashSet<_> = topic_names.iter().copied().collect();
        let range = start_ns.unwrap_or(0)..=end_ns.unwrap_or(u64::MAX);
        for message in self.as_stream()? {
            let message = message?;
            let topic = message.channel.topic.as_str();
            if range.contains(&message.log_time)
                && topic_names.contains(topic)
                && visit(topic, message.log_time, &message.data).is_break()
            {
                return Ok(ControlFlow::Break(()));
            }
        }
        Ok(ControlFlow::Continue(()))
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

            // the publish time is not used, because clocks of publishers can be different from the
            // one of the recorder, which the start and end of the bag are based on
            let ts = message.log_time;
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

/// Overview of an MCAP file, which is the source of statistics, topics and definitions.
struct Overview<'a> {
    start_ns: u64,
    end_ns: u64,
    /// Channels that have messages and the number of the messages, sorted by the channel ID.
    channels: BTreeMap<u16, (Arc<Channel<'a>>, u64)>,
}

impl<'a> Overview<'a> {
    /// Reads the summary section without scanning messages.
    ///
    /// Returns `None` if the summary is missing, broken or incomplete, because all of its contents
    /// are optional.
    fn from_summary(mcap: &'a [u8]) -> Option<Self> {
        let summary = Summary::read(mcap).ok()??;
        let stats = summary.stats?;

        let mut channels = BTreeMap::new();
        for (id, count) in stats.channel_message_counts {
            if count > 0 {
                channels.insert(id, (summary.channels.get(&id)?.clone(), count));
            }
        }
        let total: u64 = channels.values().map(|(_, count)| count).sum();

        (total == stats.message_count).then_some(Self {
            start_ns: stats.message_start_time,
            end_ns: stats.message_end_time,
            channels,
        })
    }

    /// Scans all messages.
    fn from_messages(mcap: &'a [u8]) -> RosPeekResult<Self> {
        let mut times: Option<(u64, u64)> = None;
        let mut channels = BTreeMap::new();

        for message in MessageStream::new(mcap)? {
            let message = message?;

            let time = message.log_time;
            let (start, end) = times.unwrap_or((time, time));
            times = Some((start.min(time), end.max(time)));

            channels
                .entry(message.channel.id)
                .or_insert_with(|| (message.channel.clone(), 0))
                .1 += 1;
        }

        let (start_ns, end_ns) = times.unwrap_or_default();
        Ok(Self {
            start_ns,
            end_ns,
            channels,
        })
    }

    /// Returns topics sorted by name. Channels sharing a topic are merged into one.
    fn topics(&self) -> Vec<Topic> {
        let mut topics = BTreeMap::<&str, Topic>::new();
        for (channel, count) in self.channels.values() {
            topics
                .entry(&channel.topic)
                .and_modify(|topic| topic.count += count)
                .or_insert_with(|| Topic {
                    id: channel.id,
                    name: channel.topic.clone(),
                    type_name: channel
                        .schema
                        .as_ref()
                        .map(|s| s.name.clone())
                        .unwrap_or_default(),
                    count: *count,
                    serialization_format: channel.message_encoding.clone(),
                    offered_qos_profiles: None,
                });
        }
        topics.into_values().collect()
    }

    /// Returns embedded definitions by the type name.
    fn definitions(&self) -> HashMap<String, MessageDefinition> {
        let mut definitions = HashMap::new();
        for (channel, _) in self.channels.values() {
            if let Some(schema) = &channel.schema
                && !definitions.contains_key(&schema.name)
                && let Some(definition) = to_definition(schema)
            {
                definitions.insert(schema.name.clone(), definition);
            }
        }
        definitions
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
