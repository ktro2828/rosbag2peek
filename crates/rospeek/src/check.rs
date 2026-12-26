use std::io::{self, Write};

use anstyle::{AnsiColor, Style};
use rospeek_app::{
    format::{format_bytes, format_count},
    health::{ExpectedRate, Problem, Report, TopicHealth},
};

const HEADER: Style = Style::new().bold();
/// For the list of problems, where red for all of them would be too much.
const TOPIC: Style = Style::new().bold();
const OK: Style = AnsiColor::Green.on_default();
const NO_PROBLEMS: Style = OK.bold();
const PROBLEM: Style = AnsiColor::Red.on_default().bold();
/// For topics that are not checked, and their values.
const UNCHECKED: Style = Style::new().dimmed();

/// Parses `<TOPIC>=<HZ>`.
pub(crate) fn parse_expected_rate(text: &str) -> Result<ExpectedRate, String> {
    let (topic, hz) = text.split_once('=').ok_or("expected `<TOPIC>=<HZ>`")?;
    Ok(ExpectedRate {
        topic: topic.to_string(),
        hz: parse_positive(hz)?,
    })
}

pub(crate) fn parse_positive(text: &str) -> Result<f64, String> {
    text.parse()
        .ok()
        .filter(|value: &f64| value.is_finite() && *value > 0.0)
        .ok_or_else(|| format!("`{text}` is not a positive number"))
}

/// Writes a table of topics, and problems found in them, with colors.
pub(crate) fn write_report(
    out: &mut dyn Write,
    report: &Report,
    with_delay: bool,
) -> io::Result<()> {
    let topics = &report.topics;
    let width = topics
        .iter()
        .map(|t| t.name.len())
        .max()
        .unwrap_or(0)
        .max(5);
    writeln!(
        out,
        "{HEADER}{:width$}  {:>9}  {:>9}  {:>11}  {:>11}  {:>10}  {:>6}  {:>12}  Status{HEADER:#}",
        "Topic", "Count", "Rate [Hz]", "Jitter [ms]", "Max gap [s]", "Size", "Share", "Bandwidth"
    )?;
    for topic in topics {
        let [rate, jitter, max_gap] = match &topic.rate {
            Some(rate) => [
                format!("{:.2}", rate.mean_hz),
                format!("{:.2}", rate.jitter_sec * 1e3),
                format!("{:.3}", rate.max_interval_sec),
            ],
            None => ["-"; 3].map(String::from),
        };
        let share = match report.total_size {
            0 => "-".to_string(),
            total => format!("{:.1}%", topic.size as f64 / total as f64 * 100.0),
        };
        let bandwidth = if report.duration_sec > 0.0 {
            let bytes = (topic.size as f64 / report.duration_sec).round() as u64;
            format!("{}/s", format_bytes(bytes))
        } else {
            "-".to_string()
        };
        // gaps are not checked, so that large values do not mean anything
        let base = match topic.max_gap_sec {
            Some(_) => Style::new(),
            None => UNCHECKED,
        };
        let (status, style) = if !topic.problems.is_empty() {
            ("PROBLEM", PROBLEM)
        } else if topic.count == 0 {
            ("empty", UNCHECKED)
        } else if topic.max_gap_sec.is_none() {
            ("not periodic", UNCHECKED)
        } else {
            ("ok", OK)
        };
        writeln!(
            out,
            "{name}{:width$}{name:#}  {count}{:>9}{count:#}  {hz}{rate:>9}{hz:#}  {base}{jitter:>11}{base:#}  {gap}{max_gap:>11}{gap:#}  {:>10}  {share:>6}  {bandwidth:>12}  {style}{status}{style:#}",
            topic.name,
            format_count(topic.count as u64),
            format_bytes(topic.size),
            name = style_of(topic, |_| true, Style::new()),
            count = style_of(
                topic,
                |it| matches!(it, Problem::Empty | Problem::Missing),
                Style::new()
            ),
            hz = style_of(
                topic,
                |it| matches!(it, Problem::UnexpectedRate { .. }),
                base
            ),
            gap = style_of(topic, |it| matches!(it, Problem::Gap { .. }), base),
        )?;
    }

    writeln!(out)?;
    if with_delay {
        write_delays(out, topics, width)?;
        writeln!(out)?;
    }
    let mut count = 0;
    if report.is_empty {
        writeln!(out, "{PROBLEM}The bag has no messages{PROBLEM:#}")?;
        count += 1;
    }
    for topic in topics {
        for problem in &topic.problems {
            writeln!(out, "{TOPIC}{}{TOPIC:#}: {problem}", topic.name)?;
            count += 1;
        }
    }
    match count {
        0 => writeln!(out, "{NO_PROBLEMS}No problems found{NO_PROBLEMS:#}"),
        1 => writeln!(out, "{PROBLEM}1 problem found{PROBLEM:#}"),
        count => writeln!(out, "{PROBLEM}{count} problems found{PROBLEM:#}"),
    }
}

/// Returns [`PROBLEM`] if the topic has any of the problems, or the other style.
fn style_of(topic: &TopicHealth, is_cause: fn(&Problem) -> bool, other: Style) -> Style {
    match topic.problems.iter().any(is_cause) {
        true => PROBLEM,
        false => other,
    }
}

fn is_about_stamps(problem: &Problem) -> bool {
    matches!(
        problem,
        Problem::Delay { .. } | Problem::UnsetStamp { .. } | Problem::UnreadableStamp { .. }
    )
}

fn write_delays(out: &mut dyn Write, topics: &[TopicHealth], width: usize) -> io::Result<()> {
    writeln!(
        out,
        "{HEADER}{:width$}  {:>14}  {:>14}  {:>14}  {:>8}  {:>9}  {:>10}{HEADER:#}",
        "Topic", "Min delay [ms]", "Median [ms]", "Max [ms]", "Backward", "Not set", "Unreadable"
    )?;
    for topic in topics {
        let Some(delay) = &topic.delay else {
            continue;
        };
        let [min, median, max] = match &delay.range {
            Some(range) => [range.min_sec, range.median_sec, range.max_sec]
                .map(|sec| format!("{:.2}", sec * 1e3)),
            None => ["-"; 3].map(String::from),
        };
        writeln!(
            out,
            "{name}{:width$}{name:#}  {early}{min:>14}{early:#}  {median:>14}  {late}{max:>14}{late:#}  {:>8}  {unset}{:>9}{unset:#}  {unknown}{:>10}{unknown:#}",
            topic.name,
            format_count(delay.backward_count as u64),
            format_count(delay.unset_count as u64),
            format_count(delay.unreadable_count as u64),
            name = style_of(topic, is_about_stamps, Style::new()),
            early = style_of(
                topic,
                |it| matches!(it, Problem::Delay { worst_sec, .. } if *worst_sec < 0.0),
                Style::new()
            ),
            late = style_of(
                topic,
                |it| matches!(it, Problem::Delay { worst_sec, .. } if *worst_sec >= 0.0),
                Style::new()
            ),
            unset = style_of(
                topic,
                |it| matches!(it, Problem::UnsetStamp { .. }),
                Style::new()
            ),
            unknown = style_of(
                topic,
                |it| matches!(it, Problem::UnreadableStamp { .. }),
                Style::new()
            ),
        )?;
    }
    // empty topics are already shown in the other table
    let unchecked: Vec<_> = topics
        .iter()
        .filter(|topic| topic.delay.is_none() && topic.count > 0)
        .map(|topic| topic.name.as_str())
        .collect();
    match unchecked.len() {
        0 => Ok(()),
        1..=5 => writeln!(out, "Not checked, no stamps: {}", unchecked.join(", ")),
        count => writeln!(out, "Not checked, no stamps: {count} topics"),
    }
}
