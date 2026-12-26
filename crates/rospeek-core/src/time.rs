use std::str::FromStr;

use anyhow::{Context, bail, ensure};
use chrono::DateTime;

use crate::RosPeekResult;

const INVALID_OFFSET: &str = "Use numbers with units (h, m, s, ms, us, ns), such as +10s or +1m30s";
const TOO_LARGE_OFFSET: &str = "Too large offset";

/// Units of offsets in nanoseconds.
const UNITS: [(&str, u64); 6] = [
    ("ns", 1),
    ("us", 1_000),
    ("ms", 1_000_000),
    ("s", 1_000_000_000),
    ("m", 60_000_000_000),
    ("h", 3_600_000_000_000),
];

/// Time in a bag, which is parsed from one of:
///
/// - Nanoseconds since the Unix epoch, such as `1767258020000000000`
/// - RFC 3339, such as `2026-01-01T09:00:20Z`, which is in UTC if it has no time zone
/// - Offset from the start of the bag, such as `+10s` or `+1m30s`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BagTime {
    /// Nanoseconds since the Unix epoch.
    Absolute(u64),
    /// Nanoseconds since the start of the bag.
    Offset(u64),
}

impl BagTime {
    /// Converts into nanoseconds since the Unix epoch.
    ///
    /// # Arguments
    /// * `start_ns` - Start time of the bag in nanoseconds since the Unix epoch.
    pub fn resolve(self, start_ns: u64) -> u64 {
        match self {
            Self::Absolute(ns) => ns,
            Self::Offset(ns) => start_ns.saturating_add(ns),
        }
    }
}

impl FromStr for BagTime {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> RosPeekResult<Self> {
        let text = text.trim();
        if let Some(offset) = text.strip_prefix('+') {
            return parse_offset(offset).map(Self::Offset);
        }
        if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(Self::Absolute(text.parse().context("Too large time")?));
        }
        parse_date_time(text).map(Self::Absolute)
    }
}

fn parse_date_time(text: &str) -> RosPeekResult<u64> {
    // times shown by rospeek have no time zone, or end with `UTC`
    let utc = text.strip_suffix("UTC").unwrap_or(text).trim_end();
    let Ok(time) = DateTime::parse_from_rfc3339(text)
        .or_else(|_| DateTime::parse_from_rfc3339(&format!("{utc}Z")))
    else {
        bail!(
            "Use nanoseconds, RFC 3339 such as 2026-01-01T09:00:20Z, or an offset from the start of the bag such as +10s"
        );
    };
    time.timestamp_nanos_opt()
        .and_then(|ns| u64::try_from(ns).ok())
        .context("Time must be between 1970 and 2262")
}

/// Parses numbers with units, such as `1.5s` or `1m30s`, into nanoseconds.
fn parse_offset(text: &str) -> RosPeekResult<u64> {
    if text.is_empty() {
        bail!(INVALID_OFFSET);
    }
    let mut total = 0u64;
    let mut rest = text;
    while !rest.is_empty() {
        let unit_start = rest.find(|c: char| c.is_ascii_alphabetic());
        let (number, tail) = rest.split_at(unit_start.context(INVALID_OFFSET)?);
        let unit_end = tail
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(tail.len());
        let (unit, tail) = tail.split_at(unit_end);
        let (_, unit_ns) = UNITS
            .iter()
            .find(|(name, _)| *name == unit)
            .context(INVALID_OFFSET)?;
        let ns = scale(number, *unit_ns)?;
        total = total.checked_add(ns).context(TOO_LARGE_OFFSET)?;
        rest = tail;
    }
    Ok(total)
}

/// Multiplies a decimal number without the rounding errors of floating points.
fn scale(number: &str, unit: u64) -> RosPeekResult<u64> {
    let (integer, fraction) = number.split_once('.').unwrap_or((number, "0"));
    let is_digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    ensure!(is_digits(integer) && is_digits(fraction), INVALID_OFFSET);

    // digits after 18 are less than a nanosecond in any unit
    let fraction = &fraction[..fraction.len().min(18)];
    let numerator = fraction.parse::<u128>()? * u128::from(unit);
    let fraction_ns = u64::try_from(numerator / 10u128.pow(fraction.len() as u32))?;

    integer
        .parse::<u64>()
        .ok()
        .and_then(|integer| integer.checked_mul(unit)?.checked_add(fraction_ns))
        .context(TOO_LARGE_OFFSET)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ns_to_iso;

    const TIME: u64 = 1_767_258_020_000_000_000;

    fn parse(text: &str) -> BagTime {
        text.parse().unwrap()
    }

    fn error(text: &str) -> String {
        text.parse::<BagTime>().unwrap_err().to_string()
    }

    #[test]
    fn test_absolute() {
        for text in [
            "1767258020000000000",
            "2026-01-01T09:00:20Z",
            "2026-01-01t09:00:20z",
            "2026-01-01T18:00:20+09:00",
            "2026-01-01T03:30:20.000-05:30",
            // in UTC without the time zone
            "2026-01-01T09:00:20",
            "2026-01-01 09:00:20.000",
            "2026-01-01 09:00:20 UTC",
        ] {
            assert_eq!(parse(text), BagTime::Absolute(TIME), "{text}");
        }
        assert_eq!(
            parse("2026-01-01T09:00:20.123456789Z"),
            BagTime::Absolute(TIME + 123_456_789)
        );
        assert_eq!(parse(&ns_to_iso(TIME)), BagTime::Absolute(TIME));
        assert_eq!(parse("0"), BagTime::Absolute(0));
    }

    #[test]
    fn test_offset() {
        for (text, ns) in [
            ("+10s", 10_000_000_000),
            ("+0s", 0),
            ("+1.5s", 1_500_000_000),
            ("+0.1s", 100_000_000),
            ("+500ms", 500_000_000),
            ("+3us", 3_000),
            ("+7ns", 7),
            ("+1m30s", 90_000_000_000),
            ("+1h2m3.004s", 3_723_004_000_000),
            (
                "+1.0000000019999999999999999999999999999999999s",
                1_000_000_001,
            ),
        ] {
            assert_eq!(parse(text), BagTime::Offset(ns), "{text}");
        }
    }

    #[test]
    fn test_resolve() {
        assert_eq!(BagTime::Absolute(5).resolve(100), 5);
        assert_eq!(BagTime::Offset(5).resolve(100), 105);
        assert_eq!(BagTime::Offset(u64::MAX).resolve(100), u64::MAX);
    }

    #[test]
    fn test_invalid() {
        for text in [
            "",
            "now",
            "10s",
            "-10s",
            "2026-01-01",
            "2026-01-01T09:00",
            "2026-13-01T09:00:20Z",
            "2026-01-01T09:00:20+0900",
            "2026-01-01T18:00:20+09:00 UTC",
        ] {
            assert!(
                error(text).starts_with("Use nanoseconds, RFC 3339"),
                "{text}"
            );
        }
        for text in [
            "+", "+10", "+s", "+1.s", "+.5s", "+1.2.3s", "+-1s", "+1d", "+1 s", "+1s2", "+é",
        ] {
            assert!(error(text).starts_with("Use numbers with units"), "{text}");
        }
        for text in [
            "99999999999999999999",
            "+99999999h",
            "+99999999999999999999s",
            "+5124095h1000h",
        ] {
            assert!(error(text).starts_with("Too large"), "{text}");
        }
        for text in ["1969-12-31T23:59:59Z", "2300-01-01T00:00:00Z"] {
            assert!(error(text).contains("between 1970 and 2262"), "{text}");
        }
    }
}
