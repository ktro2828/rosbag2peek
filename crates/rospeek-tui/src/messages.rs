use std::{collections::HashSet, ops::Range};

use rospeek_app::{
    format::{dump_bytes, format_count, format_time},
    selection::Selection,
    value::{self, MAX_ELEMENTS, is_container, join, matches, range_size, to_preview, to_text},
    worker::Page,
};
use serde_json::Value;

use crate::list::ListCursor;

/// Maximum number of lines to show bytes.
const MAX_BYTE_LINES: usize = 256;
/// Maximum number of characters of a value, since longer ones do not fit in the screen.
const MAX_VALUE_LENGTH: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Tree,
    Json,
    Bytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    Number,
    String,
    Bool,
    /// Summary of an object or an array.
    Preview,
}

#[derive(Debug)]
pub enum RowContent {
    Message {
        title: String,
        size: String,
    },
    Field {
        key: String,
        text: String,
        kind: ValueKind,
        path: String,
        /// Indices of elements if it is a part of a long array.
        range: Option<Range<usize>>,
        /// Identifier of the branch if it has children.
        branch: Option<String>,
    },
    Line(String),
    Error(String),
}

#[derive(Debug)]
pub struct MessageRow {
    /// Index of the message in the page.
    pub message: usize,
    pub depth: usize,
    pub open: bool,
    pub content: RowContent,
}

/// Key of [`MessageList::toggled`] for the message at the cursor of the timeline. It is common to
/// all messages, so that branches are kept during the playback.
const CURRENT: usize = usize::MAX;

/// List of messages of the selected topic, where opened ones are followed by their contents.
pub struct MessageList {
    pub selection: Selection,
    pub mode: ViewMode,
    /// Text to search for fields.
    pub query: String,
    /// Whether to show only the message at the cursor of the timeline.
    pub follow: bool,
    /// Offset of the message shown while following.
    current: Option<usize>,
    /// Offsets of opened messages.
    opened: HashSet<usize>,
    /// Branches opened or closed by the user, with the offset of the message and whether it was
    /// done while searching, where branches are open by default.
    toggled: HashSet<(usize, bool, String)>,
    pub rows: Vec<MessageRow>,
    pub cursor: ListCursor,
}

impl MessageList {
    pub fn new(selection: Selection, mode: ViewMode, query: String) -> Self {
        Self {
            selection,
            mode,
            query,
            follow: false,
            current: None,
            opened: HashSet::new(),
            toggled: HashSet::new(),
            rows: Vec::new(),
            cursor: ListCursor::default(),
        }
    }

    pub fn set_page(&mut self, page: Page) {
        self.selection.set_page(page);
        if !self.follow {
            self.cursor = ListCursor::default();
        }
        self.rebuild();
    }

    /// Updates rows if the message at the cursor of the timeline is followed and changed.
    pub fn update_follow(&mut self, follow: bool) {
        let current = self.selection.current;
        if follow {
            if !self.follow || self.current != current {
                self.follow = true;
                self.current = current;
                self.rebuild();
            }
        } else if self.follow {
            // go back to the list at the same message
            let message = self.rows.first().map_or(0, |row| row.message);
            self.follow = false;
            self.rebuild();
            self.cursor.index = self
                .rows
                .iter()
                .position(|row| row.message == message)
                .unwrap_or_default();
        }
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.rebuild_at_message();
    }

    pub fn set_mode(&mut self, mode: ViewMode) {
        self.mode = mode;
        self.rebuild_at_message();
    }

    pub fn step(&mut self, amount: isize) {
        self.cursor.step(amount, self.rows.len());
    }

    /// Opens or closes the row at the cursor.
    pub fn toggle(&mut self) {
        let Some(row) = self.rows.get(self.cursor.index) else {
            return;
        };
        let offset = if self.follow {
            CURRENT
        } else {
            self.offset() + row.message
        };
        match &row.content {
            // it is always open
            RowContent::Message { .. } if self.follow => return,
            RowContent::Message { .. } => {
                if !self.opened.remove(&offset) {
                    self.opened.insert(offset);
                }
            }
            RowContent::Field {
                branch: Some(branch),
                ..
            } => {
                // the same as `add_node`, which does not regard descendants of matches as searched
                let searching = self.is_searching(row);
                let key = (offset, searching, branch.clone());
                if !self.toggled.remove(&key) {
                    self.toggled.insert(key);
                }
            }
            _ => return,
        }
        self.rebuild();
    }

    /// Opens the row at the cursor.
    pub fn open(&mut self) {
        if self.current().is_some_and(|row| !row.open) {
            self.toggle();
        }
    }

    /// Closes the row at the cursor or moves to the outer one. Returns whether anything is done.
    pub fn leave(&mut self) -> bool {
        let Some(row) = self.current() else {
            return false;
        };
        let is_fixed = self.follow && matches!(row.content, RowContent::Message { .. });
        if row.open && !is_fixed {
            self.toggle();
            return true;
        }
        let depth = row.depth;
        let outer = self.rows[..self.cursor.index]
            .iter()
            .rposition(|row| row.depth < depth);
        if let Some(outer) = outer {
            self.cursor.index = outer;
        }
        outer.is_some()
    }

    /// Returns the text to copy, which is the value of the field or the whole message.
    pub fn copied_text(&mut self) -> Option<String> {
        let row = self.rows.get(self.cursor.index)?;
        let index = row.message;
        let (path, range) = match &row.content {
            RowContent::Field { path, range, .. } => (path.as_str(), range.clone()),
            _ => ("", None),
        };
        let page = self.selection.page.as_ref()?;
        let message = page.messages.as_ref().ok()?.get(index)?;
        if self.mode == ViewMode::Bytes {
            return Some(dump_bytes(&message.data, usize::MAX));
        }
        let decoded = self.selection.decoded.get(index, page, message);
        let value = value::get(&decoded.as_ref().ok()?.value, path)?;
        if let Some(elements) = range.and_then(|range| value.as_array()?.get(range)) {
            serde_json::to_string_pretty(elements).ok()
        } else if is_container(value) {
            serde_json::to_string_pretty(value).ok()
        } else {
            Some(to_text(value))
        }
    }

    /// Returns whether there is no message at the cursor of the timeline.
    pub fn is_before_first(&self) -> bool {
        self.follow && self.current.is_none()
    }

    /// Returns the path of the field at the cursor if it can be plotted.
    pub fn plotted_path(&self) -> Option<String> {
        match &self.current()?.content {
            RowContent::Field {
                kind: ValueKind::Number | ValueKind::Bool,
                path,
                ..
            } => Some(path.clone()),
            _ => None,
        }
    }

    fn current(&self) -> Option<&MessageRow> {
        self.rows.get(self.cursor.index)
    }

    /// Returns the offset of the shown page.
    fn offset(&self) -> usize {
        self.selection
            .page
            .as_ref()
            .map_or(0, |page| page.request.offset)
    }

    fn normalized_query(&self) -> String {
        self.query.trim().to_lowercase()
    }

    fn is_searching(&self, row: &MessageRow) -> bool {
        let query = self.normalized_query();
        match &row.content {
            RowContent::Field { path, .. } => !path.to_lowercase().contains(&query),
            _ => false,
        }
    }

    /// Makes rows again, and moves the cursor to the message where it was.
    fn rebuild_at_message(&mut self) {
        let message = self.current().map(|row| row.message);
        self.rebuild();
        self.cursor.index = self
            .rows
            .iter()
            .position(|row| Some(row.message) == message)
            .unwrap_or_default();
    }

    fn rebuild(&mut self) {
        self.rows.clear();
        let query = self.normalized_query();
        let Some(page) = &self.selection.page else {
            return;
        };
        let Ok(messages) = &page.messages else {
            return;
        };

        let shown = match (self.follow, self.current) {
            (false, _) => 0..messages.len(),
            (true, None) => 0..0,
            // the nearest one is shown while the page is loading
            (true, Some(current)) => {
                let index = current
                    .saturating_sub(page.request.offset)
                    .min(messages.len().saturating_sub(1));
                // others will not be shown again soon
                self.selection.decoded.keep_only(index);
                index..(index + 1).min(messages.len())
            }
        };
        for index in shown {
            let message = &messages[index];
            let offset = page.request.offset + index;
            let open = self.follow || self.opened.contains(&offset);
            self.rows.push(MessageRow {
                message: index,
                depth: 0,
                open,
                content: RowContent::Message {
                    title: format!("#{offset}  {}", format_time(message.timestamp)),
                    size: format!("{} bytes", format_count(message.data.len() as u64)),
                },
            });
            if !open {
                continue;
            }

            let to_row = |content| MessageRow {
                message: index,
                depth: 1,
                open: false,
                content,
            };
            let to_line = |line: &str| to_row(RowContent::Line(line.to_string()));
            if self.mode == ViewMode::Bytes {
                let text = dump_bytes(&message.data, MAX_BYTE_LINES);
                self.rows.extend(text.lines().map(to_line));
                continue;
            }
            match self.selection.decoded.get(index, page, message) {
                Ok(decoded) if self.mode == ViewMode::Json => {
                    self.rows.extend(decoded.json().lines().map(to_line));
                }
                Ok(decoded) if !matches(&decoded.value, "", &query) => {
                    let text = "No fields match the search.".to_string();
                    self.rows.push(to_row(RowContent::Line(text)));
                }
                Ok(decoded) => TreeBuilder {
                    rows: &mut self.rows,
                    message: index,
                    offset: if self.follow { CURRENT } else { offset },
                    toggled: &self.toggled,
                }
                .add_children(&decoded.value, "", 1, &query),
                Err(e) => self.rows.push(to_row(RowContent::Error(e.clone()))),
            }
        }
    }
}

/// Adds rows of a decoded message.
struct TreeBuilder<'a> {
    rows: &'a mut Vec<MessageRow>,
    message: usize,
    offset: usize,
    toggled: &'a HashSet<(usize, bool, String)>,
}

impl TreeBuilder<'_> {
    fn add_children(&mut self, value: &Value, path: &str, depth: usize, query: &str) {
        match value {
            Value::Object(object) => {
                for (key, child) in object {
                    self.add_node(key, child, &join(path, key), depth, query);
                }
            }
            Value::Array(array) => self.add_elements(array, 0, path, depth, query),
            _ => {}
        }
    }

    /// Adds elements of an array, where `start` is the index of the first one.
    fn add_elements(
        &mut self,
        elements: &[Value],
        start: usize,
        path: &str,
        depth: usize,
        query: &str,
    ) {
        if elements.len() <= MAX_ELEMENTS {
            for (i, child) in elements.iter().enumerate() {
                let index = format!("[{}]", start + i);
                self.add_node(&index, child, &format!("{path}{index}"), depth, query);
            }
            return;
        }

        let size = range_size(elements.len());
        for (i, range) in elements.chunks(size).enumerate() {
            let first = start + i * size;
            let matched = range
                .iter()
                .enumerate()
                .any(|(i, child)| matches(child, &format!("{path}[{}]", first + i), query));
            if !matched {
                continue;
            }
            let content = RowContent::Field {
                key: format!("[{first} .. {}]", first + range.len() - 1),
                text: String::new(),
                kind: ValueKind::Preview,
                path: path.to_string(),
                range: Some(first..first + range.len()),
                branch: Some(format!("{path}[{first}..{}]", first + range.len())),
            };
            if self.add_branch(content, depth, !query.is_empty()) {
                self.add_elements(range, first, path, depth + 1, query);
            }
        }
    }

    fn add_node(&mut self, key: &str, value: &Value, path: &str, depth: usize, query: &str) {
        if !matches(value, path, query) {
            return;
        }
        // show all descendants once the path matches
        let query = if path.to_lowercase().contains(query) {
            ""
        } else {
            query
        };

        if is_container(value) {
            let content = RowContent::Field {
                key: key.to_string(),
                text: to_preview(value),
                kind: ValueKind::Preview,
                path: path.to_string(),
                range: None,
                branch: Some(path.to_string()),
            };
            if self.add_branch(content, depth, !query.is_empty()) {
                self.add_children(value, path, depth + 1, query);
            }
            return;
        }
        let kind = match value {
            Value::Number(_) => ValueKind::Number,
            Value::String(_) => ValueKind::String,
            Value::Bool(_) => ValueKind::Bool,
            _ => ValueKind::Preview,
        };
        self.rows.push(MessageRow {
            message: self.message,
            depth,
            open: false,
            content: RowContent::Field {
                key: key.to_string(),
                text: to_text(value).chars().take(MAX_VALUE_LENGTH).collect(),
                kind,
                path: path.to_string(),
                range: None,
                branch: None,
            },
        });
    }

    /// Adds a row with children, and returns whether it is open.
    fn add_branch(&mut self, content: RowContent, depth: usize, searching: bool) -> bool {
        let RowContent::Field {
            branch: Some(branch),
            ..
        } = &content
        else {
            return false;
        };
        let key = (self.offset, searching, branch.clone());
        let open = searching != self.toggled.contains(&key);
        self.rows.push(MessageRow {
            message: self.message,
            depth,
            open,
            content,
        });
        open
    }
}
