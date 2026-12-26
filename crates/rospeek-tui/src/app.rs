use std::{
    marker::PhantomData,
    path::{Path, PathBuf},
    time::Duration,
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use rospeek_app::{
    backend::{Backend, NO_STAMP},
    matches::Matches,
    selection::Selection,
    timeline::{Playback, SPEEDS},
    worker::{Event, Notify, SeriesKey, SeriesSource, Worker},
};
use rospeek_core::{BagStats, ExportFormat};

use crate::{
    messages::{MessageList, ViewMode},
    plot::PlotView,
    topics::TopicList,
    ui,
};

const PAGE_SIZE: usize = 100;
const NO_TIMELINE: &str = "The timeline is not available";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Focus {
    Topics,
    Messages,
    Plot,
}

/// Line to input a text at the bottom of the screen.
pub(crate) enum Prompt {
    /// Filter topics or search fields. It has the text before the input to cancel it.
    Search { previous: String },
    /// Condition of messages to jump to.
    Condition(String),
    /// Path to export messages to.
    Export {
        path: String,
        /// Whether the user has been asked to overwrite the file.
        confirming: bool,
    },
}

pub(crate) enum Status {
    Info(String),
    Error(String),
}

pub struct App<B: Backend + 'static> {
    worker: Worker,
    pub(crate) path: PathBuf,
    pub(crate) open_error: Option<String>,
    /// `None` until the bag is opened.
    pub(crate) stats: Option<BagStats>,
    pub(crate) topics: TopicList,
    pub(crate) messages: Option<MessageList>,
    pub(crate) plot: PlotView,
    pub(crate) playback: Playback,
    /// Whether to show only the message at the cursor of the timeline.
    follow: bool,
    /// Whether to show the timeline of all topics.
    pub(crate) show_all_lanes: bool,
    pub(crate) focus: Focus,
    pub(crate) prompt: Option<Prompt>,
    pub(crate) status: Option<Status>,
    pub(crate) show_help: bool,
    copied: Option<String>,
    /// Number of running exports.
    pub(crate) exporting: usize,
    /// Whether the user has been asked to quit while exporting.
    confirming_quit: bool,
    quit: bool,
    backend: PhantomData<B>,
}

impl<B: Backend + 'static> App<B> {
    /// Opens a bag file in the background. [`App::handle_events`] must be called when notified.
    pub fn open(path: PathBuf, notify: Notify) -> Self {
        Self {
            worker: Worker::open::<B>(path.clone(), notify),
            path,
            open_error: None,
            stats: None,
            topics: TopicList::new(Vec::new()),
            messages: None,
            plot: PlotView::default(),
            playback: Playback::default(),
            follow: false,
            show_all_lanes: false,
            focus: Focus::Topics,
            prompt: None,
            status: None,
            show_help: false,
            copied: None,
            exporting: 0,
            confirming_quit: false,
            quit: false,
            backend: PhantomData,
        }
    }

    pub fn should_quit(&self) -> bool {
        self.quit
    }

    /// Returns the text to set to the clipboard if the user has copied it.
    pub fn take_copied(&mut self) -> Option<String> {
        self.copied.take()
    }

    pub fn draw(&mut self, frame: &mut Frame) {
        ui::draw(self, frame);
    }

    pub fn is_playing(&self) -> bool {
        self.playback.playing
    }

    /// Advances the playback by the elapsed time.
    pub fn tick(&mut self, elapsed: Duration) {
        if self.playback.playing {
            self.playback.advance(elapsed.as_secs_f64());
            self.follow_cursor();
        }
    }

    /// Handles results of the worker.
    pub fn handle_events(&mut self) {
        self.receive_events();
        self.follow_cursor();
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        self.process_key(key);
        self.follow_cursor();
    }

    /// Shows the message at the cursor of the timeline, and requests the page including it.
    fn follow_cursor(&mut self) {
        let Some(messages) = &mut self.messages else {
            return;
        };
        let selection = &mut messages.selection;
        selection.set_current(&self.playback);
        if self.follow
            && let Some(offset) = selection.offset_to_follow()
        {
            selection.request.offset = offset;
            self.worker.request(selection.request.clone());
        }
        messages.update_follow(self.follow);
    }

    fn receive_events(&mut self) {
        while let Some(event) = self.worker.poll() {
            match event {
                Event::Opened { stats, topics } => {
                    self.stats = Some(stats);
                    // the user can input the filter while opening
                    let filter = std::mem::take(&mut self.topics.filter);
                    self.topics = TopicList::new(topics);
                    self.topics.set_filter(filter);
                    self.worker.load_timeline::<B>();
                }
                Event::OpenFailed(e) => {
                    self.open_error = Some(format!("Failed to open {}: {e}", self.path.display()));
                }
                Event::Page(page) => {
                    // the latest page is shown even if it is not the requested one yet
                    if let Some(messages) = &mut self.messages
                        && messages.selection.request.topic == page.request.topic
                    {
                        messages.set_page(page);
                    }
                }
                Event::Exported(result) => {
                    self.exporting -= 1;
                    self.status = Some(match result {
                        Ok(path) => Status::Info(format!("Exported to {}", path.display())),
                        Err(e) => Status::Error(format!("Failed to export: {e}")),
                    });
                }
                Event::Series { key, values } => {
                    if let Some(stats) = &self.stats {
                        self.plot
                            .series
                            .set_values(&key, values, stats.start_ns, |time, value| (time, value));
                    }
                }
                Event::Found {
                    topic,
                    condition,
                    messages,
                } => {
                    if let Some(list) = &mut self.messages {
                        let playback = &mut self.playback;
                        match list
                            .selection
                            .set_found(&topic, &condition, messages, playback)
                        {
                            Ok(moved) => self.follow |= moved,
                            // it would look like an error of the prompt, and is shown again by m
                            Err(_) if self.prompt.is_some() => {}
                            Err(e) => self.status = Some(Status::Error(e)),
                        }
                    }
                }
                Event::Timeline(timeline) => self.playback.set_timeline(timeline),
            }
        }
    }

    fn process_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.request_quit();
            return;
        }
        let confirming_quit = std::mem::take(&mut self.confirming_quit);
        if self.show_help {
            self.show_help = false;
            return;
        }
        if self.prompt.is_some() {
            self.handle_prompt_key(key);
            return;
        }

        self.status = None;
        match key.code {
            KeyCode::Char('q') => {
                self.confirming_quit = confirming_quit;
                self.request_quit();
            }
            KeyCode::Char('?') => self.show_help = true,
            KeyCode::Tab => self.move_focus(true),
            KeyCode::BackTab => self.move_focus(false),
            KeyCode::Up | KeyCode::Char('k') => self.step(-1),
            KeyCode::Down | KeyCode::Char('j') => self.step(1),
            KeyCode::PageUp => self.step(-self.page()),
            KeyCode::PageDown => self.step(self.page()),
            KeyCode::Home | KeyCode::Char('g') => self.step(isize::MIN),
            KeyCode::End | KeyCode::Char('G') => self.step(isize::MAX),
            KeyCode::Char('/') if self.focus != Focus::Plot => {
                self.prompt = Some(Prompt::Search {
                    previous: self.search_text().to_string(),
                });
            }
            KeyCode::Esc if self.focus != Focus::Plot => self.set_search_text(String::new()),
            KeyCode::Char('n') => self.move_page(true),
            KeyCode::Char('p') => self.move_page(false),
            KeyCode::Char('v') => self.switch_mode(),
            KeyCode::Char('e') => self.start_export(),
            KeyCode::Char('y') => self.copy(),
            KeyCode::Char(' ') => self.follow |= self.playback.toggle(),
            KeyCode::Char(',') => self.seek(|playback| playback.seek_by(-1.0)),
            KeyCode::Char('.') => self.seek(|playback| playback.seek_by(1.0)),
            KeyCode::Char('<') => self.seek(|playback| playback.seek_by(-10.0)),
            KeyCode::Char('>') => self.seek(|playback| playback.seek_by(10.0)),
            KeyCode::Char('[') => self.step_message(false),
            KeyCode::Char(']') => self.step_message(true),
            KeyCode::Char('w') => self.start_condition(),
            KeyCode::Char('m') => self.jump(true),
            KeyCode::Char('M') => self.jump(false),
            KeyCode::Char('s') => self.change_speed(1),
            KeyCode::Char('S') => self.change_speed(-1),
            KeyCode::Char('t') => self.show_all_lanes = !self.show_all_lanes,
            KeyCode::Char('f') if self.follow => self.follow = false,
            // only turns on following
            KeyCode::Char('f') => self.seek(|_| {}),
            _ => match self.focus {
                Focus::Topics => self.handle_topics_key(key.code),
                Focus::Messages => self.handle_messages_key(key.code),
                Focus::Plot => self.handle_plot_key(key.code),
            },
        }
    }

    /// Moves the cursor of the timeline, and follows it.
    fn seek(&mut self, seek: impl FnOnce(&mut Playback)) {
        if self.playback.loaded().is_some() {
            seek(&mut self.playback);
            self.follow = true;
        } else {
            self.show_error(NO_TIMELINE);
        }
    }

    fn show_error(&mut self, text: &str) {
        self.status = Some(Status::Error(text.to_string()));
    }

    fn start_condition(&mut self) {
        let Some(messages) = &self.messages else {
            return;
        };
        if self.playback.loaded().is_none() {
            self.show_error(NO_TIMELINE);
            return;
        }
        let matches = messages.selection.matches.as_ref();
        let text = matches.map_or(String::new(), |matches| matches.condition.clone());
        self.prompt = Some(Prompt::Condition(text));
    }

    /// Finds messages that match the condition, or clears the current one if it is empty.
    fn find(&mut self, condition: String) {
        let Some(messages) = &mut self.messages else {
            return;
        };
        let selection = &mut messages.selection;
        if condition.trim().is_empty() {
            selection.matches = None;
            return;
        }
        let topic = selection.topic.name.clone();
        selection.matches = Some(Matches::new(condition.clone()));
        self.worker.find::<B>(topic, condition);
    }

    /// Jumps to the next or the previous match.
    fn jump(&mut self, forward: bool) {
        let Some(messages) = &self.messages else {
            return;
        };
        let selection = &messages.selection;
        if selection.jump_to_neighbor(&mut self.playback, forward) {
            self.follow = true;
            return;
        }
        let text = match selection.matches.as_ref().map(|matches| &matches.found) {
            None => "Press w to input a condition first",
            Some(None) => "Still searching",
            Some(Some(Err(e))) => &e.clone(),
            Some(Some(Ok(_))) if forward => "No more matches after this",
            Some(Some(Ok(_))) => "No more matches before this",
        };
        self.show_error(text);
    }

    fn step_message(&mut self, forward: bool) {
        if let Some(messages) = &self.messages {
            let topic = messages.selection.topic.name.clone();
            self.seek(|playback| playback.step(&topic, forward));
        }
    }

    fn change_speed(&mut self, step: isize) {
        let index = SPEEDS
            .iter()
            .position(|speed| *speed == self.playback.speed)
            .unwrap_or_default();
        self.playback.speed = SPEEDS[index.saturating_add_signed(step).min(SPEEDS.len() - 1)];
    }

    fn move_focus(&mut self, forward: bool) {
        let mut focuses = vec![Focus::Topics];
        if self.messages.is_some() {
            focuses.push(Focus::Messages);
        }
        if !self.plot.series.is_empty() {
            focuses.push(Focus::Plot);
        }
        let current = focuses.iter().position(|focus| *focus == self.focus);
        let step = if forward { 1 } else { focuses.len() - 1 };
        self.focus = focuses[(current.unwrap_or_default() + step) % focuses.len()];
    }

    /// Quits, after confirming it if a file would be left incomplete.
    fn request_quit(&mut self) {
        if self.exporting > 0 && !self.confirming_quit {
            self.confirming_quit = true;
            self.prompt = None;
            let text = "Still exporting. Quit again to leave the file incomplete";
            self.status = Some(Status::Error(text.to_string()));
            return;
        }
        self.quit = true;
    }

    fn handle_topics_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                if let Some(index) = self.topics.enter() {
                    self.select_topic(index);
                }
            }
            KeyCode::Left | KeyCode::Char('h') => self.topics.leave(),
            _ => {}
        }
    }

    fn handle_messages_key(&mut self, code: KeyCode) {
        let Some(messages) = &mut self.messages else {
            return;
        };
        match code {
            KeyCode::Enter => messages.toggle(),
            KeyCode::Right | KeyCode::Char('l') => messages.open(),
            KeyCode::Left | KeyCode::Char('h') if !messages.leave() => self.focus = Focus::Topics,
            KeyCode::Char('a') => self.add_field_plot(),
            KeyCode::Char('D') => self.add_delay_plot(),
            _ => {}
        }
    }

    fn handle_plot_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Left | KeyCode::Char('h') => self.plot.pan(-0.25),
            KeyCode::Right | KeyCode::Char('l') => self.plot.pan(0.25),
            KeyCode::Char('+' | '=') => self.plot.zoom(0.5),
            KeyCode::Char('-') => self.plot.zoom(2.0),
            KeyCode::Char('0') | KeyCode::Esc => self.plot.fit(),
            KeyCode::Char('d') | KeyCode::Delete => {
                self.plot.remove();
                if self.plot.series.is_empty() {
                    self.plot.fit();
                    self.focus = Focus::Messages;
                }
            }
            _ => {}
        }
    }

    /// Plots the field at the cursor for all messages.
    fn add_field_plot(&mut self) {
        let Some(messages) = &self.messages else {
            return;
        };
        let Some(path) = messages.plotted_path() else {
            let text = "Move to a number or a boolean in the tree to plot it";
            self.status = Some(Status::Error(text.to_string()));
            return;
        };
        self.add_plot(SeriesSource::Field(path));
    }

    /// Plots the delay of all messages of the topic.
    fn add_delay_plot(&mut self) {
        let messages = self.messages.as_ref();
        if messages.and_then(|it| it.selection.is_stamped()) == Some(false) {
            self.status = Some(Status::Error(NO_STAMP.to_string()));
            return;
        }
        self.add_plot(SeriesSource::Delay);
    }

    fn add_plot(&mut self, source: SeriesSource) {
        let Some(messages) = &self.messages else {
            return;
        };
        let key = SeriesKey {
            topic: messages.selection.topic.name.clone(),
            source,
        };
        match self.plot.series.add(key.clone()) {
            Ok(true) => self.worker.load_series::<B>(key),
            Ok(false) => {}
            Err(e) => self.status = Some(Status::Error(e)),
        }
    }

    fn handle_prompt_key(&mut self, key: KeyEvent) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        match prompt {
            Prompt::Search { previous } => {
                let mut text = self.search_text().to_string();
                match key.code {
                    KeyCode::Enter => return,
                    KeyCode::Esc => {
                        self.set_search_text(previous);
                        return;
                    }
                    _ => {}
                }
                if edit(&mut text, key) {
                    self.set_search_text(text);
                }
                self.prompt = Some(Prompt::Search { previous });
            }
            Prompt::Condition(mut text) => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => self.find(text),
                _ => {
                    edit(&mut text, key);
                    self.prompt = Some(Prompt::Condition(text));
                }
            },
            Prompt::Export {
                mut path,
                confirming,
            } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => self.export(path, confirming),
                _ => {
                    // another path must be confirmed again
                    let edited = edit(&mut path, key);
                    if edited {
                        self.status = None;
                    }
                    let confirming = confirming && !edited;
                    self.prompt = Some(Prompt::Export { path, confirming });
                }
            },
        }
    }

    fn step(&mut self, amount: isize) {
        match (self.focus, &mut self.messages) {
            (Focus::Messages, Some(messages)) => messages.step(amount),
            (Focus::Plot, _) => self.plot.step(amount),
            _ => self.topics.step(amount),
        }
    }

    fn page(&self) -> isize {
        match (self.focus, &self.messages) {
            (Focus::Messages, Some(messages)) => messages.cursor.page(),
            _ => self.topics.cursor.page(),
        }
    }

    /// Returns the filter of topics or the text to search for fields, according to the focus.
    pub(crate) fn search_text(&self) -> &str {
        match (self.focus, &self.messages) {
            (Focus::Messages, Some(messages)) => &messages.query,
            _ => &self.topics.filter,
        }
    }

    fn set_search_text(&mut self, text: String) {
        if self.search_text() == text {
            return;
        }
        match (self.focus, &mut self.messages) {
            (Focus::Messages, Some(messages)) => messages.set_query(text),
            _ => self.topics.set_filter(text),
        }
    }

    fn select_topic(&mut self, index: usize) {
        self.focus = Focus::Messages;
        if self
            .messages
            .as_ref()
            .is_some_and(|messages| messages.selection.index == index)
        {
            return;
        }
        let mut selection = Selection::new(index, self.topics.topics[index].clone(), PAGE_SIZE);
        if self.follow
            && let Some(current) = self.playback.current_offset(&selection.topic.name)
        {
            selection.request.offset = current / PAGE_SIZE * PAGE_SIZE;
        }
        self.worker.request(selection.request.clone());

        let (mode, query) = self
            .messages
            .take()
            .map_or((ViewMode::Tree, String::new()), |messages| {
                (messages.mode, messages.query)
            });
        self.messages = Some(MessageList::new(selection, mode, query));
    }

    fn move_page(&mut self, forward: bool) {
        let Some(messages) = &mut self.messages else {
            return;
        };
        // show the page as the list
        self.follow = false;
        let last = messages.selection.last_offset();
        let request = &mut messages.selection.request;
        let offset = if forward {
            // the page requested to follow the timeline can be after the last offset
            (request.offset + request.limit).min(last.max(request.offset))
        } else {
            request.offset.saturating_sub(request.limit)
        };
        if offset != request.offset {
            request.offset = offset;
            self.worker.request(request.clone());
        }
    }

    fn switch_mode(&mut self) {
        if let Some(messages) = &mut self.messages {
            messages.set_mode(match messages.mode {
                ViewMode::Tree => ViewMode::Json,
                ViewMode::Json => ViewMode::Bytes,
                ViewMode::Bytes => ViewMode::Tree,
            });
        }
    }

    fn start_export(&mut self) {
        if let Some(messages) = &self.messages {
            self.prompt = Some(Prompt::Export {
                path: ExportFormat::Json.file_name(&messages.selection.topic.name),
                confirming: false,
            });
        }
    }

    /// Exports all messages of the topic, after confirming to overwrite the file if it exists.
    fn export(&mut self, path: String, confirmed: bool) {
        let Some(messages) = &self.messages else {
            return;
        };
        let destination = PathBuf::from(&path);
        let Some(format) = ExportFormat::from_path(&destination) else {
            let text = "The extension must be .json or .csv".to_string();
            self.status = Some(Status::Error(text));
            self.prompt = Some(Prompt::Export {
                path,
                confirming: false,
            });
            return;
        };
        if Path::new(&path).exists() && !confirmed {
            // the error of another export must not hide the confirmation
            self.status = None;
            self.prompt = Some(Prompt::Export {
                path,
                confirming: true,
            });
            return;
        }
        let topic = messages.selection.topic.name.clone();
        self.status = Some(Status::Info(format!("Exporting {topic}...")));
        self.worker.export::<B>(topic, format, destination);
        self.exporting += 1;
    }

    fn copy(&mut self) {
        if let Some(text) = self.messages.as_mut().and_then(MessageList::copied_text) {
            self.copied = Some(text);
            // terminals do not tell whether they support it
            let text = "Sent to the clipboard of the terminal, if it supports OSC 52";
            self.status = Some(Status::Info(text.to_string()));
        }
    }
}

/// Edits the text at the end, and returns whether it is changed.
fn edit(text: &mut String, key: KeyEvent) -> bool {
    // AltGr is reported as Ctrl+Alt on Windows
    let control =
        key.modifiers.contains(KeyModifiers::CONTROL) && !key.modifiers.contains(KeyModifiers::ALT);
    match key.code {
        KeyCode::Char('u') if control => {
            text.clear();
            true
        }
        KeyCode::Char(c) if !control => {
            text.push(c);
            true
        }
        KeyCode::Backspace => text.pop().is_some(),
        _ => false,
    }
}
