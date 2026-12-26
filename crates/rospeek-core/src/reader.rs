use chrono::DateTime;
use std::{
    collections::HashMap,
    fmt::{Display, Formatter},
    ops::ControlFlow,
    path::Path,
};

use crate::{
    MessageDefinition, MessageInfo, RawMessage, RosPeekResult, SchemaSet, Stamp, Topic, read_stamp,
};

/// Callback with the topic name, the timestamp and the data of a message.
pub type MessageVisitor<'a> = dyn FnMut(&str, u64, &[u8]) -> ControlFlow<()> + 'a;

pub trait BagReader: Send {
    /// Opens a bag file at the given path.
    ///
    /// # Arguments
    /// * `path` - The path to the bag file.
    ///
    /// # Returns
    /// A result containing the opened bag reader or an error.
    fn open<P: AsRef<Path>>(path: P) -> RosPeekResult<Self>
    where
        Self: Sized;

    /// Returns statistics about the bag file.
    ///
    /// # Returns
    /// A reference to the statistics about the bag file.
    fn stats(&self) -> &BagStats;

    /// Returns a list of topics in the bag file.
    ///
    /// # Returns
    /// A result containing a vector of topics or an error.
    fn topics(&self) -> RosPeekResult<Vec<Topic>>;

    /// Returns the definition of a message type embedded in the bag file.
    ///
    /// # Arguments
    /// * `type_name` - Name of ROS message type, such as `foo_msgs/msg/Foo`.
    ///
    /// # Returns
    /// A result containing the definition, or `None` if the bag file has no usable definition for the type.
    fn message_definition(&self, type_name: &str) -> RosPeekResult<Option<MessageDefinition>>;

    /// Reads all messages from the bag file.
    ///
    /// # Arguments
    /// * `topic_name` - The name of the topic to read messages from.
    ///
    /// # Returns
    /// A result containing a vector of raw messages or an error.
    fn read_messages(&self, topic_name: &str) -> RosPeekResult<Vec<RawMessage>>;

    /// Reads timestamps of all messages without keeping their data.
    ///
    /// # Returns
    /// A result containing timestamps by the topic name or an error. They are in the same order as
    /// [`BagReader::read_messages`], so that the index can be used as the offset for paging.
    fn read_timestamps(&self) -> RosPeekResult<HashMap<String, Vec<u64>>> {
        self.topics()?
            .into_iter()
            .map(|topic| {
                let messages = self.read_messages(&topic.name)?;
                let timestamps = messages.iter().map(|message| message.timestamp).collect();
                Ok((topic.name, timestamps))
            })
            .collect()
    }

    /// Reads the recorded time, the size and the stamp of all messages without keeping their data.
    ///
    /// # Arguments
    /// * `with_stamps` - Whether to read stamps, which are [`Stamp::None`] otherwise.
    ///
    /// # Returns
    /// A result containing information of messages by the topic name or an error.
    fn read_message_infos(
        &self,
        with_stamps: bool,
    ) -> RosPeekResult<HashMap<String, Vec<MessageInfo>>> {
        let stamps = match with_stamps {
            true => StampReader::new(self)?,
            false => StampReader::default(),
        };
        self.topics()?
            .into_iter()
            .map(|topic| {
                let messages = self.read_messages(&topic.name)?;
                let infos = messages.iter().map(|message| {
                    Ok(MessageInfo {
                        log_time: message.timestamp,
                        size: message.data.len() as u64,
                        stamp: stamps.read(&topic.name, || RosPeekResult::Ok(&message.data))?,
                    })
                });
                let infos = infos.collect::<RosPeekResult<_>>()?;
                Ok((topic.name, infos))
            })
            .collect()
    }

    /// Visits messages of some topics within optional bounds, without keeping them.
    ///
    /// # Arguments
    /// * `topic_names` - The names of the topics to read messages from.
    /// * `start_ns` - Optional start timestamp (inclusive).
    /// * `end_ns` - Optional end timestamp (inclusive).
    /// * `visit` - Called with the topic name, the timestamp and the data of each message, and stops
    ///   reading by [`ControlFlow::Break`].
    ///
    /// # Returns
    /// A result containing whether it was stopped or an error. By default, messages are in the order
    /// of the topics. Readers that can read all topics at once visit them in the order of recording.
    fn visit_messages(
        &self,
        topic_names: &[&str],
        start_ns: Option<u64>,
        end_ns: Option<u64>,
        visit: &mut MessageVisitor,
    ) -> RosPeekResult<ControlFlow<()>> {
        for name in topic_names {
            for message in self.read_messages_range(name, start_ns, end_ns, None, None)? {
                if visit(name, message.timestamp, &message.data).is_break() {
                    return Ok(ControlFlow::Break(()));
                }
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    /// Reads messages from the bag file within optional bounds, with optional paging.
    ///
    /// # Arguments
    /// * `topic_name` - The name of the topic to read messages from.
    /// * `start_ns` - Optional start timestamp (inclusive).
    /// * `end_ns` - Optional end timestamp (inclusive).
    /// * `limit` - Optional maximum number of messages to return.
    /// * `offset` - Optional number of messages to skip after filtering.
    ///
    /// # Returns
    /// A result containing a vector of raw messages or an error.
    fn read_messages_range(
        &self,
        topic_name: &str,
        start_ns: Option<u64>,
        end_ns: Option<u64>,
        limit: Option<usize>,
        offset: Option<usize>,
    ) -> RosPeekResult<Vec<RawMessage>> {
        let mut messages = self.read_messages(topic_name)?;

        if let Some(start) = start_ns {
            messages.retain(|msg| msg.timestamp >= start);
        }
        if let Some(end) = end_ns {
            messages.retain(|msg| msg.timestamp <= end);
        }
        if let Some(offset) = offset {
            if offset < messages.len() {
                messages.drain(0..offset);
            } else {
                messages.clear();
            }
        }
        if let Some(limit) = limit
            && messages.len() > limit
        {
            messages.truncate(limit);
        }

        Ok(messages)
    }

    /// Reads messages from the bag file since a given timestamp.
    ///
    /// # Note
    /// This function reads all messages from the bag file and filters them based on the given timestamp.
    ///
    /// # Arguments
    /// * `topic_name` - The name of the topic to read messages from.
    /// * `since` - The timestamp to start reading messages from.
    ///
    /// # Returns
    /// A result containing a vector of raw messages or an error.
    fn read_messages_since(&self, topic_name: &str, since: u64) -> RosPeekResult<Vec<RawMessage>> {
        self.read_messages_range(topic_name, Some(since), None, None, None)
    }

    /// Reads messages from the bag file until a given timestamp.
    ///
    /// # Note
    /// This function reads all messages from the bag file and filters them based on the given timestamp.
    ///
    /// # Arguments
    /// * `topic_name` - The name of the topic to read messages from.
    /// * `until` - The timestamp to stop reading messages at.
    ///
    /// # Returns
    /// A result containing a vector of raw messages or an error.
    fn read_messages_until(&self, topic_name: &str, until: u64) -> RosPeekResult<Vec<RawMessage>> {
        self.read_messages_range(topic_name, None, Some(until), None, None)
    }

    /// Reads messages from the bag file between two timestamps.
    ///
    /// # Note
    /// This function reads all messages from the bag file and filters them based on the given timestamps.
    ///
    /// # Arguments
    /// * `topic_name` - The name of the topic to read messages from.
    /// * `since` - The timestamp to start reading messages from.
    /// * `until` - The timestamp to stop reading messages at.
    ///
    /// # Returns
    /// A result containing a vector of raw messages or an error.
    fn read_messages_between(
        &self,
        topic_name: &str,
        since: u64,
        until: u64,
    ) -> RosPeekResult<Vec<RawMessage>> {
        self.read_messages_range(topic_name, Some(since), Some(until), None, None)
    }
}

#[derive(Debug, Clone)]
pub struct BagStats {
    pub path: String,
    pub size_bytes: f64,
    pub storage_type: StorageType,
    pub duration_sec: f64,
    pub start_time: String,
    pub end_time: String,
    /// Start time in nanoseconds since the Unix epoch.
    pub start_ns: u64,
    /// End time in nanoseconds since the Unix epoch.
    pub end_ns: u64,
}

impl Display for BagStats {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        write!(
            f,
            "File:             {}\nBag size:         {:.3} GiB\nStorage type:     {}\nDuration:         {} s\nStart:            {}\nEnd:              {}",
            self.path,
            self.size_bytes,
            self.storage_type,
            self.duration_sec,
            self.start_time,
            self.end_time
        )
    }
}

#[derive(Debug, Clone)]
pub enum StorageType {
    Sqlite3,
    Mcap,
}

impl Display for StorageType {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

/// Reads stamps of messages from the beginning of their data. See [`SchemaSet::is_stamped`].
#[derive(Debug, Default)]
pub struct StampReader {
    /// Whether the definition is available, by the name of topics that have or can have stamps.
    topics: HashMap<String, bool>,
}

impl StampReader {
    /// Size of the data at the beginning of a message which is enough to read the stamp.
    pub const HEAD_SIZE: usize = 12;

    /// Creates a reader for topics in the bag.
    pub fn new<R: BagReader + ?Sized>(reader: &R) -> RosPeekResult<Self> {
        // whether the type is stamped, or `None` if it is unknown
        let mut types = HashMap::<String, Option<bool>>::new();
        let mut topics = HashMap::new();
        for topic in reader.topics()? {
            let is_stamped = match types.get(&topic.type_name) {
                Some(&is_stamped) => is_stamped,
                None => {
                    let definition = reader.message_definition(&topic.type_name)?;
                    let schemas = definition.and_then(|it| SchemaSet::from_definition(&it).ok());
                    let is_stamped = schemas.map(|schemas| schemas.is_stamped());
                    types.insert(topic.type_name, is_stamped);
                    is_stamped
                }
            };
            if is_stamped != Some(false) {
                topics.insert(topic.name, is_stamped.is_some());
            }
        }
        Ok(Self { topics })
    }

    /// Reads the stamp of a message.
    ///
    /// # Arguments
    /// * `topic_name` - Name of the topic.
    /// * `read_head` - Returns the data, or at least the first [`Self::HEAD_SIZE`] bytes of it. It
    ///   is called only if the data is necessary.
    pub fn read<T: AsRef<[u8]>, E>(
        &self,
        topic_name: &str,
        read_head: impl FnOnce() -> Result<T, E>,
    ) -> Result<Stamp, E> {
        Ok(match self.topics.get(topic_name) {
            None => Stamp::None,
            Some(false) => Stamp::Unreadable,
            Some(true) => match read_stamp(read_head()?.as_ref()) {
                Some(ns) => Stamp::Ns(ns),
                None => Stamp::Unreadable,
            },
        })
    }
}

/// Returns the size of a file in GB.
///
/// # Arguments
/// * `path` - The path to the file.
///
/// # Returns
/// The size of the file in GB.
pub fn size_gb<P: AsRef<Path>>(path: P) -> f64 {
    let size_bytes = path.as_ref().metadata().unwrap().len() as f64;
    size_bytes / (1024.0 * 1024.0 * 1024.0)
}

/// Converts nanoseconds to ISO 8601 format.
///
/// # Arguments
/// * `ns` - The nanoseconds since the Unix epoch.
///
/// # Examples
/// ```
/// use rospeek_core::ns_to_iso;
///
/// assert_eq!(ns_to_iso(1630456800000000000), "2021-09-01 00:40:00");
/// ```
pub fn ns_to_iso(ns: u64) -> String {
    let secs = (ns / 1_000_000_000) as i64;
    let nsecs = (ns % 1_000_000_000) as u32;
    let date = DateTime::from_timestamp(secs, nsecs).unwrap();
    date.format("%Y-%m-%d %H:%M:%S").to_string()
}

/// Converts nanoseconds to duration in seconds.
///
/// # Arguments
/// * `start_ns` - The start time in nanoseconds.
/// * `end_ns` - The end time in nanoseconds.
///
/// # Examples
/// ```
/// use rospeek_core::to_duration_sec;
///
/// assert_eq!(to_duration_sec(1630456800000000000, 1630456860000000000), 60.0);
/// ```
pub fn to_duration_sec(start_ns: u64, end_ns: u64) -> f64 {
    if end_ns > start_ns {
        (end_ns - start_ns) as f64 / 1_000_000_000.0
    } else {
        0.0
    }
}
