use egui::{
    Button, ComboBox, Key, RichText, ScrollArea, Spinner, TextEdit, Ui,
    collapsing_header::CollapsingState,
};
use rospeek_app::{
    backend::NO_STAMP,
    format::{dump_bytes, format_count, format_time},
    selection::{Decoded, DecodedMessages, Selection},
    worker::{Page, PageRequest, SeriesSource},
};
use rospeek_core::{ExportFormat, RawMessage};

use super::tree;

const PAGE_SIZES: [usize; 4] = [50, 100, 200, 500];
/// Maximum number of lines to show bytes.
const MAX_BYTE_LINES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Tree,
    Json,
    Bytes,
}

/// Settings to show messages, which are kept when the topic is changed.
pub struct ViewOptions {
    pub mode: ViewMode,
    /// Text to search for fields.
    pub query: String,
    /// Whether to show only the message at the cursor of the timeline.
    pub follow: bool,
    /// Whether the timeline is available.
    pub can_follow: bool,
    /// Input of the condition to jump to messages, which is cleared when the topic is changed.
    pub condition: String,
}

/// Operation requested by the user.
pub enum Action {
    LoadPage {
        offset: usize,
        limit: usize,
    },
    Export(ExportFormat),
    Plot(SeriesSource),
    /// Find messages that match the condition, or clear the current one if it is empty.
    Find(String),
    /// Jump to the next match if it is true, or the previous one.
    Jump(bool),
}

/// Shows messages and returns the requested operation.
///
/// # Arguments
/// * `current` - Timestamp and offset of the message at the cursor of the timeline.
pub fn show(
    ui: &mut Ui,
    selection: &mut Selection,
    options: &mut ViewOptions,
    current: Option<(u64, usize)>,
) -> Option<Action> {
    let topic = &selection.topic;
    ui.horizontal(|ui| {
        ui.add(egui::Label::new(RichText::new(&topic.name).heading().strong()).truncate());
    });
    ui.horizontal_wrapped(|ui| {
        ui.weak(&topic.type_name);
        ui.weak("·");
        ui.weak(format!("{} messages", format_count(topic.count)));
        ui.weak("·");
        ui.weak(&topic.serialization_format);
    });
    ui.add_space(4.0);

    let mut action = show_toolbar(ui, selection, options);
    action = action.or(show_condition(ui, selection, options, current));
    ui.separator();

    let Some(page) = &selection.page else {
        ui.centered_and_justified(|ui| ui.add(Spinner::new().size(32.0)));
        return action;
    };
    match &page.messages {
        Ok(messages) if messages.is_empty() => {
            ui.weak("No messages.");
        }
        Ok(messages) => {
            let index = selection.current_index();
            let is_before_first = selection.current.is_none();
            let decoded = &mut selection.decoded;
            let path = if options.follow {
                match index.map(|index| (index, &messages[index])) {
                    Some((index, message)) => {
                        show_current(ui, page, message, index, decoded, options)
                    }
                    None if is_before_first => {
                        ui.weak("No message has been recorded yet at this time.");
                        None
                    }
                    None => {
                        ui.weak("Loading the message...");
                        None
                    }
                }
            } else {
                show_messages(ui, page, messages, decoded, options)
            };
            action = action.or(path.map(|path| Action::Plot(SeriesSource::Field(path))));
        }
        Err(e) => {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
    }
    action
}

fn show_toolbar(ui: &mut Ui, selection: &Selection, options: &mut ViewOptions) -> Option<Action> {
    let PageRequest { offset, limit, .. } = selection.request;
    let total = selection.topic.count as usize;
    let last = selection.last_offset();
    let mut action = None;

    ui.horizontal_wrapped(|ui| {
        for (icon, hint, enabled, target) in [
            ("⏮", "First page", offset > 0, 0),
            (
                "◀",
                "Previous page (←)",
                offset > 0,
                offset.saturating_sub(limit),
            ),
            (
                "▶",
                "Next page (→)",
                offset < last,
                (offset + limit).min(last),
            ),
            ("⏭", "Last page", offset < last, last),
        ] {
            if ui
                .add_enabled(enabled, Button::new(icon))
                .on_hover_text(hint)
                .clicked()
            {
                action = Some(Action::LoadPage {
                    offset: target,
                    limit,
                });
            }
        }
        ui.label(format!(
            "{} - {} / {}",
            format_count((offset + 1).min(total) as u64),
            format_count((offset + limit).min(total) as u64),
            format_count(total as u64),
        ));

        ui.separator();
        let mut size = limit;
        ComboBox::from_id_salt("page_size")
            .selected_text(format!("{size} / page"))
            .show_ui(ui, |ui| {
                for option in PAGE_SIZES {
                    ui.selectable_value(&mut size, option, option.to_string());
                }
            });
        if size != limit {
            // keep the first message in the page
            action = Some(Action::LoadPage {
                offset: offset / size * size,
                limit: size,
            });
        }

        ui.separator();
        for (mode, label) in [
            (ViewMode::Tree, "Tree"),
            (ViewMode::Json, "JSON"),
            (ViewMode::Bytes, "Bytes"),
        ] {
            ui.selectable_value(&mut options.mode, mode, label);
        }
        ui.add_enabled_ui(options.can_follow, |ui| {
            ui.toggle_value(&mut options.follow, "Follow")
                .on_hover_text("Show only the message at the cursor of the timeline");
        });
        ui.add_enabled(
            options.mode == ViewMode::Tree,
            TextEdit::singleline(&mut options.query)
                .hint_text("🔍 Search fields")
                .desired_width(140.0),
        );

        ui.separator();
        let delay = ui
            .add_enabled(
                selection.is_stamped() != Some(false),
                Button::new("⏱ Delay"),
            )
            .on_hover_text("Plot the delay from stamps to when messages were recorded")
            .on_disabled_hover_text(NO_STAMP);
        if delay.clicked() {
            action = Some(Action::Plot(SeriesSource::Delay));
        }
        ui.menu_button("💾 Export", |ui| {
            for (format, label) in [(ExportFormat::Json, "JSON"), (ExportFormat::Csv, "CSV")] {
                if ui.button(format!("All messages as {label}")).clicked() {
                    action = Some(Action::Export(format));
                    ui.close();
                }
            }
        });

        if selection.is_loading() {
            ui.spinner();
        }
    });
    action
}

/// Shows the condition to jump to messages.
fn show_condition(
    ui: &mut Ui,
    selection: &Selection,
    options: &mut ViewOptions,
    current: Option<(u64, usize)>,
) -> Option<Action> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(options.can_follow, |ui| {
            let input = ui
                .add(
                    TextEdit::singleline(&mut options.condition)
                        .hint_text("Jump to messages where, e.g. status.level >= 1")
                        .desired_width(300.0),
                )
                .on_hover_text("Press Enter to find messages that match the condition")
                .on_disabled_hover_text("The timeline is not available");
            if input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                action = Some(Action::Find(options.condition.clone()));
            }
        });

        let Some(matches) = &selection.matches else {
            return;
        };
        for (text, hint, forward) in [
            ("Previous match", "Shift+F3", false),
            ("Next match", "F3", true),
        ] {
            let enabled = matches.neighbor(current, forward).is_some();
            if ui
                .add_enabled(enabled, Button::new(text))
                .on_hover_text(hint)
                .clicked()
            {
                action = Some(Action::Jump(forward));
            }
        }
        match &matches.found {
            None => {
                ui.spinner();
            }
            Some(Err(e)) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            Some(Ok(_)) => {
                ui.label(matches.summary(current));
                // the input is edited, but Enter is not pressed yet
                if options.condition != matches.condition {
                    ui.weak(format!("of {}", matches.condition));
                }
            }
        }
    });
    action
}

/// Shows messages and returns the path of the field to plot.
fn show_messages(
    ui: &mut Ui,
    page: &Page,
    messages: &[RawMessage],
    decoded: &mut DecodedMessages,
    options: &ViewOptions,
) -> Option<String> {
    let mut plot = None;
    let PageRequest { topic, offset, .. } = &page.request;
    show_schema_error(ui, page, options);

    ScrollArea::vertical()
        .id_salt((topic, offset))
        .auto_shrink(false)
        .show(ui, |ui| {
            for (i, message) in messages.iter().enumerate() {
                let index = offset + i;
                let id = ui.make_persistent_id((topic, index));
                let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);

                let header = ui.horizontal(|ui| {
                    state.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
                    let label = ui.selectable_label(state.is_open(), to_title(index, message));
                    ui.weak(format!("{} bytes", format_count(message.data.len() as u64)));
                    if state.is_open() && options.mode != ViewMode::Bytes {
                        show_copy_button(ui, decoded.get(i, page, message));
                    }
                    label.clicked()
                });
                if header.inner {
                    state.toggle(ui);
                }
                state.show_body_indented(&header.response, ui, |ui| {
                    let path = show_body(ui, page, message, i, decoded, options);
                    plot = path.or(plot.take());
                });
            }
        });
    plot
}

/// Shows only the message at the cursor. IDs do not depend on the message, so that branches of the
/// tree are kept open during the playback.
fn show_current(
    ui: &mut Ui,
    page: &Page,
    message: &RawMessage,
    i: usize,
    decoded: &mut DecodedMessages,
    options: &ViewOptions,
) -> Option<String> {
    show_schema_error(ui, page, options);

    // others will not be shown again soon
    decoded.keep_only(i);

    ui.horizontal(|ui| {
        ui.strong(to_title(page.request.offset + i, message));
        ui.weak(format!("{} bytes", format_count(message.data.len() as u64)));
        if options.mode != ViewMode::Bytes {
            show_copy_button(ui, decoded.get(i, page, message));
        }
    });
    ScrollArea::vertical()
        .id_salt((&page.request.topic, "current"))
        .auto_shrink(false)
        .show(ui, |ui| show_body(ui, page, message, i, decoded, options))
        .inner
}

fn to_title(index: usize, message: &RawMessage) -> RichText {
    RichText::new(format!("#{index}  {}", format_time(message.timestamp))).monospace()
}

fn show_schema_error(ui: &mut Ui, page: &Page, options: &ViewOptions) {
    if let Err(e) = &page.schemas
        && options.mode != ViewMode::Bytes
    {
        ui.colored_label(ui.visuals().warn_fg_color, format!("⚠ {e}"));
    }
}

fn show_copy_button(ui: &mut Ui, decoded: &Result<Decoded, String>) {
    if let Ok(decoded) = decoded
        && ui
            .small_button("🗐")
            .on_hover_text("Copy the message as JSON")
            .clicked()
    {
        ui.ctx().copy_text(decoded.json().to_string());
    }
}

/// Shows the content of a message, and returns the path of the field to plot.
fn show_body(
    ui: &mut Ui,
    page: &Page,
    message: &RawMessage,
    index: usize,
    decoded: &mut DecodedMessages,
    options: &ViewOptions,
) -> Option<String> {
    if options.mode == ViewMode::Bytes {
        show_code(ui, &dump_bytes(&message.data, MAX_BYTE_LINES));
        return None;
    }
    match decoded.get(index, page, message) {
        Ok(decoded) if options.mode == ViewMode::Tree => {
            return tree::show(ui, &decoded.value, &options.query.trim().to_lowercase());
        }
        Ok(decoded) => show_code(ui, decoded.json()),
        Err(e) => {
            ui.colored_label(ui.visuals().error_fg_color, e.as_str());
        }
    }
    None
}

fn show_code(ui: &mut Ui, mut text: &str) {
    ui.add(
        TextEdit::multiline(&mut text)
            .code_editor()
            .desired_rows(1)
            .desired_width(f32::INFINITY),
    );
}
