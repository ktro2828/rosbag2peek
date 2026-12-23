use crossbeam_channel as channel;
use egui::{RichText, collapsing_header::CollapsingState};
use rfd::FileDialog;
use rospeek_core::{
    CdrDecoder, MessageSchema, RawMessage, SchemaSet, Topic, ns_to_iso, try_decode_binary,
};
use std::{f32, path::PathBuf, sync::Arc};

use crate::backend::Backend;

#[derive(Debug)]
enum Command {
    LoadSchema {
        topic: String,
        type_name: String,
    },
    LoadTopic {
        name: String,
        offset: usize,
        limit: usize,
    },
}

#[derive(Debug)]
enum Event {
    Topics(Vec<Topic>),
    Schema {
        topic: String,
        schemas: Result<SchemaSet, String>,
    },
    Page {
        topic: String,
        offset: usize,
        msgs: Vec<RawMessage>,
    },
    Error(String),
}

#[derive(Debug, PartialEq, Eq)]
enum ViewMode {
    Auto,
    Bytes,
    Json,
}

pub struct App<B: Backend + 'static> {
    backend: Option<Arc<B>>,
    bag_path: Option<PathBuf>,
    topics: Vec<Topic>,
    topic_filter: String,
    current_schema: Option<Result<SchemaSet, String>>,
    current_topic: Option<String>,
    page_offset: usize,
    page_size: usize,
    page: Vec<RawMessage>,
    view_mode: ViewMode,
    // backend workers
    tx: channel::Sender<Command>,
    rx: channel::Receiver<Event>,
}

impl<B: Backend + 'static> App<B> {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let (txc, rxc) = channel::unbounded::<Command>();
        let (txe, rxe) = channel::unbounded::<Event>();

        // worker thread starts empty; will be (re)created when a bag is opened
        std::thread::spawn(move || {
            // idle loop; wait for commands until a real backend is provided after open
            while let Ok(_cmd) = rxc.recv() {
                let _ = txe.send(Event::Error("No bag opened".into()));
            }
        });

        Self {
            backend: None,
            bag_path: None,
            topics: Vec::new(),
            topic_filter: String::new(),
            current_schema: None,
            current_topic: None,
            page_offset: 0,
            page_size: 200,
            page: Vec::new(),
            view_mode: ViewMode::Auto,
            tx: txc,
            rx: rxe,
        }
    }

    /// Open a ROS 2 bag file.
    fn open(&mut self) {
        if let Some(path) = FileDialog::new()
            .add_filter("ROS 2 bag", &["db3", "mcap"])
            .pick_file()
        {
            match B::open(&path) {
                Ok(backend) => {
                    let backend = Arc::new(backend);
                    let topics = backend.topics().unwrap_or_default();

                    // Rebuild worker bound to this backend
                    let (txc, rxc) = channel::unbounded::<Command>();
                    let (txe, rxe) = channel::unbounded::<Event>();

                    // let worker bound to this backend
                    let bend = backend.clone();
                    let tmp_topics = topics.clone().into_iter().collect::<Vec<_>>();
                    std::thread::spawn(move || {
                        let _ = txe.send(Event::Topics(tmp_topics));
                        while let Ok(cmd) = rxc.recv() {
                            match cmd {
                                Command::LoadSchema { topic, type_name } => {
                                    let _ = txe.send(Event::Schema {
                                        topic,
                                        schemas: bend
                                            .schemas(&type_name)
                                            .map_err(|e| format!("{e:#}")),
                                    });
                                }
                                Command::LoadTopic {
                                    name,
                                    offset,
                                    limit,
                                } => match bend.read_messages(&name, None, limit, Some(offset)) {
                                    Ok(msgs) => {
                                        let _ = txe.send(Event::Page {
                                            topic: name,
                                            offset,
                                            msgs,
                                        });
                                    }
                                    Err(e) => {
                                        let _ = txe.send(Event::Error(e.to_string()));
                                    }
                                },
                            }
                        }
                    });

                    self.backend = Some(backend);
                    self.bag_path = Some(path);
                    self.topics = topics;
                    self.current_schema = None;
                    self.current_topic = None;
                    self.page_offset = 0;
                    self.page.clear();
                    self.tx = txc;
                    self.rx = rxe;
                }
                Err(e) => {
                    self.backend = None;
                    self.bag_path = None;
                    self.topics.clear();
                    self.current_schema = None;
                    self.current_topic = None;
                    self.page_offset = 0;
                    egui::PopupCloseBehavior::default();
                    eprintln!("Open failed: {e:?}")
                }
            }
        }
    }

    /// Performs UI operations related to topics.
    fn ui_topics(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Topic Filter");
            ui.text_edit_singleline(&mut self.topic_filter);
        });
        ui.separator();

        let filter = self.topic_filter.to_lowercase();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for topic in self.topics.iter() {
                if !filter.is_empty() && !topic.name.to_lowercase().contains(&filter) {
                    continue;
                }
                let select = Some(topic.name.clone()) == self.current_topic;
                if ui
                    .selectable_label(
                        select,
                        to_rich_text(&format!("{} [{}]", topic.name, &topic.type_name)),
                    )
                    .clicked()
                {
                    self.current_schema = None;
                    let _ = self.tx.send(Command::LoadSchema {
                        topic: topic.name.clone(),
                        type_name: topic.type_name.clone(),
                    });
                    self.current_topic = Some(topic.name.clone());
                    self.page_offset = 0;
                    self.page.clear();
                    let _ = self.tx.send(Command::LoadTopic {
                        name: topic.name.clone(),
                        offset: 0,
                        limit: self.page_size,
                    });
                }
            }
        });
    }

    fn ui_center(&mut self, ui: &mut egui::Ui) {
        ui.heading("Message Inspector");
        ui.separator();

        ui.horizontal(|ui| {
            egui::ComboBox::from_label("View Mode")
                .selected_text(match self.view_mode {
                    ViewMode::Auto => "Auto",
                    ViewMode::Bytes => "Bytes",
                    ViewMode::Json => "Json",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.view_mode, ViewMode::Auto, "Auto");
                    ui.selectable_value(&mut self.view_mode, ViewMode::Bytes, "Bytes");
                    ui.selectable_value(&mut self.view_mode, ViewMode::Json, "Json");
                });
        });

        if let (Some(topic), Some(schemas)) = (&self.current_topic, &self.current_schema) {
            ui.monospace(to_rich_text(&format!("Topic: {topic}")).strong());
            ui.add_space(4.0);
            egui::ScrollArea::vertical().show(ui, |ui| {
                let mut decoder = schemas
                    .as_ref()
                    .map(|schemas| (CdrDecoder::from_schemas(schemas), schemas.root()));
                for (idx, msg) in self.page.iter().enumerate() {
                    let id = ui.make_persistent_id(("msg_row", msg.topic_id, msg.timestamp, idx));
                    let header = CollapsingState::load_with_default_open(ui.ctx(), id, false)
                        .show_header(ui, |ui| {
                            ui.label(format!(
                                "[#{idx}] @{} ({} bytes)",
                                ns_to_iso(msg.timestamp),
                                msg.data.len()
                            ))
                        });

                    // display decoded message if the header is unindented
                    header.body_unindented(|ui| {
                        let mut body = self.display_message(&mut decoder, msg);
                        egui::TextEdit::multiline(&mut body)
                            .code_editor()
                            .interactive(false)
                            .desired_width(f32::INFINITY)
                            .show(ui);
                    });
                }
            });
        } else {
            ui.label("Select a topic on the left.");
        }
    }

    fn display_message<'a>(
        &self,
        decoder: &mut Result<(CdrDecoder<'a>, &MessageSchema), &String>,
        msg: &'a RawMessage,
    ) -> String {
        match (&self.view_mode, decoder) {
            (ViewMode::Bytes, _) => dump_bytes(&msg.data, 64),
            (_, Ok((decoder, schema))) => {
                try_decode_binary(decoder, schema, &msg.data).unwrap_or_else(|e| e.to_string())
            }
            (_, Err(e)) => format!("Failed to load schema: {e}"),
        }
    }

    /// Performs UI operations related to the timeline.
    fn ui_timeline(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("▶").clicked() { /* TODO(ktro2828): Implement timeline playback */ }
            if ui.button("⏸").clicked() { /* TODO(ktro2828): Implement timeline pause */ }
            if ui.button("⏹").clicked() { /* TODO(ktro2828): Implement timeline stop */ }
            if ui.button("⏭").clicked()
                && let Some(topic) = self.current_topic.clone()
            {
                let next_offset = self.page_offset + self.page_size;
                let _ = self.tx.send(Command::LoadTopic {
                    name: topic,
                    offset: next_offset,
                    limit: self.page_size,
                });
            }
            ui.add_space(8.0);
            ui.label(to_rich_text("Timeline"));
        });
    }
}

impl<B: Backend + 'static> eframe::App for App<B> {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::Topics(ts) => {
                    self.topics = ts;
                }
                Event::Schema { topic, schemas } => {
                    if Some(topic) == self.current_topic {
                        self.current_schema = Some(schemas);
                    }
                }
                Event::Page {
                    topic,
                    offset,
                    msgs,
                } => {
                    if Some(topic.clone()) == self.current_topic {
                        self.page_offset = offset;
                        self.page = msgs;
                    }
                }
                Event::Error(e) => {
                    egui::Window::new("Error").show(ctx, |ui| {
                        ui.label(format!("Error: {e}"));
                    });
                }
            }
        }

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Open bag...").clicked() {
                    self.open();
                }
                if let Some(p) = &self.bag_path {
                    ui.label(to_rich_text(&p.display().to_string()));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(to_rich_text("rospeek-gui"));
                });
            })
        });

        egui::SidePanel::left("left")
            .resizable(true)
            .default_width(280.0)
            .show(ctx, |ui| {
                self.ui_topics(ui);
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            self.ui_center(ui);
        });

        egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
            self.ui_timeline(ui);
        });
    }
}

/// Converts a string to rich text with a gray color.
fn to_rich_text(s: &str) -> egui::RichText {
    RichText::new(s).color(egui::Color32::from_gray(150))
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
