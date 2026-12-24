mod command;
mod topic;

use anyhow::Context;
use clap::Parser;
use rospeek_app::backend::create_reader;
use rospeek_core::{BagReader, ExportFormat, RosPeekResult, export_topic};
use std::{
    collections::BTreeMap,
    io::{self, BufWriter, ErrorKind, Write},
    path::Path,
    process::ExitCode,
};

use crate::{
    command::{Command, DumpFormat},
    topic::ensure_topic,
};

#[derive(Parser)]
#[command(name = "rospeek", about = "Peek into rosbag files", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Write into stdout, and finish quietly if the reader such as `head` closes it.
fn print(write: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    match write(&mut out).and_then(|()| out.flush()) {
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

fn open_bag(bag: &Path) -> RosPeekResult<Box<dyn BagReader>> {
    create_reader(bag).with_context(|| format!("failed to open {}", bag.display()))
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // do not panic even if stderr is closed
            let _ = writeln!(io::stderr(), "error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> RosPeekResult<()> {
    match command {
        Command::Info { bag } => {
            let reader = open_bag(&bag)?;

            let stats = reader.stats();
            // group topics by namespace
            let mut grouped: BTreeMap<String, Vec<_>> = BTreeMap::new();
            for topic in reader.topics()? {
                let key = topic
                    .name
                    .split("/")
                    .find(|s| !s.is_empty())
                    .map(|s| format!("/{s}"))
                    .unwrap_or_else(|| "/".to_string());
                grouped.entry(key).or_default().push(topic);
            }

            print(|out| {
                writeln!(out, "{stats}")?;
                writeln!(out, "Topic Information:")?;
                for (_, mut topics) in grouped {
                    // sort topics by topic name
                    topics.sort_by(|a, b| a.name.cmp(&b.name));
                    for topic in topics {
                        writeln!(
                            out,
                            "   - Topic: {} | Type: {} | Count: {} | Serialization Format: {}",
                            topic.name, topic.type_name, topic.count, topic.serialization_format
                        )?;
                    }
                }
                Ok(())
            })?;
        }
        Command::Show {
            bag,
            topic,
            count,
            offset,
        } => {
            let reader = open_bag(&bag)?;
            ensure_topic(reader.as_ref(), &bag, &topic)?;

            let messages = reader.read_messages_range(&topic, None, None, count, offset)?;
            print(|out| {
                messages.iter().enumerate().try_for_each(|(i, msg)| {
                    writeln!(
                        out,
                        "[{}] t = {} ns, {} bytes",
                        i,
                        msg.timestamp,
                        msg.data.len()
                    )
                })
            })?;
        }
        Command::Dump {
            bag,
            topic,
            format,
            since,
            until,
            limit,
            offset,
        } => {
            let reader = open_bag(&bag)?;
            ensure_topic(reader.as_ref(), &bag, &topic)?;

            print(|out| writeln!(out, ">> Start decoding: {topic}"))?;
            print(|out| {
                writeln!(
                    out,
                    "✨Successfully opened bag, starting to decode messages"
                )
            })?;
            print(|out| writeln!(out, ">> Start dumping results into {format:?}"))?;
            let export_format = match format {
                DumpFormat::Json => ExportFormat::Json,
                DumpFormat::Csv => ExportFormat::Csv,
            };
            let filename = export_format.file_name(&topic);
            export_topic(
                reader.as_ref(),
                &topic,
                export_format,
                Path::new(&filename),
                since,
                until,
                limit,
                offset,
            )?;
            print(|out| writeln!(out, "✨Success to save {format:?} to: {filename}"))?;
        }
        Command::Tui { bag } => rospeek_tui::run(bag)?,
        #[cfg(feature = "gui")]
        Command::Gui { bag } => rospeek_gui::spawn_app(bag)?,
    }

    Ok(())
}
