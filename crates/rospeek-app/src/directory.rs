use std::{
    collections::{BTreeMap, HashMap},
    fs,
    ops::ControlFlow,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use rospeek_core::{
    BagReader, BagStats, MessageDefinition, MessageInfo, MessageVisitor, RawMessage, RosPeekResult,
    Topic, ns_to_iso, to_duration_sec,
};
use yaml_rust2::YamlLoader;

use crate::backend::open_file;

const METADATA: &str = "metadata.yaml";

/// Reader of a directory made by `ros2 bag record`, which reads split files as one bag.
pub struct DirectoryReader {
    /// Split files in the order of recording.
    files: Vec<SplitFile>,
    stats: BagStats,
    topics: Vec<Topic>,
}

struct SplitFile {
    reader: Box<dyn BagReader>,
    /// Number of messages by the topic name.
    counts: HashMap<String, u64>,
}

impl DirectoryReader {
    fn topic(&self, name: &str) -> RosPeekResult<&Topic> {
        self.topics
            .iter()
            .find(|topic| topic.name == name)
            .with_context(|| format!("Topic not found: {name}"))
    }

    /// Reads all files, and concatenates the results of each topic.
    fn merge_files<T>(
        &self,
        read: impl Fn(&dyn BagReader) -> RosPeekResult<HashMap<String, Vec<T>>>,
    ) -> RosPeekResult<HashMap<String, Vec<T>>> {
        let mut merged = HashMap::<String, Vec<T>>::new();
        for file in &self.files {
            for (topic, values) in read(file.reader.as_ref())? {
                merged.entry(topic).or_default().extend(values);
            }
        }
        Ok(merged)
    }
}

impl BagReader for DirectoryReader {
    fn open<P: AsRef<Path>>(path: P) -> RosPeekResult<Self> {
        let directory = path.as_ref();

        let mut files = Vec::new();
        let mut topics = BTreeMap::<String, Topic>::new();
        for file in find_files(directory)? {
            let name = file.file_name().unwrap_or_default().display();
            let reader = open_file(&file).with_context(|| name.to_string())?;
            let mut counts = HashMap::new();
            for topic in reader.topics()? {
                counts.insert(topic.name.clone(), topic.count);
                topics
                    .entry(topic.name.clone())
                    .and_modify(|merged| merged.count += topic.count)
                    .or_insert(topic);
            }
            files.push(SplitFile { reader, counts });
        }

        let stats = merge_stats(directory, &files)?;
        Ok(Self {
            files,
            stats,
            topics: topics.into_values().collect(),
        })
    }

    fn stats(&self) -> &BagStats {
        &self.stats
    }

    fn topics(&self) -> RosPeekResult<Vec<Topic>> {
        Ok(self.topics.clone())
    }

    fn message_definition(&self, type_name: &str) -> RosPeekResult<Option<MessageDefinition>> {
        // a split file only has definitions of the topics in it
        for file in &self.files {
            if let Some(definition) = file.reader.message_definition(type_name)? {
                return Ok(Some(definition));
            }
        }
        Ok(None)
    }

    fn read_messages(&self, topic_name: &str) -> RosPeekResult<Vec<RawMessage>> {
        self.read_messages_range(topic_name, None, None, None, None)
    }

    fn read_timestamps(&self) -> RosPeekResult<HashMap<String, Vec<u64>>> {
        self.merge_files(|reader| reader.read_timestamps())
    }

    fn read_message_infos(
        &self,
        with_stamps: bool,
    ) -> RosPeekResult<HashMap<String, Vec<MessageInfo>>> {
        self.merge_files(|reader| reader.read_message_infos(with_stamps))
    }

    fn visit_messages(
        &self,
        topic_names: &[&str],
        start_ns: Option<u64>,
        end_ns: Option<u64>,
        visit: &mut MessageVisitor,
    ) -> RosPeekResult<ControlFlow<()>> {
        for file in &self.files {
            // skip the whole file without reading it
            let has_topic = topic_names
                .iter()
                .any(|name| file.counts.contains_key(*name));
            let stats = file.reader.stats();
            let is_before = start_ns.is_some_and(|start| stats.end_ns < start);
            let is_after = end_ns.is_some_and(|end| stats.start_ns > end);
            if !has_topic || is_before || is_after {
                continue;
            }

            let flow = file
                .reader
                .visit_messages(topic_names, start_ns, end_ns, visit)?;
            if flow.is_break() {
                return Ok(flow);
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
        let topic_id = self.topic(topic_name)?.id;
        let is_bounded = start_ns.is_some() || end_ns.is_some();
        let mut remaining = limit;
        let mut offset = offset.unwrap_or(0);
        let mut results = Vec::new();

        for file in &self.files {
            if remaining == Some(0) {
                break;
            }
            let Some(&count) = file.counts.get(topic_name) else {
                continue;
            };
            let count = count as usize;
            // skip the whole file without reading it, which matters for paging
            if !is_bounded && offset >= count {
                offset -= count;
                continue;
            }

            // the number of skipped messages is necessary for the next file, so skip them here
            let file_limit = remaining.map(|limit| limit.saturating_add(offset));
            let mut messages = file
                .reader
                .read_messages_range(topic_name, start_ns, end_ns, file_limit, None)?;
            let skipped = offset.min(messages.len());
            messages.drain(..skipped);
            offset -= skipped;

            if let Some(remaining) = &mut remaining {
                *remaining -= messages.len();
            }
            results.extend(messages.into_iter().map(|message| RawMessage {
                // the same topic may have different IDs among files
                topic_id,
                ..message
            }));
        }
        Ok(results)
    }
}

/// Returns bag files in the directory in the order of recording.
fn find_files(directory: &Path) -> RosPeekResult<Vec<PathBuf>> {
    let metadata = directory.join(METADATA);
    if metadata.exists() {
        let text = fs::read_to_string(&metadata)
            .with_context(|| format!("Failed to read {}", metadata.display()))?;
        let names = parse_file_paths(&text)
            .with_context(|| format!("Failed to parse {}", metadata.display()))?;
        return names
            .iter()
            .map(|name| resolve(directory, name))
            .collect::<RosPeekResult<_>>();
    }

    // the metadata is missing if the recording was interrupted
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "db3" || extension == "mcap")
        {
            files.push(path);
        }
    }
    match files.len() {
        0 => bail!("No bag files in the directory"),
        1 => Ok(files),
        // they are not always split files of the same bag
        count => bail!(
            "{METADATA} is missing in the directory with {count} bag files. \
             Open one of them, or run `ros2 bag reindex` to restore it"
        ),
    }
}

/// Reads `relative_file_paths` in `metadata.yaml`.
fn parse_file_paths(text: &str) -> RosPeekResult<Vec<String>> {
    let documents = YamlLoader::load_from_str(text)?;
    let paths = documents
        .first()
        .and_then(|root| root["rosbag2_bagfile_information"]["relative_file_paths"].as_vec())
        .context("`relative_file_paths` is missing")?;
    if paths.is_empty() {
        bail!("`relative_file_paths` is empty");
    }
    paths
        .iter()
        .map(|path| {
            let path = path.as_str().context("Invalid `relative_file_paths`")?;
            Ok(path.to_string())
        })
        .collect()
}

fn resolve(directory: &Path, name: &str) -> RosPeekResult<PathBuf> {
    let path = directory.join(name);
    if path.exists() {
        return Ok(path);
    }
    // old versions of rosbag2 wrote paths including the directory, such as `foo/foo_0.db3`
    Path::new(name)
        .file_name()
        .map(|name| directory.join(name))
        .filter(|path| path.exists())
        .with_context(|| format!("{name} in {METADATA} is not found in the directory"))
}

fn merge_stats(directory: &Path, files: &[SplitFile]) -> RosPeekResult<BagStats> {
    let all = || files.iter().map(|file| file.reader.stats());
    // the time of a file without messages is zero
    let recorded = || all().filter(|stats| stats.end_ns > 0);
    let start_ns = recorded().map(|stats| stats.start_ns).min().unwrap_or(0);
    let end_ns = recorded().map(|stats| stats.end_ns).max().unwrap_or(0);

    Ok(BagStats {
        path: directory.display().to_string(),
        size_bytes: all().map(|stats| stats.size_bytes).sum(),
        storage_type: all().next().context("No bag files")?.storage_type.clone(),
        duration_sec: to_duration_sec(start_ns, end_ns),
        start_time: ns_to_iso(start_ns),
        end_time: ns_to_iso(end_ns),
        start_ns,
        end_ns,
    })
}
