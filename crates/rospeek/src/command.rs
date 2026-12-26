use std::path::PathBuf;

use clap::{Subcommand, ValueEnum};
use rospeek_app::health::ExpectedRate;
use rospeek_core::{BagTime, FieldPath, Filter, SearchText};

use crate::check::{parse_expected_rate, parse_positive};

/// Output file format for the dump command.
#[derive(Debug, Clone, ValueEnum)]
pub(crate) enum DumpFormat {
    /// JSON format
    Json,
    /// CSV format
    Csv,
}

/// Order of topics in the check command.
#[derive(Debug, Clone, ValueEnum)]
pub(crate) enum SortOrder {
    /// Alphabetical order
    Name,
    /// Largest first
    Size,
}

/// Order of topics in the info command.
#[derive(Debug, Clone, ValueEnum)]
pub(crate) enum TopicOrder {
    /// Alphabetical order of names
    Name,
    /// Alphabetical order of types
    Type,
    /// Largest number of messages first
    Count,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Show bag information and list all topics in the bag
    Info {
        #[arg(
            value_name = "BAG",
            help = "Path to the bag directory or [.db3, .mcap] file"
        )]
        bag: PathBuf,

        #[arg(
            long,
            value_name = "TEXT",
            help = "List only topics whose name or type includes the text"
        )]
        filter: Option<String>,

        #[arg(long, value_enum, default_value = "name", help = "Order of topics")]
        sort: TopicOrder,

        #[arg(long, help = "Print JSON, whose size is in bytes")]
        json: bool,
    },

    /// Show the time, size and content of messages of a topic
    Show {
        #[arg(
            value_name = "BAG",
            help = "Path to the bag directory or [.db3, .mcap] file"
        )]
        bag: PathBuf,

        #[arg(short, long, help = "Topic name to read messages (e.g. /tf)")]
        topic: String,

        #[arg(
            long,
            value_name = "FIELDS",
            value_delimiter = ',',
            help = "Fields to show, separated by commas (e.g. header.stamp,status[0].level) [default: all fields]"
        )]
        fields: Vec<FieldPath>,

        #[arg(
            long = "where",
            value_name = "CONDITION",
            help = "Show only messages that match (e.g. \"status.level >= 1\"), which can be repeated to match all"
        )]
        filters: Vec<Filter>,

        #[arg(
            long,
            value_name = "TIME",
            help = "Time since which to show messages (e.g. 2026-01-01T09:00:20Z or +10s from the start)"
        )]
        since: Option<BagTime>,

        #[arg(
            long,
            value_name = "TIME",
            help = "Time until which to show messages (e.g. 2026-01-01T09:00:20Z or +10s from the start)"
        )]
        until: Option<BagTime>,

        #[arg(
            short,
            long,
            visible_alias = "limit",
            help = "Maximum number of messages to show"
        )]
        count: Option<usize>,

        #[arg(long, help = "Number of messages to skip after filtering")]
        offset: Option<usize>,

        #[arg(
            long,
            conflicts_with = "fields",
            help = "Show only the time and size without the content"
        )]
        brief: bool,
    },

    /// Decode CDR-encoded messages and dump them in the specified format
    Dump {
        #[arg(
            value_name = "BAG",
            help = "Path to the bag directory or [.db3, .mcap] file"
        )]
        bag: PathBuf,

        #[arg(short, long, help = "Topic name to decode (e.g. /tf)")]
        topic: String,

        #[arg(
            short,
            long,
            value_enum,
            help = "Output format [default: from the extension of --output, or json]"
        )]
        format: Option<DumpFormat>,

        #[arg(
            short,
            long,
            value_name = "PATH",
            help = "File to write, or - for stdout [default: named after the topic in the current directory]"
        )]
        output: Option<PathBuf>,

        #[arg(
            long,
            value_name = "FIELDS",
            value_delimiter = ',',
            help = "Fields to dump, separated by commas (e.g. header.stamp,status[0].level) [default: all fields]"
        )]
        fields: Vec<FieldPath>,

        #[arg(
            long,
            help = "Add the time when messages were recorded in nanoseconds as `log_time`"
        )]
        log_time: bool,

        #[arg(
            long = "where",
            value_name = "CONDITION",
            help = "Dump only messages that match (e.g. \"status.level >= 1\"), which can be repeated to match all"
        )]
        filters: Vec<Filter>,

        #[arg(
            long,
            value_name = "TIME",
            help = "Time since which to read messages (e.g. 2026-01-01T09:00:20Z or +10s from the start)"
        )]
        since: Option<BagTime>,

        #[arg(
            long,
            value_name = "TIME",
            help = "Time until which to read messages (e.g. 2026-01-01T09:00:20Z or +10s from the start)"
        )]
        until: Option<BagTime>,

        #[arg(long, help = "Maximum number of messages to dump")]
        limit: Option<usize>,

        #[arg(long, help = "Number of messages to skip after filtering")]
        offset: Option<usize>,
    },

    /// Search string fields of all topics for a text
    ///
    /// Each line has the time when the message was recorded in nanoseconds, the topic, and the field with its value.
    Search {
        #[arg(
            value_name = "BAG",
            help = "Path to the bag directory or [.db3, .mcap] file"
        )]
        bag: PathBuf,

        #[arg(
            value_name = "TEXT",
            help = "Text to search for, which ignores the case of ASCII letters"
        )]
        text: SearchText,

        #[arg(
            short,
            long,
            help = "Topic to search, which can be repeated [default: all topics]"
        )]
        topic: Vec<String>,

        #[arg(
            long,
            value_name = "TIME",
            help = "Time since which to search messages (e.g. 2026-01-01T09:00:20Z or +10s from the start)"
        )]
        since: Option<BagTime>,

        #[arg(
            long,
            value_name = "TIME",
            help = "Time until which to search messages (e.g. 2026-01-01T09:00:20Z or +10s from the start)"
        )]
        until: Option<BagTime>,

        #[arg(long, help = "Maximum number of matches to show")]
        limit: Option<usize>,
    },

    /// Check the rate and size of topics, and find gaps
    ///
    /// Exits with 1 if any problems are found, and with 2 if the check fails.
    Check {
        #[arg(
            value_name = "BAG",
            help = "Path to the bag directory or [.db3, .mcap] file"
        )]
        bag: PathBuf,

        #[arg(
            short,
            long,
            help = "Topic to check, which can be repeated [default: all topics]"
        )]
        topic: Vec<String>,

        #[arg(
            long,
            value_name = "TOPIC=HZ",
            value_parser = parse_expected_rate,
            help = "Expected rate of a topic (e.g. /imu=100), which can be repeated"
        )]
        expect_rate: Vec<ExpectedRate>,

        #[arg(
            long,
            value_name = "PERCENT",
            value_parser = parse_positive,
            default_value = "10",
            help = "Allowed difference from the expected rate"
        )]
        rate_tolerance: f64,

        #[arg(
            long,
            value_name = "SEC",
            value_parser = parse_positive,
            help = "Maximum interval of messages [default: 5 times the period, at least 0.5]"
        )]
        max_gap: Option<f64>,

        #[arg(
            long,
            help = "Show the delay from the stamp of messages to the time they were recorded"
        )]
        delay: bool,

        #[arg(
            long,
            value_name = "SEC",
            value_parser = parse_positive,
            help = "Report delays longer than this in either direction. Implies --delay"
        )]
        max_delay: Option<f64>,

        #[arg(long, value_enum, default_value = "name", help = "Order of topics")]
        sort: SortOrder,
    },

    /// Browse a bag in the terminal
    Tui {
        #[arg(
            value_name = "BAG",
            help = "Path to the bag directory or [.db3, .mcap] file"
        )]
        bag: PathBuf,
    },

    /// Browse a bag in the GUI application
    #[cfg(feature = "gui")]
    Gui {
        #[arg(
            value_name = "BAG",
            help = "Path to the bag directory or [.db3, .mcap] file to open"
        )]
        bag: Option<PathBuf>,
    },
}
