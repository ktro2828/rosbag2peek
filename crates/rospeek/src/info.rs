use std::{
    cmp::Reverse,
    io::{self, Write},
};

use rospeek_app::{
    format::{format_bytes, format_count, format_duration, format_storage},
    topics::matches_filter,
};
use rospeek_core::{BagReader, RosPeekResult, StorageType, Topic, ns_to_iso};
use serde::Serialize;

use crate::command::TopicOrder;

/// Overview of a bag, whose fields are the ones of `info --json`.
#[derive(Serialize)]
pub(crate) struct Info {
    path: String,
    format: &'static str,
    size_bytes: u64,
    duration_sec: f64,
    /// Times are `None` if the bag has no messages.
    start_time: Option<String>,
    end_time: Option<String>,
    start_ns: Option<u64>,
    end_ns: Option<u64>,
    /// Number of messages and topics in the bag, including topics that are not listed.
    message_count: u64,
    topic_count: usize,
    topics: Vec<TopicInfo>,
    #[serde(skip)]
    storage_type: StorageType,
}

#[derive(Serialize)]
struct TopicInfo {
    name: String,
    #[serde(rename = "type")]
    type_name: String,
    message_count: u64,
    serialization_format: String,
}

impl Info {
    /// Collects the overview of a bag.
    ///
    /// # Arguments
    /// * `filter` - Text in the name or the type of topics to list, whose case is ignored.
    pub(crate) fn new(
        reader: &dyn BagReader,
        filter: Option<&str>,
        order: TopicOrder,
    ) -> RosPeekResult<Self> {
        let stats = reader.stats();
        let mut topics = reader.topics()?;
        let message_count = topics.iter().map(|topic| topic.count).sum();
        let topic_count = topics.len();

        if let Some(filter) = filter.map(str::to_lowercase) {
            topics.retain(|topic| matches_filter(topic, &filter));
        }
        topics.sort_by(|a, b| a.name.cmp(&b.name));
        // topics with the same type or count are still in the order of names
        match order {
            TopicOrder::Name => {}
            TopicOrder::Type => topics.sort_by(|a, b| a.type_name.cmp(&b.type_name)),
            TopicOrder::Count => topics.sort_by_key(|topic| Reverse(topic.count)),
        }

        let recorded = |ns| (message_count > 0).then_some(ns);
        let (start_ns, end_ns) = (recorded(stats.start_ns), recorded(stats.end_ns));
        Ok(Self {
            path: stats.path.clone(),
            format: match stats.storage_type {
                StorageType::Mcap => "mcap",
                StorageType::Sqlite3 => "sqlite3",
            },
            // the size in the statistics is in GiB
            size_bytes: (stats.size_bytes * 1024f64.powi(3)).round() as u64,
            duration_sec: stats.duration_sec,
            start_time: start_ns.map(to_rfc3339),
            end_time: end_ns.map(to_rfc3339),
            start_ns,
            end_ns,
            message_count,
            topic_count,
            topics: topics.into_iter().map(TopicInfo::from).collect(),
            storage_type: stats.storage_type.clone(),
        })
    }

    pub(crate) fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut *out, self)?;
        writeln!(out)
    }

    pub(crate) fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        // not rounded, so that no messages are lost if the end is passed to `--until`
        let time = |ns: Option<u64>| match ns {
            Some(ns) => format!("{}.{:09} UTC", ns_to_iso(ns), ns % 1_000_000_000),
            None => "-".to_string(),
        };
        let topics = match (self.topics.len(), self.topic_count) {
            (listed, all) if listed == all => all.to_string(),
            (listed, all) => format!("{listed} of {all}"),
        };
        for (label, value) in [
            ("Path", self.path.clone()),
            ("Format", format_storage(&self.storage_type).to_string()),
            ("Size", format_bytes(self.size_bytes)),
            ("Duration", format_duration(self.duration_sec)),
            ("Start", time(self.start_ns)),
            ("End", time(self.end_ns)),
            ("Messages", format_count(self.message_count)),
            ("Topics", topics),
        ] {
            writeln!(out, "{:<10} {value}", format!("{label}:"))?;
        }
        if self.topics.is_empty() {
            return Ok(());
        }

        let names = self.topics.iter().map(|topic| topic.name.len());
        let width = names.max().unwrap_or(0).max(5);
        writeln!(out, "\n{:width$}  {:>9}  Type", "Topic", "Count")?;
        for topic in &self.topics {
            let count = format_count(topic.message_count);
            writeln!(
                out,
                "{:width$}  {count:>9}  {}",
                topic.name, topic.type_name
            )?;
        }
        Ok(())
    }
}

impl From<Topic> for TopicInfo {
    fn from(topic: Topic) -> Self {
        Self {
            name: topic.name,
            type_name: topic.type_name,
            message_count: topic.count,
            serialization_format: topic.serialization_format,
        }
    }
}

fn to_rfc3339(ns: u64) -> String {
    let time = ns_to_iso(ns).replace(' ', "T");
    format!("{time}.{:09}Z", ns % 1_000_000_000)
}
