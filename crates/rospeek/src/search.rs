use std::{
    fmt::Write as _,
    io::{self, Write},
    ops::ControlFlow,
};

use rospeek_core::{BagReader, RosPeekResult, SearchQuery, SearchText, SkippedTopic, search_text};

/// Number of characters to show before and after the matched part. Values that are not longer than
/// their total are shown as they are.
const CONTEXT_BEFORE: usize = 40;
const CONTEXT_AFTER: usize = 80;

/// Writes a line for each match as soon as it is found.
///
/// # Returns
/// The result of writing, and the one of the search.
pub(crate) fn write_matches(
    out: &mut dyn Write,
    reader: &dyn BagReader,
    query: &SearchQuery,
    limit: Option<usize>,
) -> (io::Result<()>, RosPeekResult<Vec<SkippedTopic>>) {
    if limit == Some(0) {
        return (Ok(()), Ok(Vec::new()));
    }
    let mut written = Ok(());
    let mut count = 0;
    let skipped = search_text(reader, query, &mut |found| {
        let value = excerpt(&found.value, &query.text);
        // the next match can be far away, so do not leave this one in the buffer
        written = writeln!(
            out,
            "{} {} {}: {value}",
            found.timestamp, found.topic, found.field
        )
        .and_then(|()| out.flush());
        count += 1;
        if written.is_err() || limit == Some(count) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    (written, skipped)
}

/// Returns the part of the value around the text in a line, whose control characters are escaped.
fn excerpt(value: &str, text: &SearchText) -> String {
    let start = text.find(value).unwrap_or(0);
    let end = start + text.len();
    let is_long = value.chars().nth(CONTEXT_BEFORE + CONTEXT_AFTER).is_some();
    let (from, to) = if is_long {
        let before = value[..start].char_indices().rev().nth(CONTEXT_BEFORE - 1);
        let after = value[end..].char_indices().nth(CONTEXT_AFTER);
        (
            before.map_or(0, |(index, _)| index),
            after.map_or(value.len(), |(index, _)| end + index),
        )
    } else {
        (0, value.len())
    };

    let mut output = String::new();
    if from > 0 {
        output.push('…');
    }
    for c in value[from..to].chars() {
        if c.is_control() {
            let _ = write!(output, "{}", c.escape_default());
        } else {
            output.push(c);
        }
    }
    if to < value.len() {
        output.push('…');
    }
    output
}

#[cfg(test)]
mod tests {
    use super::excerpt;

    #[test]
    fn test_excerpt() {
        let text = "Motor".parse().unwrap();
        assert_eq!(excerpt("left motor", &text), "left motor");
        // a match is a line, and cannot control the terminal
        assert_eq!(
            excerpt("motor\n\t\x1b[31mé", &text),
            r"motor\n\t\u{1b}[31mé"
        );

        let long = |before, after| format!("{}motor{}", "é".repeat(before), "ü".repeat(after));
        assert_eq!(excerpt(&long(40, 80), &text), long(40, 80));
        assert_eq!(excerpt(&long(115, 0), &text), long(115, 0));
        assert_eq!(excerpt(&long(41, 81), &text), format!("…{}…", long(40, 80)));
    }
}
