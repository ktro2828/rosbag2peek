use std::{collections::HashMap, sync::Arc};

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

/// Decoded message with its text, both of which are expensive to make in every frame.
struct Decoded {
    value: Value,
    json: String,
}

/// State of the selected topic.
pub struct Selection {
    pub index: usize,
    pub topic: Topic,
    /// Requested page, which can be different from the shown one while loading.
    pub request: PageRequest,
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
            let path = show_messages(ui, page, messages, &mut selection.decoded, options);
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
            ("▶", "Next page (→)", offset < last, offset + limit),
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
    let query = options.query.trim().to_lowercase();

    if let Err(e) = &page.schemas
        && options.mode != ViewMode::Bytes
    {
        ui.colored_label(ui.visuals().warn_fg_color, format!("⚠ {e}"));
    }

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
                    let label = ui.selectable_label(
                        state.is_open(),
                        RichText::new(format!("#{index}  {}", format_time(message.timestamp)))
                            .monospace(),
                    );
                    ui.weak(format!("{} bytes", format_count(message.data.len() as u64)));
                    if state.is_open()
                        && options.mode != ViewMode::Bytes
                        && let Ok(decoded) = get_decoded(decoded, i, page, message)
                        && ui
                            .small_button("🗐")
                            .on_hover_text("Copy the message as JSON")
                            .clicked()
                    {
                        ui.ctx().copy_text(decoded.json.clone());
                    }
                    label.clicked()
                });
                if header.inner {
                    state.toggle(ui);
                }
                state.show_body_indented(&header.response, ui, |ui| {
                    if options.mode == ViewMode::Bytes {
                        show_code(ui, &dump_bytes(&message.data, MAX_BYTE_LINES));
                        return;
                    }
                    match get_decoded(decoded, i, page, message) {
                        Ok(decoded) if options.mode == ViewMode::Tree => {
                            plot = tree::show(ui, &decoded.value, &query).or(plot.take());
                        }
                        Ok(decoded) => show_code(ui, &decoded.json),
                        Err(e) => {
                            ui.colored_label(ui.visuals().error_fg_color, e.as_str());
                        }
                    }
                });
            }
        });
    plot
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
    let to_message = |e| format!("Failed to decode: {e:#}");

    let value = CdrDecoder::from_schemas(schemas)
        .reset(data)
        .decode(schemas.root())
        .map_err(to_message)?;
    let json = serde_json::to_string_pretty(&value).map_err(|e| to_message(e.into()))?;
    Ok(Decoded { value, json })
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
