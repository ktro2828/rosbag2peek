use egui::{Button, Label, RichText, TextFormat, TextStyle, Ui, text::LayoutJob};
use egui_plot::{Line, Plot, PlotPoint, PlotPoints, VLine};

use rospeek_app::worker::SeriesKey;

use crate::theme::{MAX_SERIES, series_color};

struct Series {
    key: SeriesKey,
    /// Index of the color, which is kept when other series are removed.
    slot: usize,
    /// `None` while loading.
    points: Option<Result<Vec<PlotPoint>, String>>,
}

impl Series {
    fn name(&self) -> String {
        format!("{} {}", self.key.topic, self.key.path)
    }
}

/// Plots of numeric fields, whose time is relative to the start of the bag.
#[derive(Default)]
pub struct PlotPanel {
    series: Vec<Series>,
    /// Whether to fit the view to the data in the next frame.
    fit: bool,
}

impl PlotPanel {
    pub fn is_empty(&self) -> bool {
        self.series.is_empty()
    }

    /// Adds a series, and returns whether its values must be loaded.
    pub fn add(&mut self, key: SeriesKey) -> Result<bool, String> {
        if self.series.iter().any(|series| series.key == key) {
            return Ok(false);
        }
        let slot = (0..MAX_SERIES)
            .find(|slot| self.series.iter().all(|series| series.slot != *slot))
            .ok_or_else(|| format!("Up to {MAX_SERIES} fields can be plotted"))?;
        self.series.push(Series {
            key,
            slot,
            points: None,
        });
        Ok(true)
    }

    /// Sets loaded values, which are ignored if the series has been removed.
    pub fn set_values(
        &mut self,
        key: &SeriesKey,
        values: Result<Vec<(u64, f64)>, String>,
        start_ns: u64,
    ) {
        if let Some(series) = self.series.iter_mut().find(|series| series.key == *key) {
            series.points = Some(values.map(|values| {
                values
                    .into_iter()
                    .map(|(ns, value)| PlotPoint::new(to_relative_sec(ns, start_ns), value))
                    .collect()
            }));
            self.fit = true;
        }
    }

    /// Shows plots with the cursor at the time in seconds from the start of the bag.
    ///
    /// # Returns
    /// The clicked time.
    pub fn show(&mut self, ui: &mut Ui, cursor_sec: Option<f64>) -> Option<f64> {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Plot").strong());
            if ui
                .button("Fit")
                .on_hover_text("Fit the view to all data. Double-clicking the plot does the same.")
                .clicked()
            {
                self.fit = true;
            }
            let clear = ui.button("Clear").clicked();
            ui.separator();

            self.series.retain(|series| {
                let name = series.name();
                let (text, color) = match &series.points {
                    None => (name.clone(), ui.visuals().weak_text_color()),
                    Some(Ok(points)) if points.is_empty() => (
                        format!("{name} (no values)"),
                        ui.visuals().weak_text_color(),
                    ),
                    Some(Ok(_)) => (name.clone(), ui.visuals().text_color()),
                    Some(Err(_)) => (name.clone(), ui.visuals().error_fg_color),
                };
                // a single label, so that the marker is not separated from the name by wrapping
                let font = TextStyle::Body.resolve(ui.style());
                let mut job = LayoutJob::default();
                let marker = TextFormat::simple(font.clone(), series_color(ui, series.slot));
                job.append("⏺ ", 0.0, marker);
                job.append(&text, 0.0, TextFormat::simple(font, color));
                let label = ui.add(Label::new(job).extend());
                match &series.points {
                    None => {
                        ui.spinner();
                    }
                    Some(Err(e)) => {
                        label.on_hover_text(e);
                    }
                    Some(Ok(_)) => {}
                }
                let removed = ui
                    .add(Button::new("✖").small().frame(false))
                    .on_hover_text(format!("Remove {name}"))
                    .clicked();
                !removed && !clear
            });
        });

        let mut plot = Plot::new("plot")
            .x_axis_label("Time from the start of the bag [s]")
            .label_formatter(|name, point| {
                let position = format!("t = {:.3} s\n{:.6}", point.x, point.y);
                if name.is_empty() {
                    position
                } else {
                    format!("{name}\n{position}")
                }
            });
        if std::mem::take(&mut self.fit) {
            plot = plot.reset();
        }
        let colors: Vec<_> = (0..MAX_SERIES).map(|slot| series_color(ui, slot)).collect();
        let cursor_color = ui.visuals().strong_text_color();
        let response = plot.show(ui, |plot_ui| {
            if let Some(cursor) = cursor_sec {
                plot_ui.vline(
                    VLine::new("", cursor)
                        .color(cursor_color)
                        .allow_hover(false),
                );
            }
            for series in &self.series {
                if let Some(Ok(points)) = &series.points {
                    let color = colors[series.slot];
                    plot_ui.line(
                        Line::new(series.name(), PlotPoints::Borrowed(points))
                            .color(color)
                            .width(2.0_f32),
                    );
                }
            }
            plot_ui.pointer_coordinate()
        });
        response
            .inner
            .filter(|_| response.response.clicked())
            .map(|point| point.x)
    }
}

/// Converts the timestamp to seconds from the start, which can be negative.
pub fn to_relative_sec(ns: u64, start_ns: u64) -> f64 {
    // subtract as integers, since the precision of f64 is not enough for timestamps
    (i128::from(ns) - i128::from(start_ns)) as f64 / 1e9
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(index: usize) -> SeriesKey {
        SeriesKey {
            topic: "/foo".to_string(),
            path: index.to_string(),
        }
    }

    #[test]
    fn test_slots() {
        let mut panel = PlotPanel::default();
        for i in 0..MAX_SERIES {
            assert_eq!(panel.add(key(i)), Ok(true));
        }
        assert_eq!(panel.add(key(0)), Ok(false));
        assert!(panel.add(key(MAX_SERIES)).is_err());

        // the color of the removed series is reused, and the others are kept
        panel.series.remove(2);
        assert_eq!(panel.add(key(MAX_SERIES)), Ok(true));
        assert_eq!(panel.series[2].slot, 3);
        assert_eq!(panel.series.last().unwrap().slot, 2);
    }

    #[test]
    fn test_to_relative_sec() {
        let start = 1_700_000_000_000_000_000;
        assert_eq!(to_relative_sec(start + 1_500_000_000, start), 1.5);
        assert_eq!(to_relative_sec(start - 1_000_000, start), -0.001);
    }
}
