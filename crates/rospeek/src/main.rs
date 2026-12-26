mod check;
mod command;
mod dump;
mod info;
mod search;
mod show;
mod topic;

use anstream::AutoStream;
use anyhow::{Context, ensure};
use clap::Parser;
use rospeek_app::{
    backend::create_reader,
    format::format_time,
    health::{self, CheckOptions},
};
use rospeek_core::{BagReader, BagTime, Query, RosPeekResult, SearchQuery};
use std::{
    cmp::Reverse,
    fmt::Display,
    io::{self, BufWriter, ErrorKind, Write},
    path::Path,
    process::ExitCode,
};

use crate::{
    check::write_report,
    command::{Command, DumpFormat, SortOrder},
    dump::dump,
    info::Info,
    search::write_matches,
    show::write_messages,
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
    print_into(io::stdout().lock(), write)
}

/// Same as [`print`], but remove colors unless stdout is a terminal that supports them.
fn print_colored(write: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    print_into(AutoStream::auto(io::stdout().lock()), write)
}

fn print_into(
    out: impl Write,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    let mut out = BufWriter::new(out);
    match write(&mut out).and_then(|()| out.flush()) {
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

/// Write a line into stderr, and do not panic even if it is closed.
fn report(message: impl Display) {
    let _ = writeln!(io::stderr(), "{message}");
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
            report(format_args!("error: {e:#}"));
            failure
        }
    }
}

fn run(command: Command) -> RosPeekResult<ExitCode> {
    match command {
        Command::Info {
            bag,
            filter,
            sort,
            json,
        } => {
            let info = Info::new(open_bag(&bag)?.as_ref(), filter.as_deref(), sort)?;
            print(|out| match json {
                true => info.write_json(out),
                false => info.write_text(out),
            })?;
        }
        Command::Show {
            bag,
            topic,
            fields,
            filters,
            since,
            until,
            count,
            offset,
            brief,
        } => {
            let reader = open_bag(&bag)?;
            ensure_topic(reader.as_ref(), &bag, &topic)?;
            let (since, until) = resolve_range(reader.as_ref(), since, until)?;
            let query = Query {
                fields,
                log_time: false,
                filters,
                since,
                until,
                limit: count,
                offset,
            };
            let mut result = Ok(());
            print(|out| {
                let (written, read) = write_messages(out, reader.as_ref(), &topic, &query, brief);
                result = read;
                written
            })?;
            result?;
        }
        Command::Dump {
            bag,
            topic,
            format,
            output,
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

            let query = Query {
                fields,
                log_time,
                filters,
                since,
                until,
                limit,
                offset,
            };
            dump(
                reader.as_ref(),
                &topic,
                format.map(DumpFormat::into),
                output,
                &query,
            )?;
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
                report(format_args!(
                    "warning: {} was not fully searched: {}",
                    topic.topic, topic.reason
                ));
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
            print_colored(|out| write_report(out, &report, with_delay))?;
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
