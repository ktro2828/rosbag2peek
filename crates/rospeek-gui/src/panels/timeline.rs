use egui::{
    Align2, ComboBox, CursorIcon, Key, Rect, ScrollArea, Sense, Stroke, TextStyle, Ui, pos2, vec2,
};
use rospeek_app::{
    health::Problem,
    timeline::{BINS, Histogram, Playback, SPEEDS, Timeline},
};
use rospeek_core::Topic;

use crate::theme::accent_color;

const LANE_HEIGHT: f32 = 18.0;
const LABEL_WIDTH: f32 = 220.0;
/// Short gaps are widened to this so that they are visible in long bags.
const MIN_GAP_WIDTH: f32 = 3.0;

/// Operation requested by the user.
pub enum TimelineAction {
    /// The cursor is moved or the playback is started.
    Follow,
    SelectTopic(usize),
}

/// Time axis of the bag with the cursor and the playback.
#[derive(Default)]
pub struct TimelinePanel {
    pub playback: Playback,
    /// Whether to show lanes of all topics.
    expanded: bool,
}

impl TimelinePanel {
    /// Shows the panel. `selected` is the index of the selected topic.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        topics: &[Topic],
        selected: Option<usize>,
    ) -> Option<TimelineAction> {
        if self.playback.playing {
            self.playback.advance(f64::from(ui.input(|i| i.stable_dt)));
            ui.ctx().request_repaint();
        }

        let cursor_ns = self.playback.cursor_ns().unwrap_or_default();
        let mut action = None;
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let space = !ui.ctx().wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Space));
            let text = if self.playback.playing {
                "⏸ Pause"
            } else {
                "▶ Play"
            };
            let button = ui
                .add_enabled(self.playback.loaded().is_some(), egui::Button::new(text))
                .on_hover_text("Play or pause (Space)");
            if (button.clicked() || space) && self.playback.toggle() {
                action = Some(TimelineAction::Follow);
            }

            ComboBox::from_id_salt("speed")
                .width(64.0)
                .selected_text(format!("×{}", self.playback.speed))
                .show_ui(ui, |ui| {
                    for speed in SPEEDS {
                        ui.selectable_value(&mut self.playback.speed, speed, format!("×{speed}"));
                    }
                });

            match &self.playback.timeline {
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
                        to_sec(cursor_ns),
                        to_sec(timeline.end_ns)
                    ));
                }
            }
            ui.toggle_value(&mut self.expanded, "All topics")
                .on_hover_text("Show when messages of each topic are recorded");
            let gap_count = self.playback.loaded().map_or(0, Timeline::gap_topic_count);
            if gap_count > 0 {
                let text = match gap_count {
                    1 => "⚠ Gaps in 1 topic".to_string(),
                    _ => format!("⚠ Gaps in {gap_count} topics"),
                };
                ui.colored_label(ui.visuals().error_fg_color, text)
                    .on_hover_text(
                        "Periodic topics were silent for a while, or until the end of the bag",
                    );
            }
        });

        let Some(Ok(timeline)) = &self.playback.timeline else {
            return action;
        };
        let mut seek = show_lane(ui, "Bag", &timeline.total, &[], timeline, cursor_ns, false).seek;
        if let Some(topic) = selected.map(|index| &topics[index])
            && let Some(lane) = timeline.lanes.get(&topic.name)
        {
            let (histogram, gaps) = (&lane.histogram, &lane.gaps);
            let response = show_lane(ui, &topic.name, histogram, gaps, timeline, cursor_ns, true);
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
                        let (histogram, gaps) = timeline
                            .lanes
                            .get(&topic.name)
                            .map_or((&empty, &[][..]), |lane| (&lane.histogram, &lane.gaps));
                        let response = show_lane(
                            ui,
                            &topic.name,
                            histogram,
                            gaps,
                            timeline,
                            cursor_ns,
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
            self.playback.seek(time_ns);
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
    gaps: &[Problem],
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

    let to_x = |time_ns| track.left() + track.width() * timeline.position(time_ns) as f32;
    let to_gap_range = |gap: &Problem| {
        let (start_ns, end_ns) = gap.silent_range()?;
        let left = to_x(start_ns).min(track.right() - MIN_GAP_WIDTH);
        Some((left, to_x(end_ns).max(left + MIN_GAP_WIDTH)))
    };
    let gap_color = ui.visuals().error_fg_color;
    let mut drawn = track.left();
    for (left, right) in gaps.iter().filter_map(to_gap_range) {
        // gaps can overlap each other in long bags, because short ones are widened
        let left = left.max(drawn);
        if left < right {
            let mark = Rect::from_min_max(pos2(left, track.top()), pos2(right, track.bottom()));
            // short ones are drawn over bars, so that they need a strong color
            let opacity = if right - left > MIN_GAP_WIDTH {
                0.35
            } else {
                1.0
            };
            painter.rect_filled(mark, 0, gap_color.gamma_multiply(opacity));
            drawn = right;
        }
    }

    let duration = timeline.end_ns.saturating_sub(timeline.start_ns);
    let stroke = Stroke::new(2.0_f32, ui.visuals().strong_text_color());
    let x = to_x(cursor_ns);
    painter.vline(x, track.expand(2.0).y_range(), stroke);

    let response = ui
        .interact(track, id.with("track"), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let hovered_gap = response.hover_pos().and_then(|pos| {
        gaps.iter().find(|gap| {
            to_gap_range(gap).is_some_and(|(left, right)| (left..=right).contains(&pos.x))
        })
    });
    let response = match hovered_gap {
        Some(gap) => response.on_hover_text_at_pointer(gap.to_string()),
        None => response,
    };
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
