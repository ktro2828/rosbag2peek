use std::path::Path;

use egui::{Grid, RichText, Ui};
use rospeek_app::format::{format_count, format_duration, format_size, format_storage};
use rospeek_core::{BagStats, Topic};

use crate::theme::card;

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
