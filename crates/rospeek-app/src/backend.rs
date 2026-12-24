use std::{collections::HashMap, fs, path::Path, sync::Mutex};

use anyhow::bail;
use rospeek_core::{
    BagReader, BagStats, ExportFormat, RawMessage, RosPeekResult, SchemaSet, Topic, export_topic,
    try_decode_series,
};
use rospeek_db3::Db3Reader;
use rospeek_mcap::McapReader;

use crate::directory::DirectoryReader;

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
        export_topic(reader.as_ref(), topic, format, path, None, None, None, None)
    }

    fn series(&self, topic: &str, path: &str) -> RosPeekResult<Vec<(u64, f64)>> {
        try_decode_series(self.inner.lock().unwrap().as_ref(), topic, path)
    }

    fn timestamps(&self) -> RosPeekResult<HashMap<String, Vec<u64>>> {
        self.inner.lock().unwrap().read_timestamps()
    }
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
