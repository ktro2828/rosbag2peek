use std::{marker::PhantomData, path::PathBuf};

use egui::{
    Align, Align2, CentralPanel, Color32, Context, Frame, Id, Key, LayerId, Layout, Margin, Order,
    RichText, SidePanel, TextStyle, TextureHandle, TopBottomPanel, Ui,
};
use rfd::FileDialog;
use rospeek_core::{BagStats, Topic};

use crate::{
    backend::Backend,
    panels::{
        messages::{self, Selection, ViewMode},
        overview,
        topics::{self, TopicTree},
    },
    theme,
    worker::{Event, Worker},
};

const DEFAULT_PAGE_SIZE: usize = 100;

struct Bag {
    stats: BagStats,
    topics: Vec<Topic>,
    tree: TopicTree,
}

pub struct App<B: Backend + 'static> {
    worker: Option<Worker>,
    /// Bag being opened by the worker.
    opening: Option<PathBuf>,
    bag: Option<Bag>,
    selection: Option<Selection>,
    topic_filter: String,
    page_size: usize,
    view_mode: ViewMode,
    error: Option<String>,
    icon: Option<TextureHandle>,
    backend: PhantomData<B>,
}

impl<B: Backend + 'static> App<B> {
    pub fn new(ctx: &Context) -> Self {
        theme::apply(ctx);

        let icon = eframe::icon_data::from_png_bytes(crate::ICON)
            .ok()
            .map(|icon| {
                let size = [icon.width as usize, icon.height as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
                ctx.load_texture("icon", image, Default::default())
            });

        Self {
            worker: None,
            opening: None,
            bag: None,
            selection: None,
            topic_filter: String::new(),
            page_size: DEFAULT_PAGE_SIZE,
            view_mode: ViewMode::Json,
            error: None,
            icon,
            backend: PhantomData,
        }
    }

    /// Opens a bag file in the background. The current one is closed.
    pub fn open(&mut self, ctx: &Context, path: PathBuf) {
        self.worker = Some(Worker::open::<B>(ctx, path.clone()));
        self.opening = Some(path);
        self.bag = None;
        self.selection = None;
        self.topic_filter.clear();
        self.error = None;
    }

    fn open_dialog(&mut self, ctx: &Context) {
        if let Some(path) = FileDialog::new()
            .add_filter("ROS 2 bag", &["db3", "mcap"])
            .pick_file()
        {
            self.open(ctx, path);
        }
    }

    fn select_topic(&mut self, index: usize) {
        if let (Some(bag), Some(worker)) = (&self.bag, &self.worker) {
            let selection = Selection::new(index, bag.topics[index].clone(), self.page_size);
            worker.request(selection.request.clone());
            self.selection = Some(selection);
        }
    }

    fn request_page(&mut self, offset: usize, limit: usize) {
        if let (Some(selection), Some(worker)) = (&mut self.selection, &self.worker) {
            self.page_size = limit;
            selection.request.offset = offset;
            selection.request.limit = limit;
            worker.request(selection.request.clone());
        }
    }

    fn handle_events(&mut self) {
        while let Some(event) = self.worker.as_ref().and_then(Worker::poll) {
            match event {
                Event::Opened { stats, topics } => {
                    self.opening = None;
                    self.bag = Some(Bag {
                        stats,
                        tree: TopicTree::new(&topics),
                        topics,
                    });
                }
                Event::OpenFailed(e) => {
                    let path = self.opening.take().unwrap_or_default();
                    self.error = Some(format!("Failed to open {}: {e}", path.display()));
                }
                Event::Page(page) => {
                    // the latest page is shown even if it is not the requested one yet
                    if let Some(selection) = &mut self.selection
                        && selection.request.topic == page.request.topic
                    {
                        selection.page = Some(page);
                    }
                }
            }
        }
    }

    fn handle_inputs(&mut self, ctx: &Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        if let Some(path) = dropped {
            self.open(ctx, path);
        }

        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::O)) {
            self.open_dialog(ctx);
        }

        if !ctx.wants_keyboard_input()
            && let Some(selection) = &self.selection
        {
            let (offset, limit) = (selection.request.offset, selection.request.limit);
            if ctx.input(|i| i.key_pressed(Key::ArrowLeft)) && offset > 0 {
                self.request_page(offset.saturating_sub(limit), limit);
            } else if ctx.input(|i| i.key_pressed(Key::ArrowRight))
                && offset < selection.last_offset()
            {
                self.request_page(offset + limit, limit);
            }
        }
    }

    /// Shows the whole UI.
    pub fn ui(&mut self, ctx: &Context) {
        self.handle_events();
        self.handle_inputs(ctx);

        TopBottomPanel::top("top")
            .frame(Frame::side_top_panel(&ctx.style()).inner_margin(Margin::symmetric(10, 8)))
            .show(ctx, |ui| self.ui_top(ui));

        if let Some(bag) = &self.bag {
            let mut clicked = None;
            SidePanel::left("topics")
                .resizable(true)
                .default_width(320.0)
                .width_range(220.0..=600.0)
                .show(ctx, |ui| {
                    ui.add_space(6.0);
                    overview::show(ui, &bag.stats, &bag.topics);
                    ui.add_space(4.0);
                    clicked = topics::show(
                        ui,
                        &bag.topics,
                        &bag.tree,
                        &mut self.topic_filter,
                        self.selection.as_ref().map(|selection| selection.index),
                    );
                });
            if let Some(index) = clicked {
                self.select_topic(index);
            }
        }

        CentralPanel::default().show(ctx, |ui| self.ui_center(ui));

        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            show_drop_overlay(ctx);
        }
    }

    fn ui_top(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if let Some(icon) = &self.icon {
                ui.add(egui::Image::new(icon).fit_to_exact_size(egui::vec2(22.0, 22.0)));
            }
            ui.label(RichText::new("rospeek").strong().size(16.0));
            ui.separator();
            if ui
                .button("🗁 Open bag")
                .on_hover_text("Open a bag file (Ctrl+O)")
                .clicked()
            {
                self.open_dialog(ui.ctx());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                egui::widgets::global_theme_preference_switch(ui);
            });
        });

        if let Some(error) = self.error.clone() {
            ui.horizontal(|ui| {
                if ui.small_button("✖").on_hover_text("Dismiss").clicked() {
                    self.error = None;
                }
                ui.add(
                    egui::Label::new(RichText::new(error).color(ui.visuals().error_fg_color))
                        .wrap(),
                );
            });
        }
    }

    fn ui_center(&mut self, ui: &mut Ui) {
        if let Some(selection) = &self.selection {
            if let Some((offset, limit)) = messages::show(ui, selection, &mut self.view_mode) {
                self.request_page(offset, limit);
            }
        } else if self.bag.is_some() {
            ui.centered_and_justified(|ui| ui.weak("Select a topic on the left."));
        } else {
            self.ui_welcome(ui);
        }
    }

    fn ui_welcome(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() / 2.0 - 150.0).max(0.0));
            if let Some(icon) = &self.icon {
                ui.add(egui::Image::new(icon).fit_to_exact_size(egui::vec2(128.0, 128.0)));
            }
            ui.add_space(12.0);

            if let Some(path) = &self.opening {
                ui.spinner();
                ui.label(format!("Opening {}", path.display()));
                return;
            }
            ui.heading("Drop a bag file here");
            ui.weak(".mcap and .db3 are supported");
            ui.add_space(12.0);
            if ui.add(theme::primary_button("Open bag")).clicked() {
                self.open_dialog(ui.ctx());
            }
        });
    }
}

impl<B: Backend + 'static> eframe::App for App<B> {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.ui(ctx);
    }
}

/// Covers the window while a file is being dragged over it.
fn show_drop_overlay(ctx: &Context) {
    let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("drop_overlay")));
    let rect = ctx.screen_rect();
    painter.rect_filled(rect, 0, Color32::from_black_alpha(180));
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        "Drop to open",
        TextStyle::Heading.resolve(&ctx.style()),
        Color32::WHITE,
    );
}
