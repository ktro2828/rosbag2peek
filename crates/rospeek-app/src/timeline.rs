use std::collections::HashMap;

/// Number of divisions of the time axis to count messages.
pub const BINS: usize = 400;
pub const SPEEDS: [f64; 6] = [0.1, 0.5, 1.0, 2.0, 5.0, 10.0];

/// Number of messages in each division of the time axis.
pub struct Histogram {
    pub bins: Vec<u32>,
    pub max: u32,
}

impl Histogram {
    pub fn new(bins: Vec<u32>) -> Self {
        let max = bins.iter().copied().max().unwrap_or_default();
        Self { bins, max }
    }
}

pub struct Lane {
    /// Timestamps and offsets of messages, sorted by the timestamp.
    messages: Vec<(u64, usize)>,
    pub histogram: Histogram,
}

/// Time of all messages in the bag.
pub struct Timeline {
    pub start_ns: u64,
    pub end_ns: u64,
    pub lanes: HashMap<String, Lane>,
    /// Messages of all topics.
    pub total: Histogram,
}

impl Timeline {
    /// # Arguments
    /// * `timestamps` - Timestamps by the topic name, in the order of the offset.
    /// * `start_ns` - Start of the bag.
    /// * `end_ns` - End of the bag.
    pub fn new(timestamps: HashMap<String, Vec<u64>>, start_ns: u64, end_ns: u64) -> Self {
        let mut total = vec![0; BINS];
        let lanes = timestamps
            .into_iter()
            .map(|(topic, timestamps)| {
                let mut bins = vec![0; BINS];
                for time in &timestamps {
                    let bin = to_bin(*time, start_ns, end_ns);
                    bins[bin] += 1;
                    total[bin] += 1;
                }
                let mut messages: Vec<_> = timestamps.into_iter().zip(0..).collect();
                messages.sort_unstable();
                let lane = Lane {
                    messages,
                    histogram: Histogram::new(bins),
                };
                (topic, lane)
            })
            .collect();

        Self {
            start_ns,
            end_ns,
            lanes,
            total: Histogram::new(total),
        }
    }

    /// Returns the offset of the latest message of the topic at the time.
    fn offset_at(&self, topic: &str, time_ns: u64) -> Option<usize> {
        let messages = &self.lanes.get(topic)?.messages;
        let count = messages.partition_point(|(time, _)| *time <= time_ns);
        Some(messages[count.checked_sub(1)?].1)
    }

    /// Returns the time of the message next to the one at the time, or of the previous one.
    fn neighbor_time(&self, topic: &str, time_ns: u64, forward: bool) -> Option<u64> {
        let messages = &self.lanes.get(topic)?.messages;
        let next = messages.partition_point(|(time, _)| *time <= time_ns);
        if forward {
            return Some(messages.get(next)?.0);
        }
        let current = messages[next.checked_sub(1)?].0;
        let first = messages.partition_point(|(time, _)| *time < current);
        Some(messages[first.checked_sub(1)?].0)
    }
}

/// Returns the division including the time. Messages can be published before the start of the
/// recording, such as latched ones, so that the time out of the range is put in the edge.
fn to_bin(time_ns: u64, start_ns: u64, end_ns: u64) -> usize {
    let duration = end_ns.saturating_sub(start_ns).max(1);
    let elapsed = time_ns.saturating_sub(start_ns).min(duration);
    ((elapsed as f64 / duration as f64 * BINS as f64) as usize).min(BINS - 1)
}

/// Cursor on the time axis of the bag.
pub struct Playback {
    /// `None` while loading.
    pub timeline: Option<Result<Timeline, String>>,
    cursor_ns: u64,
    pub playing: bool,
    /// Ratio to the real time, such as one of [`SPEEDS`].
    pub speed: f64,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            timeline: None,
            cursor_ns: 0,
            playing: false,
            speed: 1.0,
        }
    }
}

impl Playback {
    pub fn set_timeline(&mut self, timeline: Result<Timeline, String>) {
        if let Ok(timeline) = &timeline {
            self.cursor_ns = timeline.start_ns;
        }
        self.timeline = Some(timeline);
    }

    /// Returns the time of the cursor, or `None` while loading.
    pub fn cursor_ns(&self) -> Option<u64> {
        self.loaded().map(|_| self.cursor_ns)
    }

    /// Returns the offset of the message at the cursor.
    pub fn current_offset(&self, topic: &str) -> Option<usize> {
        self.loaded()?.offset_at(topic, self.cursor_ns)
    }

    /// Moves the cursor, which is limited to the range of the bag.
    pub fn seek(&mut self, time_ns: u64) {
        if let Some(Ok(timeline)) = &self.timeline {
            self.cursor_ns = time_ns.clamp(timeline.start_ns, timeline.end_ns);
        }
    }

    /// Moves the cursor by the seconds, which are negative to go back.
    pub fn seek_by(&mut self, sec: f64) {
        let amount = (sec.abs() * 1e9) as u64;
        self.seek(if sec < 0.0 {
            self.cursor_ns.saturating_sub(amount)
        } else {
            self.cursor_ns.saturating_add(amount)
        });
    }

    /// Moves the cursor to the next or the previous message of the topic if it exists.
    pub fn step(&mut self, topic: &str, forward: bool) {
        let time = self
            .loaded()
            .and_then(|timeline| timeline.neighbor_time(topic, self.cursor_ns, forward));
        if let Some(time) = time {
            self.seek(time);
        }
    }

    /// Returns the timeline if it is available.
    pub fn loaded(&self) -> Option<&Timeline> {
        self.timeline.as_ref()?.as_ref().ok()
    }

    /// Starts or stops the playback, and returns whether it is started.
    pub fn toggle(&mut self) -> bool {
        let Some(Ok(timeline)) = &self.timeline else {
            return false;
        };
        self.playing = !self.playing;
        if self.playing && self.cursor_ns >= timeline.end_ns {
            self.cursor_ns = timeline.start_ns;
        }
        self.playing
    }

    /// Advances the cursor by the elapsed seconds, and stops at the end.
    pub fn advance(&mut self, elapsed_sec: f64) {
        if let Some(Ok(timeline)) = &self.timeline {
            let elapsed_ns = (elapsed_sec * self.speed * 1e9) as u64;
            self.cursor_ns = self
                .cursor_ns
                .saturating_add(elapsed_ns)
                .min(timeline.end_ns);
            self.playing = self.cursor_ns < timeline.end_ns;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playback() -> Playback {
        let timestamps = HashMap::from([("/foo".to_string(), vec![100, 300, 200])]);
        let mut playback = Playback::default();
        playback.set_timeline(Ok(Timeline::new(timestamps, 100, 1_000_000_100)));
        playback
    }

    #[test]
    fn test_current_offset() {
        let mut playback = playback();
        assert_eq!(playback.current_offset("/foo"), Some(0));
        assert_eq!(playback.current_offset("/bar"), None);

        // messages are not stored in the order of time
        playback.seek(250);
        assert_eq!(playback.current_offset("/foo"), Some(2));
        playback.seek(u64::MAX);
        assert_eq!(playback.current_offset("/foo"), Some(1));
        assert_eq!(playback.cursor_ns(), Some(1_000_000_100));
    }

    #[test]
    fn test_step() {
        let mut playback = playback();
        playback.step("/foo", false);
        assert_eq!(playback.cursor_ns(), Some(100));
        for time in [200, 300, 300] {
            playback.step("/foo", true);
            assert_eq!(playback.cursor_ns(), Some(time));
        }
        // go back from the message at the cursor
        playback.seek_by(1e-6);
        playback.step("/foo", false);
        assert_eq!(playback.cursor_ns(), Some(200));
        playback.seek_by(-1.0);
        assert_eq!(playback.cursor_ns(), Some(100));
    }

    #[test]
    fn test_playback() {
        let mut playback = playback();
        playback.speed = 2.0;
        assert!(playback.toggle());
        playback.advance(0.25);
        assert_eq!(playback.cursor_ns(), Some(500_000_100));
        assert!(playback.playing);

        // stops at the end, and restarts from the beginning
        playback.advance(1.0);
        assert!(!playback.playing);
        assert!(playback.toggle());
        assert_eq!(playback.cursor_ns(), Some(100));
    }

    #[test]
    fn test_to_bin() {
        assert_eq!(to_bin(0, 100, 200), 0);
        assert_eq!(to_bin(150, 100, 200), BINS / 2);
        assert_eq!(to_bin(200, 100, 200), BINS - 1);
        assert_eq!(to_bin(300, 100, 200), BINS - 1);
        assert_eq!(to_bin(100, 100, 100), 0);
    }
}
