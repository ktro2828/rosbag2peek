use egui::{
    Button, ComboBox, RichText, ScrollArea, Spinner, TextEdit, Ui,
    collapsing_header::CollapsingState,
};
use rospeek_core::{CdrDecoder, RawMessage, Topic, ns_to_iso, try_decode_binary};

use crate::{
    theme::format_count,
    worker::{Page, PageRequest},
};

const PAGE_SIZES: [usize; 4] = [50, 100, 200, 500];
/// Maximum number of lines to show bytes.
const MAX_BYTE_LINES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Json,
    Bytes,
}

/// State of the selected topic.
pub struct Selection {
    pub index: usize,
    pub topic: Topic,
    /// Requested page, which can be different from the shown one while loading.
    pub request: PageRequest,
    pub page: Option<Page>,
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
        }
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

/// Shows messages and returns the requested offset and limit if they are changed.
pub fn show(
    ui: &mut Ui,
    selection: &Selection,
    view_mode: &mut ViewMode,
) -> Option<(usize, usize)> {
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

    let requested = show_toolbar(ui, selection, view_mode);
    ui.separator();

    let Some(page) = &selection.page else {
        ui.centered_and_justified(|ui| ui.add(Spinner::new().size(32.0)));
        return requested;
    };
    match &page.messages {
        Ok(messages) if messages.is_empty() => {
            ui.weak("No messages.");
        }
        Ok(messages) => show_messages(ui, page, messages, *view_mode),
        Err(e) => {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
    }
    requested
}

fn show_toolbar(
    ui: &mut Ui,
    selection: &Selection,
    view_mode: &mut ViewMode,
) -> Option<(usize, usize)> {
    let PageRequest { offset, limit, .. } = selection.request;
    let total = selection.topic.count as usize;
    let last = selection.last_offset();
    let mut requested = None;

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
                requested = Some((target, limit));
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
            requested = Some((offset / size * size, size));
        }

        ui.separator();
        ui.selectable_value(view_mode, ViewMode::Json, "JSON");
        ui.selectable_value(view_mode, ViewMode::Bytes, "Bytes");

        if selection.is_loading() {
            ui.spinner();
        }
    });
    requested
}

fn show_messages(ui: &mut Ui, page: &Page, messages: &[RawMessage], view_mode: ViewMode) {
    let PageRequest { topic, offset, .. } = &page.request;
    let mut decoder = page
        .schemas
        .as_ref()
        .map(|schemas| (CdrDecoder::from_schemas(schemas), schemas.root()));

    if let (Err(e), ViewMode::Json) = (&page.schemas, view_mode) {
        ui.colored_label(ui.visuals().warn_fg_color, format!("⚠ {e}"));
    }

    ScrollArea::vertical()
        .id_salt((topic, offset))
        .auto_shrink(false)
        .show(ui, |ui| {
            for (index, message) in messages.iter().enumerate() {
                let index = offset + index;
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
                    label.clicked()
                });
                if header.inner {
                    state.toggle(ui);
                }
                state.show_body_indented(&header.response, ui, |ui| {
                    let mut body = match (view_mode, &mut decoder) {
                        (ViewMode::Bytes, _) => dump_bytes(&message.data, MAX_BYTE_LINES),
                        (ViewMode::Json, Ok((decoder, schema))) => {
                            try_decode_binary(decoder, schema, &message.data)
                                .unwrap_or_else(|e| format!("Failed to decode: {e:#}"))
                        }
                        (ViewMode::Json, Err(e)) => e.to_string(),
                    };
                    ui.add(
                        TextEdit::multiline(&mut body)
                            .code_editor()
                            .interactive(false)
                            .desired_rows(1)
                            .desired_width(f32::INFINITY),
                    );
                });
            }
        });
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
