use std::path::PathBuf;

use clap::{Subcommand, ValueEnum};

/// Output file format for the dump command.
#[derive(Debug, Clone, ValueEnum)]
pub(crate) enum DumpFormat {
    /// JSON format
    Json,
    /// CSV format
    Csv,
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
    },

    /// Show the first N messages of a topic
    Show {
        #[arg(
            value_name = "BAG",
            help = "Path to the bag directory or [.db3, .mcap] file"
        )]
        bag: PathBuf,

        #[arg(short, long, help = "Topic name to read messages (e.g. /tf)")]
        topic: String,

        #[arg(short, long, help = "Number of messages to show")]
        count: Option<usize>,

        #[arg(long, help = "Number of messages to skip after filtering")]
        offset: Option<usize>,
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
            default_value = "json",
            help = "Output format"
        )]
        format: DumpFormat,

        #[arg(long, help = "Timestamp in nanoseconds since which to read messages")]
        since: Option<u64>,

        #[arg(long, help = "Timestamp in nanoseconds until which to read messages")]
        until: Option<u64>,

        #[arg(long, help = "Maximum number of messages to dump")]
        limit: Option<usize>,

        #[arg(long, help = "Number of messages to skip after filtering")]
        offset: Option<usize>,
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
