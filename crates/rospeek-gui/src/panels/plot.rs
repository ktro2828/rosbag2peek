use egui::{Button, Label, RichText, TextFormat, TextStyle, Ui, text::LayoutJob};
use egui_plot::{Line, Plot, PlotPoint, PlotPoints, VLine};

use rospeek_app::{
    series::{MAX_SERIES, SeriesList},
    worker::SeriesKey,
};

use crate::theme::series_color;

/// Plots of numeric fields, whose time is relative to the start of the bag.
#[derive(Default)]
pub struct PlotPanel {
    series: SeriesList<PlotPoint>,
    /// Whether to fit the view to the data in the next frame.
    fit: bool,
}

impl PlotPanel {
    pub fn is_empty(&self) -> bool {
        self.series.is_empty()
    }

    /// Adds a series, and returns whether its values must be loaded.
    pub fn add(&mut self, key: SeriesKey) -> Result<bool, String> {
        self.series.add(key)
    }

    /// Sets loaded values, and shows all of them.
    pub fn set_values(
        &mut self,
        key: &SeriesKey,
        values: Result<Vec<(u64, f64)>, String>,
        start_ns: u64,
    ) {
        self.fit |= self
            .series
            .set_values(key, values, start_ns, PlotPoint::new);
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

            self.series.0.retain(|series| {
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
            for series in &self.series.0 {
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
