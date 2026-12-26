use std::{marker::PhantomData, path::PathBuf, sync::Arc};

use egui::{
    Align, Align2, CentralPanel, Color32, Context, Frame, Id, Key, LayerId, Layout, Margin, Modal,
    Order, RichText, SidePanel, TextStyle, TextureHandle, TopBottomPanel, Ui, ViewportCommand,
};
use rfd::FileDialog;
use rospeek_app::{
    backend::Backend,
    matches::Matches,
    selection::Selection,
    series::to_relative_sec,
    topics::TopicTree,
    worker::{Event, SeriesKey, SeriesSource, Worker},
};
use rospeek_core::{BagStats, ExportFormat, Topic};

use crate::{
    panels::{
        messages::{self, Action, ViewMode, ViewOptions},
        overview,
        plot::PlotPanel,
        timeline::{TimelineAction, TimelinePanel},
        topics,
    },
    theme,
};

const DEFAULT_PAGE_SIZE: usize = 100;

struct Bag {
    stats: BagStats,
    topics: Vec<Topic>,
    tree: TopicTree,
}

/// Result shown until it is dismissed.
enum Notice {
    Info(String),
    Error(String),
}

/// Whether the window can be closed during an export.
#[derive(Clone, Copy, PartialEq, Eq)]
enum QuitState {
    Running,
    /// The user is asked whether to quit.
    Confirming,
    Confirmed,
}

pub struct App<B: Backend + 'static> {
    worker: Option<Worker>,
    /// Bag being opened by the worker.
    opening: Option<PathBuf>,
    bag: Option<Bag>,
    selection: Option<Selection>,
    topic_filter: String,
    page_size: usize,
    view_options: ViewOptions,
    plot: PlotPanel,
    timeline: TimelinePanel,
    /// Number of running exports, including the ones of closed bags.
    exporting: usize,
    /// Workers of closed bags, which are kept to receive the results of exports.
    closed_workers: Vec<Worker>,
    quit: QuitState,
    notice: Option<Notice>,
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
            view_options: ViewOptions {
                mode: ViewMode::Tree,
                query: String::new(),
                follow: false,
                can_follow: false,
                condition: String::new(),
            },
            plot: PlotPanel::default(),
            timeline: TimelinePanel::default(),
            exporting: 0,
            closed_workers: Vec::new(),
            quit: QuitState::Running,
            notice: None,
            icon,
            backend: PhantomData,
        }
    }

    /// Opens a bag file or directory in the background. The current one is closed.
    pub fn open(&mut self, ctx: &Context, path: PathBuf) {
        if self.exporting > 0 {
            self.closed_workers.extend(self.worker.take());
        }
        let repaint = ctx.clone();
        self.worker = Some(Worker::open::<B>(
            path.clone(),
            Arc::new(move || repaint.request_repaint()),
        ));
        self.opening = Some(path);
        self.bag = None;
        self.selection = None;
        self.topic_filter.clear();
        self.plot = PlotPanel::default();
        self.timeline = TimelinePanel::default();
        self.view_options.follow = false;
        self.view_options.condition.clear();
        self.notice = None;
    }

    fn open_dialog(&mut self, ctx: &Context) {
        if let Some(path) = FileDialog::new()
            .add_filter("ROS 2 bag", &["db3", "mcap"])
            .pick_file()
        {
            self.open(ctx, path);
        }
    }

    fn open_directory_dialog(&mut self, ctx: &Context) {
        if let Some(path) = FileDialog::new().pick_folder() {
            self.open(ctx, path);
        }
    }

    fn select_topic(&mut self, index: usize) {
        // keep the state such as the condition
        if self.selection.as_ref().is_some_and(|it| it.index == index) {
            return;
        }
        if let (Some(bag), Some(worker)) = (&self.bag, &self.worker) {
            let mut selection = Selection::new(index, bag.topics[index].clone(), self.page_size);
            if self.view_options.follow
                && let Some(current) = self.timeline.playback.current_offset(&selection.topic.name)
            {
                selection.request.offset = current / self.page_size * self.page_size;
            }
            worker.request(selection.request.clone());
            self.selection = Some(selection);
            self.view_options.condition.clear();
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

    /// Shows the page as the list, instead of the message at the cursor.
    fn browse_page(&mut self, offset: usize, limit: usize) {
        self.view_options.follow = false;
        self.request_page(offset, limit);
    }

    /// Requests the page including the message at the cursor if it is followed.
    fn follow_cursor(&mut self) {
        self.view_options.can_follow = self.timeline.playback.cursor_ns().is_some();
        let Some(selection) = &mut self.selection else {
            return;
        };
        selection.set_current(&self.timeline.playback);
        if self.view_options.follow
            && let Some(offset) = selection.offset_to_follow()
        {
            let limit = selection.request.limit;
            self.request_page(offset, limit);
        }
    }

    /// Finds messages that match the condition, or clears the current one if it is empty.
    fn find(&mut self, condition: String) {
        let (Some(selection), Some(worker)) = (&mut self.selection, &self.worker) else {
            return;
        };
        if condition.trim().is_empty() {
            selection.matches = None;
            return;
        }
        selection.matches = Some(Matches::new(condition.clone()));
        worker.find::<B>(selection.topic.name.clone(), condition);
    }

    /// Jumps to the next or the previous match if it exists.
    fn jump(&mut self, forward: bool) {
        if let Some(selection) = &self.selection
            && selection.jump_to_neighbor(&mut self.timeline.playback, forward)
        {
            self.view_options.follow = true;
            self.follow_cursor();
        }
    }

    fn export_dialog(&mut self, format: ExportFormat) {
        let Some(selection) = &self.selection else {
            return;
        };
        if let Some(path) = FileDialog::new()
            .add_filter(format.extension(), &[format.extension()])
            .set_file_name(format.file_name(&selection.topic.name))
            .save_file()
        {
            self.export(format, path);
        }
    }

    /// Exports the selected topic to a file in the background.
    pub fn export(&mut self, format: ExportFormat, path: PathBuf) {
        let (Some(selection), Some(worker)) = (&self.selection, &self.worker) else {
            return;
        };
        worker.export::<B>(selection.topic.name.clone(), format, path);
        self.exporting += 1;
    }

    fn add_plot(&mut self, source: SeriesSource) {
        let (Some(selection), Some(worker)) = (&self.selection, &self.worker) else {
            return;
        };
        let key = SeriesKey {
            topic: selection.topic.name.clone(),
            source,
        };
        match self.plot.add(key.clone()) {
            Ok(true) => worker.load_series::<B>(key),
            Ok(false) => {}
            Err(e) => self.notice = Some(Notice::Error(e)),
        }
    }

    fn handle_events(&mut self) {
        while let Some(event) = self.worker.as_ref().and_then(Worker::poll) {
            match event {
                Event::Opened { stats, topics } => {
                    self.opening = None;
                    if let Some(worker) = &self.worker {
                        worker.load_timeline::<B>();
                    }
                    self.bag = Some(Bag {
                        stats,
                        tree: TopicTree::new(&topics),
                        topics,
                    });
                }
                Event::OpenFailed(e) => {
                    let path = self.opening.take().unwrap_or_default();
                    self.notice = Some(Notice::Error(format!(
                        "Failed to open {}: {e}",
                        path.display()
                    )));
                }
                Event::Page(page) => {
                    // the latest page is shown even if it is not the requested one yet
                    if let Some(selection) = &mut self.selection
                        && selection.request.topic == page.request.topic
                    {
                        selection.set_page(page);
                    }
                }
                Event::Series { key, values } => {
                    if let Some(bag) = &self.bag {
                        self.plot.set_values(&key, values, bag.stats.start_ns);
                    }
                }
                Event::Found {
                    topic,
                    condition,
                    messages,
                } => {
                    if let Some(selection) = &mut self.selection {
                        let playback = &mut self.timeline.playback;
                        // the error is shown next to the condition
                        let moved = selection.set_found(&topic, &condition, messages, playback);
                        self.view_options.follow |= moved.unwrap_or(false);
                    }
                }
                Event::Timeline(timeline) => self.timeline.playback.set_timeline(timeline),
                Event::Exported(result) => self.finish_export(result),
            }
        }

        let closed: Vec<_> = self
            .closed_workers
            .iter()
            .flat_map(|worker| std::iter::from_fn(|| worker.poll()))
            .collect();
        for event in closed {
            if let Event::Exported(result) = event {
                self.finish_export(result);
            }
        }
        if self.exporting == 0 {
            self.closed_workers.clear();
        }
    }

    fn finish_export(&mut self, result: Result<PathBuf, String>) {
        self.exporting -= 1;
        self.notice = Some(match result {
            Ok(path) => Notice::Info(format!("Exported to {}", path.display())),
            Err(e) => Notice::Error(format!("Failed to export: {e}")),
        });
    }

    /// Asks before closing the window if a file would be left incomplete.
    fn confirm_quit(&mut self, ctx: &Context) {
        if self.exporting == 0 {
            self.quit = QuitState::Running;
            return;
        }
        if self.quit != QuitState::Confirmed && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.quit = QuitState::Confirming;
        }
        if self.quit != QuitState::Confirming {
            return;
        }

        let modal = Modal::new(Id::new("confirm_quit")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading("Still exporting");
            ui.add_space(4.0);
            ui.label("The file will be left incomplete if you quit now.");
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Continue exporting").clicked() {
                    self.quit = QuitState::Running;
                }
                if ui.button("Quit anyway").clicked() {
                    self.quit = QuitState::Confirmed;
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            });
        });
        if modal.should_close() && self.quit == QuitState::Confirming {
            self.quit = QuitState::Running;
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

        let (jumped, forward) = ctx.input(|i| (i.key_pressed(Key::F3), !i.modifiers.shift));
        if jumped {
            self.jump(forward);
        }

        if !ctx.wants_keyboard_input()
            && let Some(selection) = &self.selection
        {
            let (offset, limit) = (selection.request.offset, selection.request.limit);
            if ctx.input(|i| i.key_pressed(Key::ArrowLeft)) && offset > 0 {
                self.browse_page(offset.saturating_sub(limit), limit);
            } else if ctx.input(|i| i.key_pressed(Key::ArrowRight))
                && offset < selection.last_offset()
            {
                self.browse_page((offset + limit).min(selection.last_offset()), limit);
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
            let selected = self.selection.as_ref().map(|selection| selection.index);
            let action = TopBottomPanel::bottom("timeline")
                .show(ctx, |ui| self.timeline.show(ui, &bag.topics, selected))
                .inner;
            match action {
                Some(TimelineAction::Follow) => self.view_options.follow = true,
                Some(TimelineAction::SelectTopic(index)) => self.select_topic(index),
                None => {}
            }
        }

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

        if let Some(bag) = &self.bag
            && !self.plot.is_empty()
        {
            let start_ns = bag.stats.start_ns;
            let cursor = self
                .timeline
                .playback
                .cursor_ns()
                .map(|ns| to_relative_sec(ns, start_ns));
            let clicked = TopBottomPanel::bottom("plot")
                .resizable(true)
                .default_height(240.0)
                .height_range(160.0..=ctx.screen_rect().height() * 0.7)
                .show(ctx, |ui| self.plot.show(ui, cursor))
                .inner;
            if let Some(sec) = clicked {
                self.timeline
                    .playback
                    .seek(start_ns + (sec.max(0.0) * 1e9) as u64);
                self.view_options.follow = self.timeline.playback.cursor_ns().is_some();
            }
        }
        self.follow_cursor();

        CentralPanel::default().show(ctx, |ui| self.ui_center(ui));

        self.confirm_quit(ctx);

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
            if ui
                .button("🗁 Open directory")
                .on_hover_text("Open a directory made by `ros2 bag record`")
                .clicked()
            {
                self.open_directory_dialog(ui.ctx());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                egui::widgets::global_theme_preference_switch(ui);
                if self.exporting > 0 {
                    ui.label("Exporting...");
                    ui.spinner();
                }
            });
        });

        let (text, color) = match &self.notice {
            Some(Notice::Info(text)) => (text.clone(), ui.visuals().text_color()),
            Some(Notice::Error(text)) => (text.clone(), ui.visuals().error_fg_color),
            None => return,
        };
        ui.horizontal(|ui| {
            if ui.small_button("✖").on_hover_text("Dismiss").clicked() {
                self.notice = None;
            }
            ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
        });
    }

    fn ui_center(&mut self, ui: &mut Ui) {
        if let Some(selection) = &mut self.selection {
            let playback = &self.timeline.playback;
            let current = playback.current_message(&selection.topic.name);
            match messages::show(ui, selection, &mut self.view_options, current) {
                Some(Action::LoadPage { offset, limit }) => self.browse_page(offset, limit),
                Some(Action::Export(format)) => self.export_dialog(format),
                Some(Action::Plot(source)) => self.add_plot(source),
                Some(Action::Find(condition)) => self.find(condition),
                Some(Action::Jump(forward)) => self.jump(forward),
                None => {}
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
            ui.heading("Drop a bag file or directory here");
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
