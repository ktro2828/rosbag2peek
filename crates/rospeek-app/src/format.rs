use rospeek_core::{StorageType, ns_to_iso};

/// Formats a number with thousands separators.
pub fn format_count(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Returns the name of the format of the bag.
pub fn format_storage(storage: &StorageType) -> &'static str {
    match storage {
        StorageType::Sqlite3 => "SQLite3 (.db3)",
        StorageType::Mcap => "MCAP",
    }
}

/// Formats the size in GiB with the appropriate unit.
pub fn format_size(gib: f64) -> String {
    let mib = gib * 1024.0;
    if gib >= 1.0 {
        format!("{gib:.2} GiB")
    } else if mib >= 1.0 {
        format!("{mib:.1} MiB")
    } else {
        format!("{:.1} KiB", mib * 1024.0)
    }
}

/// Formats the size in bytes with the appropriate unit.
pub fn format_bytes(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        _ => format_size(bytes as f64 / 1024f64.powi(3)),
    }
}

/// Formats the duration in seconds with the appropriate units.
pub fn format_duration(sec: f64) -> String {
    let total = sec as u64;
    let (hours, minutes) = (total / 3600, total / 60 % 60);
    let seconds = sec % 60.0;
    if hours > 0 {
        format!("{hours}h {minutes:02}m {:02}s", seconds as u64)
    } else if minutes > 0 {
        format!("{minutes}m {:02}s", seconds as u64)
    } else {
        format!("{seconds:.2} s")
    }
}

/// Formats nanoseconds since the Unix epoch in milliseconds.
pub fn format_time(ns: u64) -> String {
    format!("{}.{:03}", ns_to_iso(ns), ns / 1_000_000 % 1000)
}

/// Formats nanoseconds since the Unix epoch without rounding, such as
/// `2026-01-01 09:00:00.000537456 UTC`.
///
/// Messages can be lost if a rounded time is passed to options such as `--until`.
pub fn format_exact_time(ns: u64) -> String {
    format!("{}.{:09} UTC", ns_to_iso(ns), ns % 1_000_000_000)
}

/// Converts bytes to string representation.
pub fn dump_bytes(bytes: &[u8], max_line: usize) -> String {
    const CHUNK_SIZE: usize = 16;
    let mut out = String::new();
    for (line_idx, chunk) in bytes.chunks(CHUNK_SIZE).enumerate() {
        if line_idx >= max_line {
            out.push_str("...");
            break;
        }

        // offset
        out.push_str(&format!("{:08x}: ", line_idx * CHUNK_SIZE));

        // hex (push separator per 4-bytes)
        for i in 0..CHUNK_SIZE {
            if i > 0 && i % 4 == 0 {
                out.push_str("| ");
            }

            if let Some(byte) = chunk.get(i) {
                out.push_str(&format!("{byte:02x} "));
            } else {
                out.push_str("   ");
            }
        }

        // ascii
        out.push(' ');
        for b in chunk {
            let c = if b.is_ascii_graphic() {
                *b as char
            } else {
                '.'
            };
            out.push(c);
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_count() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1000), "1,000");
        assert_eq!(format_count(1234567), "1,234,567");
    }

    #[test]
    fn test_format_size() {
        assert_eq!(format_size(2.5), "2.50 GiB");
        assert_eq!(format_size(0.5), "512.0 MiB");
        assert_eq!(format_size(1.0 / 1024.0 / 1024.0), "1.0 KiB");
    }

    #[test]
    fn test_format_bytes() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(3 << 30), "3.00 GiB");
    }

    #[test]
    fn test_format_duration() {
        assert_eq!(format_duration(3.456), "3.46 s");
        assert_eq!(format_duration(71.13), "1m 11s");
        assert_eq!(format_duration(3725.0), "1h 02m 05s");
    }
}
