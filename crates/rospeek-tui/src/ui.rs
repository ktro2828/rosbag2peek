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
    series::MAX_SERIES,
};

use crate::{
    app::{App, Focus, Prompt, Status},
    list::ListCursor,
    messages::{MessageList, MessageRow, RowContent, ValueKind, ViewMode},
    plot::{PlotView, format_tick, sample, value_bounds},
    topics::{TopicList, TopicRow},
};

// colors of the terminal are used, so that they are readable in any theme
const ACCENT: Color = Color::Magenta;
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

const KEYS: [(&str, &str); 18] = [
    ("Tab", "Switch topics, messages and plots"),
    ("↑ ↓, j k", "Move the cursor"),
    ("PgUp PgDn", "Scroll by a screen"),
    ("g G, Home End", "Go to the top or the bottom"),
    ("Enter, Space", "Select a topic, open or close"),
    ("→ ←, l h", "Open, close or go to the outer"),
    ("n p", "Next or previous page of messages"),
    ("/", "Filter topics, or search fields"),
    ("Esc", "Clear the filter or the search"),
    ("v", "Switch tree, JSON and bytes"),
    ("y", "Copy the value or the message"),
    ("e", "Export messages as JSON or CSV"),
    ("a", "Plot the field at the cursor"),
    ("+ -, ← →", "Zoom or move the plot"),
    ("0, Esc", "Show the whole plot"),
    ("d", "Remove the selected field from the plot"),
    ("?", "Show this help"),
    ("q, Ctrl+C", "Quit"),
];

pub fn draw<B: Backend>(app: &mut App<B>, frame: &mut Frame) {
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(3),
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
        Some(messages) => draw_messages(messages, messages_focused, frame, right),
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
        draw_plot(&app.plot, app.focus == Focus::Plot, width, frame, plot);
    }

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

fn draw_messages(list: &mut MessageList, focused: bool, frame: &mut Frame, area: Rect) {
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
    let mut position = format!(
        " {mode} · {} - {} / {} ",
        format_count((request.offset + 1).min(total) as u64),
        format_count((request.offset + request.limit).min(total) as u64),
        format_count(total as u64),
    );
    if selection.is_loading() {
        position = format!(" Loading...{position}");
    }
    let block = to_block(title.into(), focused)
        .title_bottom(Line::from(format!(" {} ", selection.topic.type_name)).dim())
        .title_bottom(Line::from(position).right_aligned());

    let note = match selection.page.as_ref().map(|page| &page.messages) {
        Some(Err(e)) => Some(Span::raw(e.clone()).red()),
        Some(Ok(messages)) if messages.is_empty() => Some("No messages.".dim()),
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
fn draw_plot(view: &PlotView, focused: bool, width: u16, frame: &mut Frame, area: Rect) {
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
                Some(Ok(_)) => "".into(),
                Some(Err(e)) => format!(" {e}").red(),
            };
            let line = Line::from(vec![
                " ● ".fg(SERIES_COLORS[series.slot]),
                Span::raw(&series.key.path),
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
    let datasets = view
        .series
        .0
        .iter()
        .zip(&samples)
        .map(|(series, samples)| {
            Dataset::default()
                .marker(Marker::Braille)
                .graph_type(GraphType::Line)
                .style(Style::new().fg(SERIES_COLORS[series.slot]))
                .data(samples)
        })
        .collect();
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
            " ? help · Tab switch · Enter open · / search · n/p page · a plot · e export · q quit",
        )
        .dim(),
    };
    frame.render_widget(line, area);
}

fn draw_help(frame: &mut Frame) {
    let area = frame.area().centered(
        Constraint::Length(56),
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
