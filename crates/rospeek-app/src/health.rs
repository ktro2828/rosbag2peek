//! Checks whether topics are recorded as expected, from the time and size of messages.

use std::{
    collections::{BTreeSet, HashMap},
    fmt,
};

use rospeek_core::{MessageInfo, Stamp};

use crate::format::{format_count, format_time};

/// Minimum number of messages to know the period of a topic.
const MIN_PERIODIC_COUNT: usize = 10;
/// Minimum ratio of intervals close to the median in a periodic topic.
const MIN_PERIODIC_RATIO: f64 = 0.8;
/// An interval is a gap if it is longer than the period multiplied by this,
const GAP_RATIO: f64 = 5.0;
/// and also than this in seconds, because short delays are common in topics of high rates.
const MIN_GAP_SEC: f64 = 0.5;

/// Expected rate of a topic.
#[derive(Debug, Clone, PartialEq)]
pub struct ExpectedRate {
    pub topic: String,
    pub hz: f64,
}

#[derive(Debug, Clone, Default)]
pub struct CheckOptions {
    /// Topics to check in addition to the ones of `expected_rates`, or empty to check all topics.
    pub topics: Vec<String>,
    /// Maximum interval of messages in seconds, or `None` to decide it from the period of a topic.
    /// It is applied to specified topics even if they are not periodic.
    pub max_gap_sec: Option<f64>,
    pub expected_rates: Vec<ExpectedRate>,
    /// Allowed difference from the expected rate, such as 0.1 for 10%.
    pub rate_tolerance: f64,
    /// Maximum delay in seconds in both directions, or `None` not to check it.
    pub max_delay_sec: Option<f64>,
}

/// Statistics of the intervals between messages.
#[derive(Debug, Clone, PartialEq)]
pub struct RateStats {
    pub mean_hz: f64,
    /// Standard deviation of the intervals in seconds.
    pub jitter_sec: f64,
    pub max_interval_sec: f64,
    /// Median of the intervals in seconds if the topic is periodic.
    pub period_sec: Option<f64>,
}

/// Statistics of the delay, which is from the stamp of a message to the time it was recorded.
///
/// Messages whose stamps are not set or unreadable are only counted, and ignored in the others.
#[derive(Debug, Clone, PartialEq)]
pub struct DelayStats {
    /// Number of messages whose stamps are not set.
    pub unset_count: usize,
    /// Number of messages whose stamps cannot be read. See [`Stamp::Unreadable`].
    pub unreadable_count: usize,
    /// Number of messages whose stamps are earlier than the one of the previous message.
    pub backward_count: usize,
    /// `None` if there are no stamps.
    pub range: Option<DelayRange>,
}

/// Range of the delay in seconds, which is negative if the stamp is later than the recorded time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DelayRange {
    pub min_sec: f64,
    pub median_sec: f64,
    pub max_sec: f64,
}

#[derive(Debug, Clone)]
pub struct TopicHealth {
    pub name: String,
    pub count: usize,
    /// Total size of messages in bytes.
    pub size: u64,
    /// `None` if messages are too few or have the same time.
    pub rate: Option<RateStats>,
    /// `None` if messages do not have stamps, or stamps were not read from the bag.
    pub delay: Option<DelayStats>,
    /// Maximum interval allowed in seconds, or `None` if gaps are not checked.
    pub max_gap_sec: Option<f64>,
    pub problems: Vec<Problem>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// No messages were recorded for a while.
    Gap { start_ns: u64, end_ns: u64 },
    /// No messages were recorded until the end of the bag.
    Stopped { last_ns: u64, end_ns: u64 },
    /// The rate is `None` if it is unknown.
    UnexpectedRate { hz: Option<f64>, expected_hz: f64 },
    /// Delays of some messages are too long, where `worst_sec` is the one farthest from 0.
    Delay { count: usize, worst_sec: f64 },
    /// The topic is specified in the options, but the delay of some messages is unknown.
    UnsetStamp { count: usize },
    /// The delay of some messages cannot be checked.
    UnreadableStamp { count: usize },
    /// The topic is specified in the options, but has no messages.
    Empty,
    /// The topic is specified in the options, but is not in the bag. Readers do not always know
    /// topics without messages, so that it can also be such a topic.
    Missing,
}

impl Problem {
    /// Returns the time when messages were not recorded, or `None` for other problems.
    pub fn silent_range(&self) -> Option<(u64, u64)> {
        match *self {
            Self::Gap { start_ns, end_ns } => Some((start_ns, end_ns)),
            Self::Stopped { last_ns, end_ns } => Some((last_ns, end_ns)),
            _ => None,
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Gap { start_ns, end_ns } => write!(
                f,
                "no messages for {:.3} s from {}",
                to_sec(*start_ns, *end_ns),
                format_time(*start_ns)
            ),
            Self::Stopped { last_ns, end_ns } => write!(
                f,
                "stopped {:.3} s before the end, at {}",
                to_sec(*last_ns, *end_ns),
                format_time(*last_ns)
            ),
            Self::UnexpectedRate {
                hz: Some(hz),
                expected_hz,
            } => write!(f, "{hz:.2} Hz, expected {expected_hz} Hz"),
            Self::UnexpectedRate {
                hz: None,
                expected_hz,
            } => write!(f, "too few messages, expected {expected_hz} Hz"),
            Self::Delay { count, worst_sec } => write!(
                f,
                "too long delay in {}, up to {worst_sec:.3} s",
                format_messages(*count)
            ),
            Self::UnsetStamp { count } => {
                write!(f, "stamp is not set in {}", format_messages(*count))
            }
            Self::UnreadableStamp { count } => write!(
                f,
                "delay of {} is unknown, because they are compressed or broken, or their \
                 definition is not in the bag",
                format_messages(*count)
            ),
            Self::Empty => write!(f, "no messages"),
            Self::Missing => write!(f, "not in the bag, or no messages"),
        }
    }
}

/// Results of the check.
#[derive(Debug, Clone)]
pub struct Report {
    /// Results of topics, sorted by the name.
    pub topics: Vec<TopicHealth>,
    /// Total size of messages in bytes, including topics that are not checked.
    pub total_size: u64,
    /// Time from the first message to the last one in the bag.
    pub duration_sec: f64,
    /// Whether the bag has no messages at all, which is also a problem.
    pub is_empty: bool,
}

impl Report {
    pub fn has_problems(&self) -> bool {
        self.is_empty || self.topics.iter().any(|topic| !topic.problems.is_empty())
    }
}

/// Checks topics from the information of messages.
///
/// Gaps are detected only in topics whose period is known or which are specified with the maximum
/// interval, because others such as logs are silent by nature. Topics that start late are not
/// problems, because nodes often start after the recording.
///
/// # Arguments
/// * `topics` - Names of all topics in the bag, including the ones without messages.
/// * `messages` - Information of messages by the topic name.
/// * `options` - Options of the check.
pub fn check(
    topics: impl IntoIterator<Item = String>,
    mut messages: HashMap<String, Vec<MessageInfo>>,
    options: &CheckOptions,
) -> Report {
    // the end is decided from all topics, even if only some of them are checked
    let times = || messages.values().flatten().map(|message| message.log_time);
    let (start_ns, end_ns) = (times().min(), times().max());
    let total_size = to_size(messages.values().flatten());

    let registered: BTreeSet<_> = topics.into_iter().chain(messages.keys().cloned()).collect();
    let expected_topics = options.expected_rates.iter().map(|rate| &rate.topic);
    let specified: BTreeSet<_> = options
        .topics
        .iter()
        .chain(expected_topics)
        .cloned()
        .collect();
    let targets = match options.topics.is_empty() {
        true => registered.union(&specified).cloned().collect(),
        false => specified.clone(),
    };

    let topics = targets
        .into_iter()
        .map(|name| {
            let messages = messages.remove(&name).unwrap_or_default();
            if messages.is_empty() {
                let problem = match registered.contains(&name) {
                    true => Problem::Empty,
                    false => Problem::Missing,
                };
                // some topics are normally silent
                let is_problem = specified.contains(&name);
                return TopicHealth {
                    name,
                    count: 0,
                    size: 0,
                    rate: None,
                    delay: None,
                    max_gap_sec: None,
                    problems: is_problem.then_some(problem).into_iter().collect(),
                };
            }
            let is_specified = specified.contains(&name);
            check_topic(name, &messages, end_ns.unwrap_or(0), is_specified, options)
        })
        .collect();

    Report {
        topics,
        total_size,
        duration_sec: to_sec(start_ns.unwrap_or(0), end_ns.unwrap_or(0)),
        is_empty: end_ns.is_none(),
    }
}

fn check_topic(
    name: String,
    messages: &[MessageInfo],
    end_ns: u64,
    is_specified: bool,
    options: &CheckOptions,
) -> TopicHealth {
    // messages are not always stored in the order of time
    let mut times: Vec<_> = messages.iter().map(|message| message.log_time).collect();
    times.sort_unstable();
    let rate = to_rate(&times);
    let expected_hz = options
        .expected_rates
        .iter()
        .find(|expected| expected.topic == name)
        .map(|expected| expected.hz);

    // the expected period is reliable even if messages are too few or irregular
    let period = expected_hz
        .map(|hz| 1.0 / hz)
        .or_else(|| rate.as_ref()?.period_sec);
    let max_gap_sec = match options.max_gap_sec {
        Some(max_gap) => (is_specified || period.is_some()).then_some(max_gap),
        None => period.map(to_max_gap),
    };

    let mut problems = max_gap_sec.map_or(Vec::new(), |max_gap| find_gaps(&times, end_ns, max_gap));

    if let Some(expected_hz) = expected_hz {
        let hz = rate.as_ref().map(|rate| rate.mean_hz);
        let tolerance = expected_hz * options.rate_tolerance;
        if hz.is_none_or(|hz| (hz - expected_hz).abs() > tolerance) {
            problems.push(Problem::UnexpectedRate { hz, expected_hz });
        }
    }

    let mut delays = to_delays(messages);
    if let Some(max_delay) = options.max_delay_sec {
        let is_too_long = |delay: &&f64| delay.abs() > max_delay;
        let count = delays.iter().filter(is_too_long).count();
        let worst = delays.iter().max_by(|a, b| a.abs().total_cmp(&b.abs()));
        if count > 0
            && let Some(&worst_sec) = worst
        {
            problems.push(Problem::Delay { count, worst_sec });
        }
    }
    let delay = to_delay_stats(messages, &mut delays);
    if let Some(delay) = &delay
        && options.max_delay_sec.is_some()
    {
        // some topics never set stamps by design
        if is_specified && delay.unset_count > 0 {
            let count = delay.unset_count;
            problems.push(Problem::UnsetStamp { count });
        }
        if delay.unreadable_count > 0 {
            let count = delay.unreadable_count;
            problems.push(Problem::UnreadableStamp { count });
        }
    }

    TopicHealth {
        name,
        count: messages.len(),
        size: to_size(messages),
        rate,
        delay,
        max_gap_sec,
        problems,
    }
}

/// Returns gaps and the early stop of a topic if it is periodic, in the same way as [`check`]
/// without options.
///
/// # Arguments
/// * `timestamps` - Sorted timestamps of the topic.
/// * `end_ns` - Time of the last message in the bag.
pub(crate) fn find_periodic_gaps(timestamps: &[u64], end_ns: u64) -> Vec<Problem> {
    to_rate(timestamps)
        .and_then(|rate| rate.period_sec)
        .map_or(Vec::new(), |period| {
            find_gaps(timestamps, end_ns, to_max_gap(period))
        })
}

/// Returns the maximum interval allowed for the period in seconds.
fn to_max_gap(period_sec: f64) -> f64 {
    (period_sec * GAP_RATIO).max(MIN_GAP_SEC)
}

/// Returns intervals of sorted timestamps longer than the maximum in seconds.
fn find_gaps(timestamps: &[u64], end_ns: u64, max_gap_sec: f64) -> Vec<Problem> {
    let mut gaps: Vec<_> = timestamps
        .windows(2)
        .map(|pair| (pair[0], pair[1]))
        .filter(|&(start_ns, end_ns)| to_sec(start_ns, end_ns) > max_gap_sec)
        .map(|(start_ns, end_ns)| Problem::Gap { start_ns, end_ns })
        .collect();
    if let Some(&last_ns) = timestamps.last()
        && to_sec(last_ns, end_ns) > max_gap_sec
    {
        gaps.push(Problem::Stopped { last_ns, end_ns });
    }
    gaps
}

/// Returns statistics of sorted timestamps.
fn to_rate(timestamps: &[u64]) -> Option<RateStats> {
    let duration = to_sec(*timestamps.first()?, *timestamps.last()?);
    if duration <= 0.0 {
        return None;
    }
    let mut intervals: Vec<_> = timestamps
        .windows(2)
        .map(|pair| to_sec(pair[0], pair[1]))
        .collect();
    intervals.sort_unstable_by(f64::total_cmp);

    let count = intervals.len() as f64;
    let mean = duration / count;
    let variance = intervals
        .iter()
        .map(|sec| (sec - mean).powi(2))
        .sum::<f64>()
        / count;

    let median = intervals[intervals.len() / 2];
    let regular = intervals
        .iter()
        .filter(|sec| (0.5 * median..=1.5 * median).contains(*sec))
        .count() as f64;
    let is_periodic = timestamps.len() >= MIN_PERIODIC_COUNT
        && median > 0.0
        && regular / count >= MIN_PERIODIC_RATIO;

    Some(RateStats {
        mean_hz: 1.0 / mean,
        jitter_sec: variance.sqrt(),
        max_interval_sec: *intervals.last()?,
        period_sec: is_periodic.then_some(median),
    })
}

/// Returns the delay of messages in seconds, except for ones without valid stamps.
fn to_delays(messages: &[MessageInfo]) -> Vec<f64> {
    messages
        .iter()
        .filter_map(|message| match message.stamp {
            Stamp::Ns(ns) if ns != 0 => {
                Some((i128::from(message.log_time) - i128::from(ns)) as f64 / 1e9)
            }
            _ => None,
        })
        .collect()
}

/// Returns statistics of the delay, or `None` if messages do not have stamps.
fn to_delay_stats(messages: &[MessageInfo], delays: &mut [f64]) -> Option<DelayStats> {
    let count = |stamp| messages.iter().filter(|it| it.stamp == stamp).count();
    if count(Stamp::None) == messages.len() {
        return None;
    }

    // messages are not always stored in the order of time
    let mut messages: Vec<_> = messages.iter().collect();
    messages.sort_by_key(|message| message.log_time);
    let stamps: Vec<_> = messages
        .iter()
        .filter_map(|message| match message.stamp {
            Stamp::Ns(ns) if ns != 0 => Some(ns),
            _ => None,
        })
        .collect();

    delays.sort_unstable_by(f64::total_cmp);
    Some(DelayStats {
        unset_count: count(Stamp::Ns(0)),
        unreadable_count: count(Stamp::Unreadable),
        backward_count: stamps.windows(2).filter(|pair| pair[1] < pair[0]).count(),
        range: delays
            .first()
            .zip(delays.last())
            .map(|(&min, &max)| DelayRange {
                min_sec: min,
                median_sec: delays[delays.len() / 2],
                max_sec: max,
            }),
    })
}

fn to_size<'a>(messages: impl IntoIterator<Item = &'a MessageInfo>) -> u64 {
    messages.into_iter().map(|message| message.size).sum()
}

fn format_messages(count: usize) -> String {
    match count {
        1 => "1 message".to_string(),
        _ => format!("{} messages", format_count(count as u64)),
    }
}

fn to_sec(start_ns: u64, end_ns: u64) -> f64 {
    end_ns.saturating_sub(start_ns) as f64 / 1e9
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    /// Returns timestamps every 100 ms in the range of milliseconds.
    fn every_100ms(start: u64, end: u64) -> Vec<u64> {
        (start..end).step_by(100).map(|ms| ms * MS).collect()
    }

    /// Returns messages of 10 bytes.
    fn to_messages(times: Vec<u64>) -> Vec<MessageInfo> {
        let times = times.into_iter();
        times
            .map(|log_time| MessageInfo {
                log_time,
                size: 10,
                stamp: Stamp::None,
            })
            .collect()
    }

    fn check_topics(topics: &[(&str, Vec<u64>)], options: &CheckOptions) -> Vec<TopicHealth> {
        let topics = topics.iter().cloned();
        let messages = topics.map(|(name, times)| (name.to_string(), to_messages(times)));
        check(Vec::new(), messages.collect(), options).topics
    }

    fn problems(timestamps: Vec<u64>, options: &CheckOptions) -> Vec<Problem> {
        // another topic is recorded for 10 seconds
        let topics = [("/a", timestamps), ("/b", every_100ms(0, 10_001))];
        check_topics(&topics, options).remove(0).problems
    }

    fn expect(topic: &str, hz: f64) -> CheckOptions {
        CheckOptions {
            topics: Vec::new(),
            max_gap_sec: None,
            expected_rates: vec![ExpectedRate {
                topic: topic.to_string(),
                hz,
            }],
            rate_tolerance: 0.1,
            ..Default::default()
        }
    }

    #[test]
    fn test_rate() {
        let topics = check_topics(&[("/a", every_100ms(0, 10_001))], &Default::default());
        let rate = topics[0].rate.as_ref().unwrap();
        assert_eq!(topics[0].count, 101);
        assert!((rate.mean_hz - 10.0).abs() < 1e-9);
        assert!(rate.jitter_sec < 1e-9);
        assert_eq!(rate.max_interval_sec, 0.1);
        assert_eq!(rate.period_sec, Some(0.1));
    }

    #[test]
    fn test_rate_of_few_messages() {
        assert_eq!(to_rate(&[]), None);
        assert_eq!(to_rate(&[1]), None);
        assert_eq!(to_rate(&[1, 1]), None);
        assert_eq!(to_rate(&[0, 100 * MS]).unwrap().period_sec, None);
    }

    #[test]
    fn test_gap() {
        let mut timestamps = every_100ms(0, 4_000);
        timestamps.extend(every_100ms(6_000, 10_001));
        // the order of messages does not matter
        timestamps.reverse();
        let gap = Problem::Gap {
            start_ns: 3_900 * MS,
            end_ns: 6_000 * MS,
        };
        assert_eq!(problems(timestamps.clone(), &Default::default()), [gap]);

        let options = CheckOptions {
            max_gap_sec: Some(3.0),
            ..Default::default()
        };
        assert_eq!(problems(timestamps, &options), []);
    }

    #[test]
    fn test_short_delay_is_not_gap() {
        let mut timestamps = every_100ms(0, 4_000);
        timestamps.extend(every_100ms(4_300, 10_001));
        assert_eq!(problems(timestamps, &Default::default()), []);
    }

    #[test]
    fn test_late_start_and_early_stop() {
        assert_eq!(
            problems(every_100ms(5_000, 10_001), &Default::default()),
            []
        );
        assert_eq!(
            problems(every_100ms(0, 5_001), &Default::default()),
            [Problem::Stopped {
                last_ns: 5_000 * MS,
                end_ns: 10_000 * MS,
            }]
        );
    }

    #[test]
    fn test_irregular_topic_has_no_gap() {
        let timestamps = (0..30).map(|i| i * i * 5 * MS).collect();
        assert_eq!(problems(timestamps, &Default::default()), []);
    }

    #[test]
    fn test_specified_topics() {
        let topics = [
            ("/a", every_100ms(0, 1_000)),
            ("/b", every_100ms(0, 1_000)),
            ("/c", every_100ms(0, 10_000)),
        ];
        let options = CheckOptions {
            topics: vec!["/a".to_string(), "/x".to_string()],
            ..expect("/b", 10.0)
        };
        let result = check_topics(&topics, &options);
        let names: Vec<_> = result.iter().map(|topic| topic.name.as_str()).collect();
        assert_eq!(names, ["/a", "/b", "/x"]);
        // the end is decided from all topics
        assert!(matches!(result[0].problems[..], [Problem::Stopped { .. }]));
        assert_eq!(result[2].problems, [Problem::Missing]);
    }

    #[test]
    fn test_max_gap_of_irregular_topic() {
        // 2 of 5 messages are dropped, and also all of them for 3 seconds
        let timestamps: Vec<_> = every_100ms(0, 10_001)
            .into_iter()
            .enumerate()
            .filter(|(i, _)| i % 5 < 3 && !(40..70).contains(i))
            .map(|(_, time)| time)
            .collect();
        let mut options = CheckOptions {
            max_gap_sec: Some(1.0),
            ..Default::default()
        };
        assert_eq!(problems(timestamps.clone(), &options), []);
        options.topics.push("/a".to_string());
        assert!(matches!(
            problems(timestamps, &options)[..],
            [Problem::Gap { .. }]
        ));
    }

    #[test]
    fn test_early_stop_of_few_messages() {
        // the rate is correct until it stops
        assert!(matches!(
            problems(every_100ms(0, 500), &expect("/a", 10.0))[..],
            [Problem::Stopped { .. }]
        ));
    }

    #[test]
    fn test_topic_without_messages() {
        let check = |options| {
            let messages = to_messages(every_100ms(0, 1_000));
            let messages = HashMap::from([("/a".to_string(), messages)]);
            check(["/a", "/quiet"].map(String::from), messages, &options)
        };
        let report = check(CheckOptions::default());
        assert_eq!(report.topics[1].name, "/quiet");
        assert_eq!(report.topics[1].count, 0);
        assert!(!report.has_problems());

        for options in [
            expect("/quiet", 10.0),
            CheckOptions {
                topics: vec!["/quiet".to_string()],
                ..Default::default()
            },
        ] {
            let report = check(options);
            let quiet = report.topics.last().unwrap();
            assert_eq!(quiet.problems, [Problem::Empty]);
        }
    }

    #[test]
    fn test_size() {
        let messages = HashMap::from([
            ("/a".to_string(), to_messages(every_100ms(0, 1_000))),
            ("/b".to_string(), to_messages(every_100ms(500, 4_001))),
        ]);
        let options = CheckOptions {
            topics: vec!["/a".to_string()],
            ..Default::default()
        };
        let report = check(Vec::new(), messages, &options);
        assert_eq!(report.topics[0].size, 100);
        // topics that are not checked are also included
        assert_eq!(report.total_size, 100 + 360);
        assert_eq!(report.duration_sec, 4.0);
    }

    #[test]
    fn test_delay() {
        // pairs of the recorded time and the stamp in milliseconds
        let to_messages = |stamps: &[(u64, i64)]| -> Vec<_> {
            let messages = stamps.iter().map(|&(time, stamp)| MessageInfo {
                log_time: time * MS,
                size: 10,
                stamp: Stamp::Ns(stamp * MS as i64),
            });
            messages.collect()
        };
        let check = |messages: &[MessageInfo], is_specified: bool, max_delay_sec| {
            let topics = is_specified.then(|| "/a".to_string());
            let options = CheckOptions {
                topics: topics.into_iter().collect(),
                max_delay_sec,
                ..Default::default()
            };
            let messages = HashMap::from([("/a".to_string(), messages.to_vec())]);
            check(Vec::new(), messages, &options).topics.remove(0)
        };

        // the 3rd one is not set, the 4th one is of the future, and the last one goes back
        let stamps = [
            (1000, 900),
            (1100, 1080),
            (1200, 0),
            (1300, 1800),
            (1400, 1100),
        ];
        let stamps = to_messages(&stamps);
        let topic = check(&stamps, true, None);
        let delay = topic.delay.unwrap();
        assert_eq!((delay.unset_count, delay.backward_count), (1, 1));
        let range = DelayRange {
            min_sec: -0.5,
            median_sec: 0.1,
            max_sec: 0.3,
        };
        assert_eq!(delay.range, Some(range));
        assert_eq!(topic.problems, []);

        let too_long = Problem::Delay {
            count: 2,
            worst_sec: -0.5,
        };
        let topic = check(&stamps, false, Some(0.2));
        assert_eq!(topic.problems, std::slice::from_ref(&too_long));
        let unset = Problem::UnsetStamp { count: 1 };
        let topic = check(&stamps, true, Some(0.2));
        assert_eq!(topic.problems, [too_long, unset]);

        let topic = check(&to_messages(&[(1000, 0)]), false, Some(0.2));
        assert_eq!(topic.delay.unwrap().range, None);
        assert_eq!(topic.problems, []);

        // it is a problem even if the topic is not specified
        let unreadable = MessageInfo {
            stamp: Stamp::Unreadable,
            ..stamps[0]
        };
        let topic = check(&[stamps[0], unreadable], false, Some(0.2));
        assert_eq!(topic.problems, [Problem::UnreadableStamp { count: 1 }]);
        let topic = check(&[stamps[0], unreadable], true, None);
        assert_eq!(topic.delay.unwrap().unreadable_count, 1);
        assert_eq!(topic.problems, []);
    }

    #[test]
    fn test_empty_bag() {
        let report = check(Vec::new(), HashMap::new(), &Default::default());
        assert!(report.is_empty);
        assert!(report.has_problems());
    }

    #[test]
    fn test_expected_rate() {
        let timestamps = || every_100ms(0, 10_001);
        assert_eq!(problems(timestamps(), &expect("/a", 10.5)), []);
        assert!(matches!(
            problems(timestamps(), &expect("/a", 20.0))[..],
            [Problem::UnexpectedRate { hz: Some(_), .. }]
        ));
        assert!(matches!(
            problems(vec![0], &expect("/a", 20.0))[..],
            [
                Problem::Stopped { .. },
                Problem::UnexpectedRate { hz: None, .. }
            ]
        ));

        let topics = check_topics(&[("/a", timestamps())], &expect("/c", 10.0));
        assert_eq!(topics[1].name, "/c");
        assert_eq!(topics[1].problems, [Problem::Missing]);
    }
}
