use std::path::Path;

use egui::{Grid, RichText, Ui};
use rospeek_core::{BagStats, StorageType, Topic};

use crate::theme::{card, format_count};

/// Shows the statistics of the bag.
pub fn show(ui: &mut Ui, stats: &BagStats, topics: &[Topic]) {
    let name = Path::new(&stats.path)
        .file_name()
        .map_or(stats.path.as_str().into(), |name| name.to_string_lossy());
    let messages = topics.iter().map(|topic| topic.count).sum();

    card(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(name).strong()).truncate())
            .on_hover_text(&stats.path);
        Grid::new("overview").num_columns(2).show(ui, |ui| {
            for (label, value) in [
                ("Format", format_storage(&stats.storage_type).to_string()),
                ("Size", format_size(stats.size_bytes)),
                ("Duration", format_duration(stats.duration_sec)),
                ("Start", format!("{} UTC", stats.start_time)),
                ("End", format!("{} UTC", stats.end_time)),
                ("Topics", format_count(topics.len() as u64)),
                ("Messages", format_count(messages)),
            ] {
                ui.label(RichText::new(label).weak());
                ui.label(value);
                ui.end_row();
            }
        });
    });
}

fn format_storage(storage: &StorageType) -> &'static str {
    match storage {
        StorageType::Sqlite3 => "SQLite3 (.db3)",
        StorageType::Mcap => "MCAP",
    }
}

/// Formats the size in GiB with the appropriate unit.
fn format_size(gib: f64) -> String {
    let mib = gib * 1024.0;
    if gib >= 1.0 {
        format!("{gib:.2} GiB")
    } else if mib >= 1.0 {
        format!("{mib:.1} MiB")
    } else {
        format!("{:.1} KiB", mib * 1024.0)
    }
}

fn format_duration(sec: f64) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_size() {
        assert_eq!(format_size(2.5), "2.50 GiB");
        assert_eq!(format_size(0.5), "512.0 MiB");
        assert_eq!(format_size(1.0 / 1024.0 / 1024.0), "1.0 KiB");
    }

    #[test]
    fn test_format_duration() {
        assert_eq!(format_duration(3.456), "3.46 s");
        assert_eq!(format_duration(71.13), "1m 11s");
        assert_eq!(format_duration(3725.0), "1h 02m 05s");
    }
}
