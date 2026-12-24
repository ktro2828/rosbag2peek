use std::{fmt::Write, path::Path};

use anyhow::bail;
use rospeek_core::{BagReader, RosPeekResult};
use strsim::normalized_damerau_levenshtein;

/// Minimum similarity of names to suggest, from 0.0 to 1.0.
const MIN_SIMILARITY: f64 = 0.7;
const MAX_SUGGESTIONS: usize = 3;

/// Returns an error with similar names if the bag does not have the topic.
pub(crate) fn ensure_topic(reader: &dyn BagReader, bag: &Path, topic: &str) -> RosPeekResult<()> {
    let topics = reader.topics()?;
    if topics.iter().any(|t| t.name == topic) {
        return Ok(());
    }

    let mut message = format!("topic not found: {topic}\n\n");
    let suggestions = suggest(topic, topics.iter().map(|t| t.name.as_str()));
    if !suggestions.is_empty() {
        let names: Vec<_> = suggestions.iter().map(|name| format!("`{name}`")).collect();
        writeln!(message, "  Did you mean {}?", names.join(" or "))?;
    }
    write!(
        message,
        "  Run `rospeek info {}` to list all topics.",
        bag.display()
    )?;
    bail!(message)
}

/// Returns names similar to the topic, the most similar one first.
fn suggest<'a>(topic: &str, names: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let topic = topic.trim_matches('/').to_lowercase();
    if topic.is_empty() {
        return Vec::new();
    }
    let suffix = format!("/{topic}");

    let mut scored: Vec<_> = names
        .filter_map(|name| {
            let lower = name.to_lowercase();
            // the namespace may be omitted, such as `odom` for `/localization/odom`
            let score = if lower.ends_with(&suffix) {
                1.0
            } else {
                normalized_damerau_levenshtein(&topic, lower.trim_matches('/'))
            };
            (score >= MIN_SIMILARITY).then_some((score, name))
        })
        .collect();
    // prefer the shorter namespace among the same scores
    scored.sort_by(|(a, x), (b, y)| {
        b.total_cmp(a)
            .then_with(|| x.len().cmp(&y.len()))
            .then_with(|| x.cmp(y))
    });
    scored
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(_, name)| name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::suggest;

    const NAMES: [&str; 5] = ["/odom", "/tf", "/tf_static", "/lidar/points", "/imu/data"];

    #[test]
    fn test_suggest_typo() {
        assert_eq!(suggest("/odm", NAMES.into_iter()), ["/odom"]);
        assert_eq!(
            suggest("/lidar/pionts", NAMES.into_iter()),
            ["/lidar/points"]
        );
    }

    #[test]
    fn test_suggest_without_namespace() {
        assert_eq!(suggest("odom", NAMES.into_iter()), ["/odom"]);
        assert_eq!(suggest("/Points", NAMES.into_iter()), ["/lidar/points"]);
    }

    #[test]
    fn test_suggest_nothing() {
        assert!(suggest("/camera/image", NAMES.into_iter()).is_empty());
        assert!(suggest("/", NAMES.into_iter()).is_empty());
    }

    #[test]
    fn test_suggest_most_similar_first() {
        let names = ["/b/points", "/a/points", "/c/points", "/points", "/point"];
        assert_eq!(
            suggest("points", names.into_iter()),
            ["/points", "/a/points", "/b/points"]
        );
    }
}
