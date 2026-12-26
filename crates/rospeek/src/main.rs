mod check;
mod command;
mod search;
mod topic;

use anyhow::{Context, ensure};
use clap::Parser;
use rospeek_app::{
    backend::create_reader,
    format::format_time,
    health::{self, CheckOptions},
};
use rospeek_core::{
    BagReader, BagTime, ExportFormat, Query, RosPeekResult, SearchQuery, export_topic,
};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    io::{self, BufWriter, ErrorKind, Write},
    path::Path,
    process::ExitCode,
};

use crate::{
    check::write_report,
    command::{Command, DumpFormat, SortOrder},
    search::write_matches,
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

/// Converts the times given by the user into nanoseconds since the Unix epoch.
fn resolve_range(
    reader: &dyn BagReader,
    since: Option<BagTime>,
    until: Option<BagTime>,
) -> RosPeekResult<(Option<u64>, Option<u64>)> {
    let start_ns = reader.stats().start_ns;
    let since = since.map(|time| time.resolve(start_ns));
    let until = until.map(|time| time.resolve(start_ns));
    if let (Some(since), Some(until)) = (since, until) {
        ensure!(
            since <= until,
            "--since ({} UTC) is later than --until ({} UTC)",
            format_time(since),
            format_time(until)
        );
    }
    Ok((since, until))
}

fn main() -> ExitCode {
    let command = Cli::parse().command;
    // 1 means that the check found problems
    let failure = match command {
        Command::Check { .. } => ExitCode::from(2),
        _ => ExitCode::FAILURE,
    };
    match run(command) {
        Ok(code) => code,
        Err(e) => {
            // do not panic even if stderr is closed
            let _ = writeln!(io::stderr(), "error: {e:#}");
            failure
        }
    }
}

fn run(command: Command) -> RosPeekResult<ExitCode> {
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
            fields,
            log_time,
            filters,
            since,
            until,
            limit,
            offset,
        } => {
            let reader = open_bag(&bag)?;
            ensure_topic(reader.as_ref(), &bag, &topic)?;
            let (since, until) = resolve_range(reader.as_ref(), since, until)?;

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
            let query = Query {
                fields,
                log_time,
                filters,
                since,
                until,
                limit,
                offset,
            };
            let filename = export_format.file_name(&topic);
            let count = export_topic(
                reader.as_ref(),
                &topic,
                export_format,
                Path::new(&filename),
                &query,
            )?;
            print(|out| writeln!(out, ">> Dumped messages: {count}"))?;
            print(|out| writeln!(out, "✨Success to save {format:?} to: {filename}"))?;
        }
        Command::Search {
            bag,
            text,
            topic,
            since,
            until,
            limit,
        } => {
            let reader = open_bag(&bag)?;
            for name in &topic {
                ensure_topic(reader.as_ref(), &bag, name)?;
            }
            let (since, until) = resolve_range(reader.as_ref(), since, until)?;
            let query = SearchQuery {
                text,
                topics: topic,
                since,
                until,
            };
            let mut result = Ok(Vec::new());
            print(|out| {
                let (written, skipped) = write_matches(out, reader.as_ref(), &query, limit);
                result = skipped;
                written
            })?;
            let skipped = result?;
            for topic in &skipped {
                // do not panic even if stderr is closed
                let _ = writeln!(
                    io::stderr(),
                    "warning: {} was not fully searched: {}",
                    topic.topic,
                    topic.reason
                );
            }
            // the result is incomplete for what the user asked for
            if !query.topics.is_empty() && !skipped.is_empty() {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Check {
            bag,
            topic,
            expect_rate,
            rate_tolerance,
            max_gap,
            delay,
            max_delay,
            sort,
        } => {
            let options = CheckOptions {
                topics: topic,
                max_gap_sec: max_gap,
                max_delay_sec: max_delay,
                expected_rates: expect_rate,
                rate_tolerance: rate_tolerance / 100.0,
            };
            let with_delay = delay || max_delay.is_some();
            let reader = open_bag(&bag)?;
            let topics = reader.topics()?.into_iter().map(|topic| topic.name);
            let mut report =
                health::check(topics, reader.read_message_infos(with_delay)?, &options);
            if matches!(sort, SortOrder::Size) {
                report.topics.sort_by_key(|topic| Reverse(topic.size));
            }
            print(|out| write_report(out, &report, with_delay))?;
            if report.has_problems() {
                return Ok(ExitCode::FAILURE);
            }
        }
        Command::Tui { bag } => rospeek_tui::run(bag)?,
        #[cfg(feature = "gui")]
        Command::Gui { bag } => rospeek_gui::spawn_app(bag)?,
    }

    Ok(ExitCode::SUCCESS)
}
