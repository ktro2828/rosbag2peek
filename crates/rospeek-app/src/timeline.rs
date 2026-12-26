use std::collections::HashMap;

use crate::health::{Problem, find_periodic_gaps};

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
    /// Gaps and the early stop in the order of time, which are the same as the ones in
    /// [`crate::health::check`]. They have [`Problem::silent_range`].
    pub gaps: Vec<Problem>,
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
        // the end stored in the bag can be wrong
        let last_ns = timestamps.values().flatten().max().copied();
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
                let times: Vec<_> = messages.iter().map(|(time, _)| *time).collect();
                let lane = Lane {
                    gaps: find_periodic_gaps(&times, last_ns.unwrap_or(end_ns)),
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

    /// Returns the position of the time from 0 at the start to 1 at the end of the bag. The time out
    /// of the range is put in the edge.
    pub fn position(&self, time_ns: u64) -> f64 {
        to_position(time_ns, self.start_ns, self.end_ns)
    }

    /// Returns the number of topics with gaps.
    pub fn gap_topic_count(&self) -> usize {
        self.lanes.values().filter(|it| !it.gaps.is_empty()).count()
    }

    /// Returns the timestamp and the offset of the latest message of the topic at the time.
    fn message_at(&self, topic: &str, time_ns: u64) -> Option<(u64, usize)> {
        let messages = &self.lanes.get(topic)?.messages;
        let count = messages.partition_point(|(time, _)| *time <= time_ns);
        Some(messages[count.checked_sub(1)?])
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

/// Returns the division including the time.
fn to_bin(time_ns: u64, start_ns: u64, end_ns: u64) -> usize {
    ((to_position(time_ns, start_ns, end_ns) * BINS as f64) as usize).min(BINS - 1)
}

/// Returns the position from 0 to 1. The time out of the range is put in the edge, in case the start
/// and end stored in the bag are wrong.
fn to_position(time_ns: u64, start_ns: u64, end_ns: u64) -> f64 {
    let duration = end_ns.saturating_sub(start_ns).max(1);
    let elapsed = time_ns.saturating_sub(start_ns).min(duration);
    elapsed as f64 / duration as f64
}

/// Cursor on the time axis of the bag.
pub struct Playback {
    /// `None` while loading.
    pub timeline: Option<Result<Timeline, String>>,
    cursor_ns: u64,
    /// Topic, timestamp and offset of the message that the cursor has jumped to, because others can
    /// have the same timestamp. It is `None` once the cursor is moved.
    target: Option<(String, (u64, usize))>,
    pub playing: bool,
    /// Ratio to the real time, such as one of [`SPEEDS`].
    pub speed: f64,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            timeline: None,
            cursor_ns: 0,
            target: None,
            playing: false,
            speed: 1.0,
        }
    }
}

impl Playback {
    pub fn set_timeline(&mut self, timeline: Result<Timeline, String>) {
        if let Ok(timeline) = &timeline {
            self.cursor_ns = timeline.start_ns;
            self.target = None;
        }
        self.timeline = Some(timeline);
    }

    /// Returns the time of the cursor, or `None` while loading.
    pub fn cursor_ns(&self) -> Option<u64> {
        self.loaded().map(|_| self.cursor_ns)
    }

    /// Returns the offset of the message at the cursor.
    pub fn current_offset(&self, topic: &str) -> Option<usize> {
        self.current_message(topic).map(|(_, offset)| offset)
    }

    /// Returns the timestamp and the offset of the message at the cursor.
    pub fn current_message(&self, topic: &str) -> Option<(u64, usize)> {
        let timeline = self.loaded()?;
        match &self.target {
            Some((target, message)) if target == topic => Some(*message),
            _ => timeline.message_at(topic, self.cursor_ns),
        }
    }

    /// Returns whether the cursor has jumped to a message of the topic, and is not moved since then.
    pub fn is_jumped(&self, topic: &str) -> bool {
        matches!(&self.target, Some((target, _)) if target == topic)
    }

    /// Moves the cursor to the message with the timestamp and the offset, and stops the playback so
    /// that it can be read. Returns whether the timeline is available.
    pub fn jump(&mut self, topic: &str, message: (u64, usize)) -> bool {
        if self.loaded().is_none() {
            return false;
        }
        self.seek(message.0);
        self.target = Some((topic.to_string(), message));
        self.playing = false;
        true
    }

    /// Moves the cursor, which is limited to the range of the bag.
    pub fn seek(&mut self, time_ns: u64) {
        if let Some(Ok(timeline)) = &self.timeline {
            self.cursor_ns = time_ns.clamp(timeline.start_ns, timeline.end_ns);
            self.target = None;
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
            self.target = None;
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
            self.target = None;
            self.playing = self.cursor_ns < timeline.end_ns;
        }
    }
}

#[cfg(test)]
mod tests {
    use rospeek_core::{MessageInfo, Stamp};

    use super::*;
    use crate::health::check;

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
    fn test_jump() {
        // messages have the same timestamp, and the last one is out of the range of the bag
        let timestamps = HashMap::from([
            ("/foo".to_string(), vec![100, 200, 200, 200, 900]),
            ("/bar".to_string(), vec![200]),
        ]);
        let mut playback = Playback::default();
        assert!(!playback.jump("/foo", (200, 2)));
        playback.set_timeline(Ok(Timeline::new(timestamps, 100, 500)));

        playback.playing = true;
        assert!(playback.jump("/foo", (200, 2)));
        assert!(!playback.playing);
        assert_eq!(playback.cursor_ns(), Some(200));
        assert_eq!(playback.current_offset("/foo"), Some(2));
        assert_eq!(playback.current_offset("/bar"), Some(0));

        playback.jump("/foo", (900, 4));
        assert_eq!(playback.cursor_ns(), Some(500));
        assert_eq!(playback.current_offset("/foo"), Some(4));

        // the cursor decides the message again once it is moved
        playback.seek(200);
        assert_eq!(playback.current_offset("/foo"), Some(3));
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
    fn test_gaps() {
        const MS: u64 = 1_000_000;
        let every_100ms = |start: u64, end: u64| (start..end).step_by(100).map(|ms| ms * MS);
        // the order of messages does not matter
        let mut gap: Vec<_> = every_100ms(0, 4_000)
            .chain(every_100ms(6_000, 10_000))
            .collect();
        gap.reverse();
        let timestamps = HashMap::from([
            ("/gap".to_string(), gap),
            ("/stopped".to_string(), every_100ms(0, 5_000).collect()),
            ("/late".to_string(), every_100ms(5_000, 10_000).collect()),
            ("/irregular".to_string(), vec![0, 100 * MS, 5_000 * MS]),
            ("/empty".to_string(), Vec::new()),
        ]);
        // the end stored in the bag is wrong
        let timeline = Timeline::new(timestamps.clone(), 0, 20_000 * MS);
        let gap = Problem::Gap {
            start_ns: 3_900 * MS,
            end_ns: 6_000 * MS,
        };
        let stopped = Problem::Stopped {
            last_ns: 4_900 * MS,
            end_ns: 9_900 * MS,
        };
        assert_eq!(timeline.lanes["/gap"].gaps, [gap]);
        assert_eq!(timeline.lanes["/stopped"].gaps, [stopped]);
        assert_eq!(timeline.gap_topic_count(), 2);

        // the command and the timeline agree with each other
        let to_message = |log_time| MessageInfo {
            log_time,
            size: 0,
            stamp: Stamp::None,
        };
        let messages = timestamps
            .into_iter()
            .map(|(topic, times)| (topic, times.into_iter().map(to_message).collect()));
        for topic in check(Vec::new(), messages.collect(), &Default::default()).topics {
            assert_eq!(topic.problems, timeline.lanes[&topic.name].gaps);
        }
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
