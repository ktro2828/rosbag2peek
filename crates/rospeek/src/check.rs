use std::io::{self, Write};

use rospeek_app::{
    format::{format_bytes, format_count},
    health::{ExpectedRate, Report, TopicHealth},
};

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

/// Writes a table of topics, and problems found in them.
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
        "{:width$}  {:>9}  {:>9}  {:>11}  {:>11}  {:>10}  {:>6}  {:>12}  Status",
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
        let status = if !topic.problems.is_empty() {
            "PROBLEM"
        } else if topic.count == 0 {
            "empty"
        } else if topic.max_gap_sec.is_none() {
            // gaps are not checked
            "not periodic"
        } else {
            "ok"
        };
        writeln!(
            out,
            "{:width$}  {:>9}  {rate:>9}  {jitter:>11}  {max_gap:>11}  {:>10}  {share:>6}  {bandwidth:>12}  {status}",
            topic.name,
            format_count(topic.count as u64),
            format_bytes(topic.size),
        )?;
    }

    writeln!(out)?;
    if with_delay {
        write_delays(out, topics, width)?;
        writeln!(out)?;
    }
    let mut count = 0;
    if report.is_empty {
        writeln!(out, "The bag has no messages")?;
        count += 1;
    }
    for topic in topics {
        for problem in &topic.problems {
            writeln!(out, "{}: {problem}", topic.name)?;
            count += 1;
        }
    }
    match count {
        0 => writeln!(out, "No problems found"),
        1 => writeln!(out, "1 problem found"),
        count => writeln!(out, "{count} problems found"),
    }
}

fn write_delays(out: &mut dyn Write, topics: &[TopicHealth], width: usize) -> io::Result<()> {
    writeln!(
        out,
        "{:width$}  {:>14}  {:>14}  {:>14}  {:>8}  {:>9}  {:>10}",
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
            "{:width$}  {min:>14}  {median:>14}  {max:>14}  {:>8}  {:>9}  {:>10}",
            topic.name,
            format_count(delay.backward_count as u64),
            format_count(delay.unset_count as u64),
            format_count(delay.unreadable_count as u64),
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
