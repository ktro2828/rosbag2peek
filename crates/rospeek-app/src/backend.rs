use std::{collections::HashMap, fs, path::Path, sync::Mutex};

use anyhow::bail;
use rospeek_core::{
    BagReader, BagStats, ExportFormat, Filter, MessageInfo, Query, RawMessage, RosPeekResult,
    SchemaSet, Stamp, Topic, export_topic, try_decode_series, try_find_messages,
};
use rospeek_db3::Db3Reader;
use rospeek_mcap::McapReader;

use crate::directory::DirectoryReader;

/// Reason why the delay is not available.
pub const NO_STAMP: &str = "Messages of this topic do not start with a stamp";

pub trait Backend: Send + Sync {
    fn open<P: AsRef<Path>>(path: P) -> RosPeekResult<Self>
    where
        Self: Sized;

    fn stats(&self) -> BagStats;

    fn topics(&self) -> RosPeekResult<Vec<Topic>>;

    fn schemas(&self, type_name: &str) -> RosPeekResult<SchemaSet>;

    fn read_messages(
        &self,
        topic: &str,
        start_ns: Option<u64>,
        limit: usize,
        offset: Option<usize>,
    ) -> RosPeekResult<Vec<RawMessage>>;

    /// Decodes all messages of a topic and writes them to a file.
    fn export(&self, topic: &str, format: ExportFormat, path: &Path) -> RosPeekResult<()>;

    /// Decodes a numeric field of all messages into pairs of the timestamp and the value.
    fn series(&self, topic: &str, path: &str) -> RosPeekResult<Vec<(u64, f64)>>;

    /// Reads the delay of all messages in seconds, which is from the stamp to the recorded time, into
    /// pairs of the timestamp and the delay. Messages whose stamps are not set are skipped.
    fn delays(&self, topic: &str) -> RosPeekResult<Vec<(u64, f64)>>;

    /// Finds messages that match the condition, and returns their timestamps and offsets in the order
    /// of time and then the offset.
    fn find(&self, topic: &str, filter: &Filter) -> RosPeekResult<Vec<(u64, usize)>>;

    /// Reads timestamps of all messages by the topic name, in the same order as messages.
    fn timestamps(&self) -> RosPeekResult<HashMap<String, Vec<u64>>>;
}

pub struct ReaderBackend {
    inner: Mutex<Box<dyn BagReader>>,
}

impl Backend for ReaderBackend {
    fn open<P: AsRef<Path>>(path: P) -> RosPeekResult<Self>
    where
        Self: Sized,
    {
        let reader = create_reader(path)?;

        Ok(Self {
            inner: Mutex::new(reader),
        })
    }

    fn stats(&self) -> BagStats {
        self.inner.lock().unwrap().stats().clone()
    }

    fn topics(&self) -> RosPeekResult<Vec<Topic>> {
        self.inner.lock().unwrap().topics()
    }

    fn schemas(&self, type_name: &str) -> RosPeekResult<SchemaSet> {
        SchemaSet::load(self.inner.lock().unwrap().as_ref(), type_name)
    }

    fn read_messages(
        &self,
        topic: &str,
        start_ns: Option<u64>,
        limit: usize,
        offset: Option<usize>,
    ) -> RosPeekResult<Vec<RawMessage>> {
        self.inner
            .lock()
            .unwrap()
            .read_messages_range(topic, start_ns, None, Some(limit), offset)
    }

    fn export(&self, topic: &str, format: ExportFormat, path: &Path) -> RosPeekResult<()> {
        let reader = self.inner.lock().unwrap();
        export_topic(reader.as_ref(), topic, format, path, &Query::default())?;
        Ok(())
    }

    fn series(&self, topic: &str, path: &str) -> RosPeekResult<Vec<(u64, f64)>> {
        try_decode_series(self.inner.lock().unwrap().as_ref(), topic, path)
    }

    fn delays(&self, topic: &str) -> RosPeekResult<Vec<(u64, f64)>> {
        // data of messages is not kept, which can be large
        let reader = self.inner.lock().unwrap();
        let mut infos = reader.read_message_infos(true)?;
        let infos = infos.remove(topic).unwrap_or_default();
        if infos.iter().any(|info| info.stamp == Stamp::Unreadable)
            && let Some(topic) = reader.topics()?.iter().find(|it| it.name == topic)
        {
            // stamps are also unreadable if the definition is not available, whose error is clearer
            SchemaSet::load(reader.as_ref(), &topic.type_name)?;
        }
        to_delays(infos)
    }

    fn find(&self, topic: &str, filter: &Filter) -> RosPeekResult<Vec<(u64, usize)>> {
        try_find_messages(self.inner.lock().unwrap().as_ref(), topic, filter)
    }

    fn timestamps(&self) -> RosPeekResult<HashMap<String, Vec<u64>>> {
        self.inner.lock().unwrap().read_timestamps()
    }
}

fn to_delays(mut messages: Vec<MessageInfo>) -> RosPeekResult<Vec<(u64, f64)>> {
    let has = |stamp| messages.iter().any(|message| message.stamp == stamp);
    let (has_no_stamp, is_unreadable) = (has(Stamp::None), has(Stamp::Unreadable));
    let is_unset = has(Stamp::Ns(0));
    // messages are not always stored in the order of time
    messages.sort_by_key(|message| message.log_time);
    let delays: Vec<_> = messages
        .iter()
        .filter_map(|message| Some((message.log_time, message.delay_sec()?)))
        .collect();

    if delays.is_empty() && has_no_stamp {
        bail!("{NO_STAMP}");
    }
    if delays.is_empty() && is_unreadable {
        bail!("Messages are compressed or broken");
    }
    if delays.is_empty() && is_unset {
        bail!("Stamps are not set");
    }
    Ok(delays)
}

/// Opens a bag file, or a directory made by `ros2 bag record`.
pub fn create_reader<P: AsRef<Path>>(bag: P) -> RosPeekResult<Box<dyn BagReader>> {
    // report a missing file as it is, regardless of the format
    if fs::metadata(&bag)?.is_dir() {
        Ok(Box::new(DirectoryReader::open(bag)?))
    } else {
        open_file(bag.as_ref())
    }
}

/// Opens a bag file by its extension.
pub(crate) fn open_file(bag: &Path) -> RosPeekResult<Box<dyn BagReader>> {
    let reader: Box<dyn BagReader> = match bag.extension().and_then(|ext| ext.to_str()) {
        Some("db3") => Box::new(Db3Reader::open(bag)?),
        Some("mcap") => Box::new(McapReader::open(bag)?),
        Some("zstd") => bail!(
            "Compressed files are not supported, decompress it with `zstd -d <FILE> -o <OUTPUT>`"
        ),
        _ => bail!("Unsupported bag format, expected .mcap or .db3"),
    };

    Ok(reader)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_to_delays() {
        let message = |log_time, stamp| MessageInfo {
            log_time,
            size: 0,
            stamp,
        };
        // sorted by the time, and messages without valid stamps are skipped
        let messages = vec![
            message(3_000_000_000, Stamp::Ns(3_500_000_000)),
            message(1_000_000_000, Stamp::Ns(900_000_000)),
            message(2_000_000_000, Stamp::Ns(0)),
            message(2_500_000_000, Stamp::Unreadable),
        ];
        let delays = to_delays(messages).unwrap();
        assert_eq!(delays, [(1_000_000_000, 0.1), (3_000_000_000, -0.5)]);

        assert!(to_delays(Vec::new()).unwrap().is_empty());
        let error = to_delays(vec![message(1, Stamp::Ns(0))]).unwrap_err();
        assert_eq!(error.to_string(), "Stamps are not set");
        let error = to_delays(vec![message(1, Stamp::None)]).unwrap_err();
        assert_eq!(error.to_string(), NO_STAMP);
        let error = to_delays(vec![message(1, Stamp::Unreadable)]).unwrap_err();
        assert!(error.to_string().contains("compressed"));
    }
}
