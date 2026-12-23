use std::collections::HashMap;

use egui::{
    Align2, ComboBox, CursorIcon, Key, Rect, ScrollArea, Sense, Stroke, TextStyle, Ui, pos2, vec2,
};
use rospeek_core::Topic;

use crate::theme::accent_color;

/// Number of divisions of the time axis to count messages.
const BINS: usize = 400;
const LANE_HEIGHT: f32 = 18.0;
const LABEL_WIDTH: f32 = 220.0;
const SPEEDS: [f64; 6] = [0.1, 0.5, 1.0, 2.0, 5.0, 10.0];

/// Number of messages in each division of the time axis.
struct Histogram {
    bins: Vec<u32>,
    max: u32,
}

impl Histogram {
    fn new(bins: Vec<u32>) -> Self {
        let max = bins.iter().copied().max().unwrap_or_default();
        Self { bins, max }
    }
}

struct Lane {
    /// Timestamps and offsets of messages, sorted by the timestamp.
    messages: Vec<(u64, usize)>,
    histogram: Histogram,
}

/// Time of all messages in the bag.
pub struct Timeline {
    start_ns: u64,
    end_ns: u64,
    lanes: HashMap<String, Lane>,
    total: Histogram,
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
}

/// Returns the division including the time. Messages can be published before the start of the
/// recording, such as latched ones, so that the time out of the range is put in the edge.
fn to_bin(time_ns: u64, start_ns: u64, end_ns: u64) -> usize {
    let duration = end_ns.saturating_sub(start_ns).max(1);
    let elapsed = time_ns.saturating_sub(start_ns).min(duration);
    ((elapsed as f64 / duration as f64 * BINS as f64) as usize).min(BINS - 1)
}

/// Operation requested by the user.
pub enum TimelineAction {
    /// The cursor is moved or the playback is started.
    Follow,
    SelectTopic(usize),
}

/// Time axis of the bag with the cursor and the playback.
pub struct TimelinePanel {
    /// `None` while loading.
    timeline: Option<Result<Timeline, String>>,
    cursor_ns: u64,
    playing: bool,
    speed: f64,
    /// Whether to show lanes of all topics.
    expanded: bool,
}

impl Default for TimelinePanel {
    fn default() -> Self {
        Self {
            timeline: None,
            cursor_ns: 0,
            playing: false,
            speed: 1.0,
            expanded: false,
        }
    }
}

impl TimelinePanel {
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

    fn loaded(&self) -> Option<&Timeline> {
        self.timeline.as_ref()?.as_ref().ok()
    }

    /// Starts or stops the playback, and returns whether it is started.
    fn toggle(&mut self) -> bool {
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
    fn advance(&mut self, elapsed_sec: f64) {
        if let Some(Ok(timeline)) = &self.timeline {
            let elapsed_ns = (elapsed_sec * self.speed * 1e9) as u64;
            self.cursor_ns = self
                .cursor_ns
                .saturating_add(elapsed_ns)
                .min(timeline.end_ns);
            self.playing = self.cursor_ns < timeline.end_ns;
        }
    }

    /// Shows the panel. `selected` is the index of the selected topic.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        topics: &[Topic],
        selected: Option<usize>,
    ) -> Option<TimelineAction> {
        if self.playing {
            self.advance(f64::from(ui.input(|i| i.stable_dt)));
            ui.ctx().request_repaint();
        }

        let mut action = None;
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let space = !ui.ctx().wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Space));
            let text = if self.playing {
                "⏸ Pause"
            } else {
                "▶ Play"
            };
            let button = ui
                .add_enabled(self.loaded().is_some(), egui::Button::new(text))
                .on_hover_text("Play or pause (Space)");
            if (button.clicked() || space) && self.toggle() {
                action = Some(TimelineAction::Follow);
            }

            ComboBox::from_id_salt("speed")
                .width(64.0)
                .selected_text(format!("×{}", self.speed))
                .show_ui(ui, |ui| {
                    for speed in SPEEDS {
                        ui.selectable_value(&mut self.speed, speed, format!("×{speed}"));
                    }
                });

            match &self.timeline {
                None => {
                    ui.spinner();
                    ui.weak("Loading the timeline...");
                }
                Some(Err(e)) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                Some(Ok(timeline)) => {
                    let to_sec = |ns: u64| (ns - timeline.start_ns) as f64 / 1e9;
                    ui.monospace(format!(
                        "{:.3} / {:.3} s",
                        to_sec(self.cursor_ns),
                        to_sec(timeline.end_ns)
                    ));
                }
            }
            ui.toggle_value(&mut self.expanded, "All topics")
                .on_hover_text("Show when messages of each topic are recorded");
        });

        let Some(Ok(timeline)) = &self.timeline else {
            return action;
        };
        let mut seek = show_lane(ui, "Bag", &timeline.total, timeline, self.cursor_ns, false).seek;
        if let Some(topic) = selected.map(|index| &topics[index])
            && let Some(lane) = timeline.lanes.get(&topic.name)
        {
            let histogram = &lane.histogram;
            let response = show_lane(ui, &topic.name, histogram, timeline, self.cursor_ns, true);
            seek = seek.or(response.seek);
        }
        if self.expanded {
            ui.separator();
            ScrollArea::vertical()
                .max_height(120.0)
                .auto_shrink([false, true])
                .show_rows(ui, LANE_HEIGHT, topics.len(), |ui, rows| {
                    for index in rows {
                        let topic = &topics[index];
                        let empty = Histogram::new(Vec::new());
                        let histogram = timeline
                            .lanes
                            .get(&topic.name)
                            .map_or(&empty, |lane| &lane.histogram);
                        let response = show_lane(
                            ui,
                            &topic.name,
                            histogram,
                            timeline,
                            self.cursor_ns,
                            selected == Some(index),
                        );
                        seek = seek.or(response.seek);
                        if response.label_clicked {
                            action = Some(TimelineAction::SelectTopic(index));
                        }
                    }
                });
        }
        ui.add_space(4.0);

        if let Some(time_ns) = seek {
            self.seek(time_ns);
            action = Some(TimelineAction::Follow);
        }
        action
    }
}

struct LaneResponse {
    /// Time to move the cursor to.
    seek: Option<u64>,
    label_clicked: bool,
}

/// Shows the label and the distribution of messages in a line.
fn show_lane(
    ui: &mut Ui,
    name: &str,
    histogram: &Histogram,
    timeline: &Timeline,
    cursor_ns: u64,
    selected: bool,
) -> LaneResponse {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), LANE_HEIGHT), Sense::hover());
    let id = ui.id().with(("lane", name, rect.min.y as i32));
    let (label_rect, track) = rect.split_left_right_at_x(rect.left() + LABEL_WIDTH);
    let track = Rect::from_min_max(track.min + vec2(8.0, 2.0), track.max - vec2(4.0, 2.0));

    // the end of the name is more important than the namespace
    let label = ui.interact(label_rect, id.with("label"), Sense::click());
    let color = if selected || label.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    ui.painter().with_clip_rect(label_rect).text(
        label_rect.right_center(),
        Align2::RIGHT_CENTER,
        name,
        TextStyle::Small.resolve(ui.style()),
        color,
    );
    let label = label.on_hover_text(name);

    let painter = ui.painter_at(track.expand(2.0));
    painter.rect_filled(track, 2, ui.visuals().faint_bg_color);
    let width = track.width() / BINS as f32;
    let accent = accent_color(ui);
    for (i, count) in histogram.bins.iter().enumerate() {
        if *count > 0 {
            // align with pixels to avoid gaps between bars
            let left = (track.left() + width * i as f32).round();
            let right = (track.left() + width * (i + 1) as f32).round();
            // keep a single message visible
            let bar = Rect::from_min_max(
                pos2(left, track.top()),
                pos2(right.max(left + 1.0), track.bottom()),
            );
            let density = *count as f32 / histogram.max as f32;
            painter.rect_filled(bar, 0, accent.gamma_multiply(0.3 + 0.7 * density));
        }
    }

    let duration = timeline.end_ns.saturating_sub(timeline.start_ns);
    let ratio = (cursor_ns - timeline.start_ns) as f64 / duration.max(1) as f64;
    let stroke = Stroke::new(2.0_f32, ui.visuals().strong_text_color());
    let x = track.left() + track.width() * ratio as f32;
    painter.vline(x, track.expand(2.0).y_range(), stroke);

    let response = ui
        .interact(track, id.with("track"), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let seek = response
        .interact_pointer_pos()
        .filter(|_| response.is_pointer_button_down_on() || response.clicked())
        .map(|pos| {
            let ratio = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
            timeline.start_ns + (f64::from(ratio) * duration as f64) as u64
        });
    LaneResponse {
        seek,
        label_clicked: label.clicked(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> TimelinePanel {
        let timestamps = HashMap::from([("/foo".to_string(), vec![100, 300, 200])]);
        let mut panel = TimelinePanel::default();
        panel.set_timeline(Ok(Timeline::new(timestamps, 100, 1_000_000_100)));
        panel
    }

    #[test]
    fn test_current_offset() {
        let mut panel = panel();
        assert_eq!(panel.current_offset("/foo"), Some(0));
        assert_eq!(panel.current_offset("/bar"), None);

        // messages are not stored in the order of time
        panel.seek(250);
        assert_eq!(panel.current_offset("/foo"), Some(2));
        panel.seek(u64::MAX);
        assert_eq!(panel.current_offset("/foo"), Some(1));
        assert_eq!(panel.cursor_ns(), Some(1_000_000_100));
    }

    #[test]
    fn test_playback() {
        let mut panel = panel();
        panel.speed = 2.0;
        assert!(panel.toggle());
        panel.advance(0.25);
        assert_eq!(panel.cursor_ns(), Some(500_000_100));
        assert!(panel.playing);

        // stops at the end, and restarts from the beginning
        panel.advance(1.0);
        assert!(!panel.playing);
        assert!(panel.toggle());
        assert_eq!(panel.cursor_ns(), Some(100));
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
