use std::{cell::OnceCell, collections::HashMap, sync::Arc};

use egui::{
    Button, ComboBox, RichText, ScrollArea, Spinner, TextEdit, Ui,
    collapsing_header::CollapsingState,
};
use rospeek_core::{CdrDecoder, ExportFormat, RawMessage, SchemaSet, Topic, ns_to_iso};
use serde_json::Value;

use super::tree;
use crate::{
    theme::format_count,
    worker::{Page, PageRequest},
};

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
}

/// Operation requested by the user.
pub enum Action {
    LoadPage {
        offset: usize,
        limit: usize,
    },
    Export(ExportFormat),
    /// Plot the field at the path.
    Plot(String),
}

/// Decoded message, which is expensive to make in every frame.
struct Decoded {
    value: Value,
    /// Text made when it is necessary for the first time.
    json: OnceCell<String>,
}

impl Decoded {
    fn json(&self) -> &str {
        self.json
            .get_or_init(|| serde_json::to_string_pretty(&self.value).unwrap_or_default())
    }
}

/// State of the selected topic.
pub struct Selection {
    pub index: usize,
    pub topic: Topic,
    /// Requested page, which can be different from the shown one while loading.
    pub request: PageRequest,
    /// Offset of the message at the cursor of the timeline.
    pub current: Option<usize>,
    page: Option<Page>,
    /// Messages of the page that have been shown, by the index in the page.
    decoded: HashMap<usize, Result<Decoded, String>>,
}

impl Selection {
    pub fn new(index: usize, topic: Topic, limit: usize) -> Self {
        let request = PageRequest {
            topic: topic.name.clone(),
            type_name: topic.type_name.clone(),
            offset: 0,
            limit,
        };
        Self {
            index,
            topic,
            request,
            current: None,
            page: None,
            decoded: HashMap::new(),
        }
    }

    pub fn set_page(&mut self, page: Page) {
        self.page = Some(page);
        self.decoded.clear();
    }

    pub fn is_loading(&self) -> bool {
        self.page
            .as_ref()
            .is_none_or(|page| page.request != self.request)
    }

    /// Returns the offset of the page to request for the message at the cursor, or `None` if the
    /// requested page is enough.
    ///
    /// The next page is requested before the end of the page, because reading takes time and the
    /// playback should not wait for it.
    pub fn offset_to_follow(&self) -> Option<usize> {
        let current = self.current?;
        let PageRequest { offset, limit, .. } = self.request;
        let margin = limit / 4;

        let end = offset + limit;
        let near_end = current + margin >= end && end < self.topic.count as usize;
        (current < offset || current >= end || near_end).then(|| current / margin * margin)
    }

    /// Returns the offset of the last page.
    pub fn last_offset(&self) -> usize {
        (self.topic.count as usize).saturating_sub(1) / self.request.limit * self.request.limit
    }
}

/// Shows messages and returns the requested operation.
pub fn show(ui: &mut Ui, selection: &mut Selection, options: &mut ViewOptions) -> Option<Action> {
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
            let decoded = &mut selection.decoded;
            let path = if options.follow {
                show_current(ui, page, messages, decoded, options, selection.current)
            } else {
                show_messages(ui, page, messages, decoded, options)
            };
            action = action.or(path.map(Action::Plot));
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

/// Shows messages and returns the path of the field to plot.
fn show_messages(
    ui: &mut Ui,
    page: &Page,
    messages: &[RawMessage],
    decoded: &mut HashMap<usize, Result<Decoded, String>>,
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
                        show_copy_button(ui, get_decoded(decoded, i, page, message));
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
    messages: &[RawMessage],
    decoded: &mut HashMap<usize, Result<Decoded, String>>,
    options: &ViewOptions,
    current: Option<usize>,
) -> Option<String> {
    let Some(current) = current else {
        ui.weak("No message has been recorded yet at this time.");
        return None;
    };
    show_schema_error(ui, page, options);

    // show the nearest one while the page is loading, instead of flickering
    let i = current
        .saturating_sub(page.request.offset)
        .min(messages.len() - 1);
    let message = &messages[i];
    // others will not be shown again soon
    decoded.retain(|index, _| *index == i);

    ui.horizontal(|ui| {
        ui.strong(to_title(page.request.offset + i, message));
        ui.weak(format!("{} bytes", format_count(message.data.len() as u64)));
        if options.mode != ViewMode::Bytes {
            show_copy_button(ui, get_decoded(decoded, i, page, message));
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
    decoded: &mut HashMap<usize, Result<Decoded, String>>,
    options: &ViewOptions,
) -> Option<String> {
    if options.mode == ViewMode::Bytes {
        show_code(ui, &dump_bytes(&message.data, MAX_BYTE_LINES));
        return None;
    }
    match get_decoded(decoded, index, page, message) {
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

/// Returns the decoded message, which is decoded only at the first time.
fn get_decoded<'a>(
    decoded: &'a mut HashMap<usize, Result<Decoded, String>>,
    index: usize,
    page: &Page,
    message: &RawMessage,
) -> &'a Result<Decoded, String> {
    decoded
        .entry(index)
        .or_insert_with(|| decode(&page.schemas, &message.data))
}

fn decode(schemas: &Result<Arc<SchemaSet>, String>, data: &[u8]) -> Result<Decoded, String> {
    let schemas = schemas.as_ref().map_err(String::clone)?;
    let value = CdrDecoder::from_schemas(schemas)
        .reset(data)
        .decode(schemas.root())
        .map_err(|e| format!("Failed to decode: {e:#}"))?;
    Ok(Decoded {
        value,
        json: OnceCell::new(),
    })
}

fn show_code(ui: &mut Ui, mut text: &str) {
    ui.add(
        TextEdit::multiline(&mut text)
            .code_editor()
            .desired_rows(1)
            .desired_width(f32::INFINITY),
    );
}

/// Formats nanoseconds since the Unix epoch in milliseconds.
fn format_time(ns: u64) -> String {
    format!("{}.{:03}", ns_to_iso(ns), ns / 1_000_000 % 1000)
}

/// Converts bytes to string representation.
fn dump_bytes(bytes: &[u8], max_line: usize) -> String {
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
    fn test_offset_to_follow() {
        let topic = Topic {
            id: 0,
            name: "/foo".to_string(),
            type_name: "foo_msgs/msg/Foo".to_string(),
            count: 230,
            serialization_format: "cdr".to_string(),
            offered_qos_profiles: None,
        };
        let mut selection = Selection::new(0, topic, 100);
        assert_eq!(selection.offset_to_follow(), None);

        // the next page includes the current message, and is requested before the end
        for (offset, current, expected) in [
            (0, 0, None),
            (0, 74, None),
            (0, 75, Some(75)),
            (75, 80, None),
            (0, 180, Some(175)),
            (100, 30, Some(25)),
            // there are no more messages
            (150, 229, None),
        ] {
            selection.request.offset = offset;
            selection.current = Some(current);
            assert_eq!(selection.offset_to_follow(), expected, "{offset} {current}");
        }
    }
}
