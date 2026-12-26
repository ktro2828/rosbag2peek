use crate::format::format_count;

/// Messages of a topic that match a condition, to jump to them.
pub struct Matches {
    /// Text of the condition, which can be invalid.
    pub condition: String,
    /// Timestamps and offsets of messages in the order of them, or `None` while searching.
    pub found: Option<Result<Vec<(u64, usize)>, String>>,
}

impl Matches {
    pub fn new(condition: String) -> Self {
        Self {
            condition,
            found: None,
        }
    }

    /// Returns the match after or before the current message, which is `None` if the cursor is
    /// before the first message.
    pub fn neighbor(&self, current: Option<(u64, usize)>, forward: bool) -> Option<(u64, usize)> {
        let messages = self.messages();
        let index = if forward {
            messages.partition_point(|message| Some(*message) <= current)
        } else {
            messages
                .partition_point(|message| Some(*message) < current)
                .checked_sub(1)?
        };
        messages.get(index).copied()
    }

    /// Returns the match to show first, which is the current message or later if possible.
    pub fn nearest(&self, current: Option<(u64, usize)>) -> Option<(u64, usize)> {
        let messages = self.messages();
        let index = messages.partition_point(|message| Some(*message) < current);
        messages.get(index).or(messages.last()).copied()
    }

    /// Returns the text such as `2 / 5 matches`, which has the position if the current message
    /// matches.
    pub fn summary(&self, current: Option<(u64, usize)>) -> String {
        let messages = match &self.found {
            None => return "searching...".to_string(),
            Some(Err(_)) => return "failed".to_string(),
            Some(Ok(messages)) => messages,
        };
        let total = match messages.len() {
            0 => return "no matches".to_string(),
            1 => "1 match".to_string(),
            count => format!("{} matches", format_count(count as u64)),
        };
        match current.map(|current| messages.binary_search(&current)) {
            Some(Ok(index)) => format!("{} / {total}", format_count(index as u64 + 1)),
            _ => total,
        }
    }

    fn messages(&self) -> &[(u64, usize)] {
        match &self.found {
            Some(Ok(messages)) => messages,
            _ => &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_neighbor() {
        // the second and the third are recorded at the same time
        let mut matches = Matches::new("a == 1".to_string());
        assert_eq!(matches.neighbor(None, true), None);
        assert_eq!(matches.summary(None), "searching...");

        matches.found = Some(Ok(vec![(10, 1), (20, 2), (20, 4)]));
        for (current, next, previous) in [
            (None, Some((10, 1)), None),
            (Some((5, 0)), Some((10, 1)), None),
            (Some((10, 1)), Some((20, 2)), None),
            (Some((20, 2)), Some((20, 4)), Some((10, 1))),
            (Some((20, 3)), Some((20, 4)), Some((20, 2))),
            (Some((20, 4)), None, Some((20, 2))),
            (Some((30, 5)), None, Some((20, 4))),
        ] {
            assert_eq!(matches.neighbor(current, true), next, "{current:?}");
            assert_eq!(matches.neighbor(current, false), previous, "{current:?}");
        }
    }

    #[test]
    fn test_nearest() {
        let mut matches = Matches::new("a == 1".to_string());
        matches.found = Some(Ok(vec![(10, 1), (20, 2)]));
        for (current, expected) in [
            (None, (10, 1)),
            (Some((10, 1)), (10, 1)),
            (Some((15, 5)), (20, 2)),
            (Some((30, 6)), (20, 2)),
        ] {
            assert_eq!(matches.nearest(current), Some(expected));
        }
        matches.found = Some(Ok(Vec::new()));
        assert_eq!(matches.nearest(None), None);
    }

    #[test]
    fn test_summary() {
        let mut matches = Matches::new("a == 1".to_string());
        matches.found = Some(Ok(vec![(10, 1), (20, 2)]));
        assert_eq!(matches.summary(Some((20, 2))), "2 / 2 matches");
        assert_eq!(matches.summary(Some((20, 3))), "2 matches");
        assert_eq!(matches.summary(None), "2 matches");
        matches.found = Some(Ok(Vec::new()));
        assert_eq!(matches.summary(None), "no matches");
    }
}
