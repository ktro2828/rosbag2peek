use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    symbols::Marker,
    text::{Line, Span},
    widgets::{Axis, Block, BorderType, Chart, Clear, Dataset, GraphType, Paragraph, Wrap},
};
use rospeek_app::{
    backend::Backend,
    format::{format_count, format_duration, format_size, format_storage},
    health::Problem,
    series::{MAX_SERIES, to_relative_sec},
    timeline::{Histogram, Playback},
};

use crate::{
    app::{App, Focus, Prompt, Status},
    list::ListCursor,
    messages::{MessageList, MessageRow, RowContent, ValueKind, ViewMode},
    plot::{PlotView, format_tick, format_value, sample, value_at, value_bounds},
    topics::{TopicList, TopicRow},
};

// colors of the terminal are used, so that they are readable in any theme
const ACCENT: Color = Color::Magenta;
/// Maximum number of lanes when all topics are shown.
const MAX_LANES: usize = 8;
const SERIES_COLORS: [Color; MAX_SERIES] = [
    Color::Cyan,
    Color::Yellow,
    Color::Green,
    Color::Magenta,
    Color::Blue,
    Color::Red,
    Color::LightCyan,
    Color::LightYellow,
];

const KEYS: [(&str, &str); 22] = [
    ("Tab", "Switch topics, messages and plots"),
    ("↑ ↓, j k", "Move the cursor"),
    ("PgUp PgDn, g G", "Scroll, or go to the top or the bottom"),
    ("Enter", "Select a topic, open or close"),
    ("→ ←, l h", "Open, close or go to the outer"),
    ("n p", "Next or previous page of messages"),
    ("/, Esc", "Filter topics or search fields, clear it"),
    ("v", "Switch tree, JSON and bytes"),
    ("y", "Copy the value or the message"),
    ("e", "Export messages as JSON or CSV"),
    ("a", "Plot the field at the cursor"),
    ("D", "Plot the delay from stamps to the recorded time"),
    ("+ -, ← →, 0", "Zoom, move or fit the plot"),
    ("d", "Remove the selected one from the plot"),
    ("Space", "Play or pause"),
    (", . < >", "Seek by 1 or 10 seconds"),
    ("[ ]", "Previous or next message of the topic"),
    ("w, m M", "Input a condition, next or previous match"),
    ("s S", "Play faster or slower"),
    ("f", "Follow the timeline, or show the list"),
    ("t", "Show the timeline of all topics"),
    ("?, q", "Show this help, quit"),
];

pub fn draw<B: Backend>(app: &mut App<B>, frame: &mut Frame) {
    let lanes = to_lanes(app);
    let [header, body, timeline, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(3),
        Constraint::Length(1 + lanes.len() as u16),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    draw_header(app, frame, header);

    let plot_height = if app.plot.series.is_empty() {
        Constraint::Length(0)
    } else {
        Constraint::Percentage(45)
    };
    let [body, plot] = Layout::vertical([Constraint::Min(3), plot_height]).areas(body);

    let width = (body.width * 2 / 5).min(50);
    let [left, right] =
        Layout::horizontal([Constraint::Length(width), Constraint::Min(0)]).areas(body);
    let selected = app
        .messages
        .as_ref()
        .map(|messages| messages.selection.index);
    let topics_focused = app.focus == Focus::Topics;
    let messages_focused = app.focus == Focus::Messages;
    draw_topics(&mut app.topics, selected, topics_focused, frame, left);

    match &mut app.messages {
        Some(messages) => {
            let current = app.playback.current_message(&messages.selection.topic.name);
            draw_messages(messages, current, messages_focused, frame, right);
        }
        None => {
            let text = match (&app.open_error, &app.stats) {
                (Some(e), _) => Span::raw(e.as_str()).red(),
                (None, Some(_)) => "Select a topic with Enter.".dim(),
                (None, None) => "Opening the bag...".dim(),
            };
            let block = to_block(" Messages ".into(), false);
            let paragraph = Paragraph::new(text).wrap(Wrap { trim: false });
            frame.render_widget(paragraph.block(block), right);
        }
    }

    if !app.plot.series.is_empty() {
        let cursor = app.playback.cursor_ns().zip(app.stats.as_ref());
        let cursor = cursor.map(|(cursor, stats)| to_relative_sec(cursor, stats.start_ns));
        draw_plot(
            &app.plot,
            cursor,
            app.focus == Focus::Plot,
            width,
            frame,
            plot,
        );
    }
    draw_timeline(&app.playback, &app.topics, &lanes, width, frame, timeline);

    draw_footer(app, frame, footer);
    if app.show_help {
        draw_help(frame);
    }
}

fn draw_header<B: Backend>(app: &App<B>, frame: &mut Frame, area: Rect) {
    let name = app
        .path
        .file_name()
        .unwrap_or(app.path.as_os_str())
        .to_string_lossy();
    let mut lines = vec![Line::from(vec![
        " rospeek ".fg(ACCENT).bold(),
        Span::raw(name).bold(),
    ])];
    if let Some(stats) = &app.stats {
        let topics = &app.topics.topics;
        let messages = topics.iter().map(|topic| topic.count).sum();
        let text = [
            format_storage(&stats.storage_type).to_string(),
            format_size(stats.size_bytes),
            format_duration(stats.duration_sec),
            format!("{} topics", format_count(topics.len() as u64)),
            format!("{} messages", format_count(messages)),
            format!("{} UTC", stats.start_time),
        ]
        .join(" · ");
        lines.push(Line::from(format!(" {text}")).dim());
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_topics(
    list: &mut TopicList,
    selected: Option<usize>,
    focused: bool,
    frame: &mut Frame,
    area: Rect,
) {
    let mut title = vec![Span::raw(" Topics ")];
    if !list.filter.is_empty() {
        title.push(format!("/{} ", list.filter).yellow());
    }
    let block = to_block(title.into(), focused);
    if list.rows.is_empty() && !list.filter.is_empty() {
        let text = "No topics match the filter.".dim();
        frame.render_widget(Paragraph::new(text).block(block), area);
        return;
    }

    let (topics, rows) = (&list.topics, &list.rows);
    draw_rows(
        &mut list.cursor,
        rows.len(),
        focused,
        block,
        frame,
        area,
        |i| match &rows[i] {
            TopicRow::Namespace {
                depth,
                name,
                count,
                open,
                ..
            } => (
                Line::from(vec![
                    Span::raw("  ".repeat(*depth)),
                    to_marker(*open),
                    Span::raw(format!("{name}/")),
                ]),
                count.to_string(),
            ),
            TopicRow::Topic {
                depth,
                label,
                index,
            } => {
                let label = Span::raw(label.as_str());
                let label = if selected == Some(*index) {
                    label.fg(ACCENT).bold()
                } else {
                    label
                };
                (
                    Line::from(vec![Span::raw("  ".repeat(depth + 1)), label]),
                    format_count(topics[*index].count),
                )
            }
        },
    );
}

/// Draws messages, where `current` is the timestamp and the offset of the one at the cursor.
fn draw_messages(
    list: &mut MessageList,
    current: Option<(u64, usize)>,
    focused: bool,
    frame: &mut Frame,
    area: Rect,
) {
    let selection = &list.selection;
    let total = selection.topic.count as usize;
    let request = &selection.request;
    let mode = match list.mode {
        ViewMode::Tree => "Tree",
        ViewMode::Json => "JSON",
        ViewMode::Bytes => "Bytes",
    };
    let mut title = vec![Span::raw(format!(" {} ", selection.topic.name))];
    if !list.query.is_empty() {
        title.push(format!("/{} ", list.query).yellow());
    }
    if let Some(matches) = &selection.matches {
        let text = format!("({}) {} ", matches.summary(current), matches.condition);
        title.push(text.yellow());
    }
    let mut position = format!(
        " {mode} · {} - {} / {} ",
        format_count((request.offset + 1).min(total) as u64),
        format_count((request.offset + request.limit).min(total) as u64),
        format_count(total as u64),
    );
    if list.follow {
        position = format!(" Follow ·{position}");
    }
    if selection.is_loading() {
        position = format!(" Loading...{position}");
    }
    let block = to_block(title.into(), focused)
        .title_bottom(Line::from(format!(" {} ", selection.topic.type_name)).dim())
        .title_bottom(Line::from(position).right_aligned());

    let note = match selection.page.as_ref().map(|page| &page.messages) {
        Some(Err(e)) => Some(Span::raw(e.clone()).red()),
        Some(Ok(messages)) if messages.is_empty() => Some("No messages.".dim()),
        _ if list.is_jumping() => Some("Loading the message...".dim()),
        _ if list.is_before_first() => Some("No message has been recorded yet at this time.".dim()),
        _ => None,
    };
    if let Some(note) = note {
        let paragraph = Paragraph::new(note).wrap(Wrap { trim: false });
        frame.render_widget(paragraph.block(block), area);
        return;
    }

    let rows = &list.rows;
    draw_rows(
        &mut list.cursor,
        rows.len(),
        focused,
        block,
        frame,
        area,
        |i| to_message_line(&rows[i]),
    );
}

/// Returns the line and the text at the right end.
fn to_message_line(row: &MessageRow) -> (Line<'_>, String) {
    let indent = Span::raw("  ".repeat(row.depth));
    let line = match &row.content {
        RowContent::Message { title, size } => {
            let line = Line::from(vec![to_marker(row.open), Span::raw(title.as_str())]);
            return (line, size.clone());
        }
        RowContent::Field {
            key,
            text,
            kind,
            branch,
            ..
        } => {
            let marker = if branch.is_some() {
                to_marker(row.open)
            } else {
                Span::raw("  ")
            };
            let text = Span::raw(text.as_str());
            let text = match kind {
                ValueKind::Number => text.blue(),
                ValueKind::String => text.green(),
                ValueKind::Bool => text.yellow(),
                ValueKind::Preview => text.dim(),
            };
            vec![indent, marker, Span::raw(key.as_str()), "  ".into(), text]
        }
        RowContent::Line(text) => vec![indent, Span::raw(text.as_str())],
        RowContent::Error(text) => vec![indent, Span::raw(text.as_str()).red()],
    };
    (Line::from(line), String::new())
}

/// Draws visible rows, which consist of the line and the text at the right end.
fn draw_rows<'a>(
    cursor: &mut ListCursor,
    len: usize,
    focused: bool,
    block: Block,
    frame: &mut Frame,
    area: Rect,
    to_row: impl Fn(usize) -> (Line<'a>, String),
) {
    let inner = block.inner(area);
    frame.render_widget(block, area);

    for (y, index) in cursor.visible(inner.height as usize, len).enumerate() {
        let area = Rect {
            y: inner.y + y as u16,
            height: 1,
            ..inner
        };
        let (line, right) = to_row(index);
        // the text at the right end consists of ASCII characters
        let width = right.len() as u16;
        let [left_area, right_area] =
            Layout::horizontal([Constraint::Min(0), Constraint::Length(width)])
                .spacing(1)
                .areas(area);
        frame.render_widget(line, left_area);
        frame.render_widget(right.dim(), right_area);
        if index == cursor.index {
            let style = if focused {
                Style::new().add_modifier(Modifier::REVERSED)
            } else {
                Style::new().add_modifier(Modifier::UNDERLINED)
            };
            frame.buffer_mut().set_style(area, style);
        }
    }
}

/// Draws the list of series with the width at the left, and the chart of them.
fn draw_plot(
    view: &PlotView,
    cursor_sec: Option<f64>,
    focused: bool,
    width: u16,
    frame: &mut Frame,
    area: Rect,
) {
    let block = to_block(" Plot ".into(), focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [left, right] = Layout::horizontal([Constraint::Length(width), Constraint::Min(0)])
        .spacing(1)
        .areas(inner);

    let lines: Vec<_> = view
        .series
        .0
        .iter()
        .enumerate()
        .map(|(i, series)| {
            let state = match &series.points {
                None => " Loading...".dim(),
                Some(Ok(points)) if points.is_empty() => " No values".dim(),
                Some(Ok(points)) => cursor_sec
                    .and_then(|cursor| value_at(points, cursor))
                    .map_or("".into(), |value| {
                        format!("  {}", format_value(value)).bold()
                    }),
                Some(Err(e)) => format!(" {e}").red(),
            };
            let line = Line::from(vec![
                " ● ".fg(SERIES_COLORS[series.slot]),
                Span::raw(series.key.source.to_string()),
                state,
                format!("  {}", series.key.topic).dim(),
            ]);
            if focused && i == view.index {
                line.reversed()
            } else {
                line
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), left);

    let range = view.range();
    let samples: Vec<_> = view
        .series
        .0
        .iter()
        .map(|series| match &series.points {
            // a character of braille has 2 columns of dots
            Some(Ok(points)) => sample(points, range, right.width as usize * 2),
            _ => Vec::new(),
        })
        .collect();
    let bounds = value_bounds(&samples, range);
    let cursor_line: Vec<_> = cursor_sec
        .filter(|cursor| (range[0]..=range[1]).contains(cursor))
        .map(|cursor| bounds.map(|value| (cursor, value)))
        .into_iter()
        .flatten()
        .collect();
    let to_dataset = |points, style| {
        Dataset::default()
            .marker(Marker::Braille)
            .graph_type(GraphType::Line)
            .style(style)
            .data(points)
    };
    // lines are drawn over the cursor
    let mut datasets = vec![to_dataset(&cursor_line, Style::new().fg(Color::DarkGray))];
    datasets.extend(
        view.series.0.iter().zip(&samples).map(|(series, samples)| {
            to_dataset(samples, Style::new().fg(SERIES_COLORS[series.slot]))
        }),
    );
    let to_axis = |[start, end]: [f64; 2], unit: &str| {
        let labels = [start, (start + end) / 2.0, end]
            .map(|value| format!("{}{unit}", format_tick(value, end - start)));
        Axis::default()
            .bounds([start, end])
            .labels(labels)
            .style(Style::new().dim())
    };
    let chart = Chart::new(datasets)
        .x_axis(to_axis(range, " s"))
        .y_axis(to_axis(bounds, ""));
    frame.render_widget(chart, right);
}

/// Lane of the timeline, which is the index of the topic or the whole bag.
type Lane = Option<usize>;

/// Returns lanes to show, which are the bag, the selected topic, and those near the cursor of the
/// list of topics if all of them are shown.
fn to_lanes<B: Backend>(app: &App<B>) -> Vec<Lane> {
    if app.playback.loaded().is_none() {
        return Vec::new();
    }
    let selected = app
        .messages
        .as_ref()
        .map(|messages| messages.selection.index);
    let mut lanes = vec![None];
    lanes.extend(selected.map(Some));
    if app.show_all_lanes {
        let topics = app.topics.matched_topics();
        let cursor = app.topics.topic_at_cursor();
        let position = topics
            .iter()
            .position(|topic| Some(*topic) == cursor)
            .unwrap_or_default();
        let start = position
            .saturating_sub(MAX_LANES / 2)
            .min(topics.len().saturating_sub(MAX_LANES));
        lanes.extend(topics.into_iter().skip(start).take(MAX_LANES).map(Some));
    }
    lanes
}

fn draw_timeline(
    playback: &Playback,
    topics: &TopicList,
    lanes: &[Lane],
    width: u16,
    frame: &mut Frame,
    area: Rect,
) {
    let state = match &playback.timeline {
        None => vec![" Loading the timeline...".dim()],
        Some(Err(e)) => vec![format!(" {e}").red()],
        Some(Ok(timeline)) => {
            let to_sec = |ns: u64| (ns - timeline.start_ns) as f64 / 1e9;
            let cursor = playback.cursor_ns().unwrap_or(timeline.start_ns);
            let icon = if playback.playing { " ▶ " } else { " ⏸ " };
            let mut state = vec![
                icon.fg(ACCENT),
                format!("{:.3} / {:.3} s", to_sec(cursor), to_sec(timeline.end_ns)).bold(),
                format!("  ×{}  Space: play or pause", playback.speed).dim(),
            ];
            match timeline.gap_topic_count() {
                0 => {}
                1 => state.push("  Gaps in 1 topic".red()),
                count => state.push(format!("  Gaps in {count} topics").red()),
            }
            state
        }
    };
    let rows = area.rows().collect::<Vec<_>>();
    if let Some(row) = rows.first() {
        frame.render_widget(Line::from(state), *row);
    }
    let Some(timeline) = playback.loaded() else {
        return;
    };

    for (lane, row) in lanes.iter().zip(rows.iter().skip(1)) {
        let [label_area, track] =
            Layout::horizontal([Constraint::Length(width), Constraint::Min(0)])
                .spacing(1)
                .areas(*row);
        let (name, histogram, gaps) = match lane {
            None => ("Bag", Some(&timeline.total), &[][..]),
            Some(index) => {
                let name = topics.topics[*index].name.as_str();
                match timeline.lanes.get(name) {
                    Some(lane) => (name, Some(&lane.histogram), &lane.gaps[..]),
                    None => (name, None, &[][..]),
                }
            }
        };
        // the end of the name is more important than the namespace
        let hidden = name.chars().count().saturating_sub(width as usize);
        let label: String = name.chars().skip(hidden).collect();
        frame.render_widget(Line::from(label).dim().right_aligned(), label_area);

        let ratio = timeline.position(playback.cursor_ns().unwrap_or(timeline.start_ns));
        let cursor = (ratio * f64::from(track.width.saturating_sub(1))).round() as usize;
        let columns = histogram.map_or(Vec::new(), |histogram| {
            to_columns(histogram, track.width as usize)
        });
        let ranges = gaps
            .iter()
            .filter_map(Problem::silent_range)
            .map(|(start_ns, end_ns)| (timeline.position(start_ns), timeline.position(end_ns)));
        let is_gap = to_gap_columns(ranges, &columns);
        let track_line: Vec<_> = (0..track.width as usize)
            .map(|x| {
                let symbol = columns.get(x).copied().unwrap_or(" ");
                if x == cursor {
                    // keep the cursor visible on both blank and full columns
                    "┃".bold().reversed()
                } else if is_gap.get(x).copied().unwrap_or(false) {
                    if symbol == " " { "░" } else { symbol }.red()
                } else {
                    symbol.fg(ACCENT)
                }
            })
            .collect();
        frame.render_widget(Line::from(track_line), track);
    }
}

/// Returns bars of the histogram resized to the width.
fn to_columns(histogram: &Histogram, width: usize) -> Vec<&'static str> {
    const BARS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let len = histogram.bins.len();
    (0..width)
        .map(|x| {
            let start = x * len / width;
            let end = ((x + 1) * len / width).max(start + 1);
            let count = histogram.bins[start..end].iter().max().copied();
            // a single message is visible
            let level = u64::from(count.unwrap_or_default()) * 8;
            BARS[level.div_ceil(u64::from(histogram.max.max(1))) as usize]
        })
        .collect()
}

/// Returns whether to mark each column as a gap.
///
/// # Arguments
/// * `gaps` - Start and end of gaps from 0 to 1.
/// * `columns` - Bars returned by [`to_columns`].
fn to_gap_columns(gaps: impl Iterator<Item = (f64, f64)>, columns: &[&str]) -> Vec<bool> {
    let mut is_gap = vec![false; columns.len()];
    let Some(last) = columns.len().checked_sub(1) else {
        return is_gap;
    };
    let to_column = |position: f64| ((position * columns.len() as f64) as usize).min(last);
    for (start, end) in gaps {
        let (start, end) = (to_column(start), to_column(end));
        let mut is_marked = false;
        for x in (start..=end).filter(|x| columns[*x] == " ") {
            is_gap[x] = true;
            is_marked = true;
        }
        // all columns have messages if the gap is short
        if !is_marked {
            is_gap[(start + end) / 2] = true;
        }
    }
    is_gap
}

fn draw_footer<B: Backend>(app: &App<B>, frame: &mut Frame, area: Rect) {
    let line = match (&app.prompt, &app.status) {
        // errors on the prompt are more important than the input
        (
            Some(Prompt::Export {
                path,
                confirming: false,
            }),
            Some(Status::Error(e)),
        ) => Line::from(vec![format!(" {e}: ").red(), format!("{path}█").into()]),
        (Some(Prompt::Search { .. }), _) => {
            let label = match app.focus {
                Focus::Messages => " Search fields: ",
                _ => " Filter topics: ",
            };
            Line::from(vec![
                label.fg(ACCENT),
                format!("{}█", app.search_text()).into(),
            ])
        }
        (Some(Prompt::Condition(text)), _) => {
            let label = " Jump to messages where: ";
            // the end of the input is always visible
            let width = (area.width as usize).saturating_sub(label.len() + 1);
            let hidden = text.chars().count().saturating_sub(width);
            let shown: String = text.chars().skip(hidden).collect();
            let example = if text.is_empty() {
                " e.g. status.level >= 1"
            } else {
                ""
            };
            Line::from(vec![
                label.fg(ACCENT),
                format!("{shown}█").into(),
                example.dim(),
            ])
        }
        (Some(Prompt::Export { path, confirming }), _) => {
            let label = if *confirming {
                " Already exists. Press Enter again to overwrite: ".yellow()
            } else {
                " Export to (.json or .csv): ".fg(ACCENT)
            };
            Line::from(vec![label, format!("{path}█").into()])
        }
        (None, Some(Status::Error(text))) => Line::from(format!(" {text}")).red(),
        (None, Some(Status::Info(text))) => Line::from(format!(" {text}")).green(),
        (None, None) if app.exporting > 0 => Line::from(" Exporting...").green(),
        (None, None) => Line::from(
            " ? help · Tab switch · Enter open · / search · a plot · Space play · e export · q quit",
        )
        .dim(),
    };
    frame.render_widget(line, area);
}

fn draw_help(frame: &mut Frame) {
    let area = frame.area().centered(
        Constraint::Length(60),
        Constraint::Length(KEYS.len() as u16 + 2),
    );
    let lines: Vec<_> = KEYS
        .iter()
        .map(|(keys, description)| {
            Line::from(vec![
                format!(" {keys:<15}").fg(ACCENT),
                Span::raw(*description),
            ])
        })
        .collect();
    frame.render_widget(Clear, area);
    let block = to_block(" Keys ".into(), true);
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn to_block(title: Line<'_>, focused: bool) -> Block<'_> {
    let style = if focused {
        Style::new().fg(ACCENT)
    } else {
        Style::new().dim()
    };
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(style)
        .title(title)
}

fn to_marker(open: bool) -> Span<'static> {
    if open { "▾ " } else { "▸ " }.dim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_to_gap_columns() {
        let to_marks = |gaps: &[(f64, f64)], columns: &[&str]| -> String {
            let marks = to_gap_columns(gaps.iter().copied(), columns);
            marks.iter().map(|it| if *it { 'x' } else { '.' }).collect()
        };
        // only blank columns are marked, except for the gap too short to have one
        let columns = ["█", "█", " ", " ", "█", "█", "█", " "];
        assert_eq!(to_marks(&[(0.24, 0.51)], &columns), "..xx....");
        assert_eq!(to_marks(&[(0.64, 0.65)], &columns), ".....x..");
        assert_eq!(to_marks(&[(0.8, 1.0)], &columns), ".......x");
        assert_eq!(to_marks(&[], &columns), "........");
        assert_eq!(to_marks(&[(0.0, 1.0)], &[]), "");
    }
}
