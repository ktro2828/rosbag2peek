use std::collections::HashSet;

use rospeek_app::topics::{TopicTree, matches_filter, to_flat_label};
use rospeek_core::Topic;

use crate::list::ListCursor;

pub enum TopicRow {
    Namespace {
        depth: usize,
        name: String,
        /// Full name to distinguish namespaces.
        path: String,
        count: usize,
        open: bool,
    },
    Topic {
        depth: usize,
        label: String,
        index: usize,
    },
}

impl TopicRow {
    fn depth(&self) -> usize {
        match self {
            Self::Namespace { depth, .. } | Self::Topic { depth, .. } => *depth,
        }
    }
}

/// List of topics, which is a tree of namespaces unless it is filtered.
pub struct TopicList {
    pub topics: Vec<Topic>,
    tree: TopicTree,
    opened: HashSet<String>,
    pub filter: String,
    pub rows: Vec<TopicRow>,
    pub cursor: ListCursor,
}

impl TopicList {
    pub fn new(topics: Vec<Topic>) -> Self {
        let mut list = Self {
            tree: TopicTree::new(&topics),
            topics,
            opened: HashSet::new(),
            filter: String::new(),
            rows: Vec::new(),
            cursor: ListCursor::default(),
        };
        list.rebuild();
        list
    }

    pub fn set_filter(&mut self, filter: String) {
        self.filter = filter;
        self.cursor = ListCursor::default();
        self.rebuild();
    }

    pub fn step(&mut self, amount: isize) {
        self.cursor.step(amount, self.rows.len());
    }

    /// Returns the topic at the cursor, which is the first one in the namespace if it is there.
    pub fn topic_at_cursor(&self) -> Option<usize> {
        match self.rows.get(self.cursor.index)? {
            TopicRow::Topic { index, .. } => Some(*index),
            TopicRow::Namespace { path, .. } => {
                let prefix = format!("{path}/");
                self.topics
                    .iter()
                    .position(|topic| topic.name.starts_with(&prefix))
            }
        }
    }

    /// Returns topics that match the filter, including those in closed namespaces.
    pub fn matched_topics(&self) -> Vec<usize> {
        let filter = self.filter.trim().to_lowercase();
        (0..self.topics.len())
            .filter(|index| matches_filter(&self.topics[*index], &filter))
            .collect()
    }

    /// Opens or closes the namespace at the cursor, or returns the index of the topic there.
    pub fn enter(&mut self) -> Option<usize> {
        match self.rows.get(self.cursor.index)? {
            TopicRow::Topic { index, .. } => Some(*index),
            TopicRow::Namespace { path, open, .. } => {
                let (path, open) = (path.clone(), *open);
                self.set_open(path, !open);
                None
            }
        }
    }

    /// Closes the namespace at the cursor, or moves to the outer one.
    pub fn leave(&mut self) {
        let Some(row) = self.rows.get(self.cursor.index) else {
            return;
        };
        if let TopicRow::Namespace {
            path, open: true, ..
        } = row
        {
            self.set_open(path.clone(), false);
            return;
        }
        let depth = row.depth();
        let outer = self.rows[..self.cursor.index]
            .iter()
            .rposition(|row| row.depth() < depth);
        if let Some(outer) = outer {
            self.cursor.index = outer;
        }
    }

    fn set_open(&mut self, path: String, open: bool) {
        if open {
            self.opened.insert(path);
        } else {
            self.opened.remove(&path);
        }
        self.rebuild();
    }

    fn rebuild(&mut self) {
        self.rows.clear();
        let filter = self.filter.trim().to_lowercase();
        if filter.is_empty() {
            add_rows(&mut self.rows, &self.tree, "", 0, &self.opened);
            return;
        }
        for (index, topic) in self.topics.iter().enumerate() {
            if matches_filter(topic, &filter) {
                self.rows.push(TopicRow::Topic {
                    depth: 0,
                    label: to_flat_label(&topic.name),
                    index,
                });
            }
        }
    }
}

fn add_rows(
    rows: &mut Vec<TopicRow>,
    tree: &TopicTree,
    path: &str,
    depth: usize,
    opened: &HashSet<String>,
) {
    for (name, node) in &tree.namespaces {
        let path = format!("{path}/{name}");
        let open = opened.contains(&path);
        rows.push(TopicRow::Namespace {
            depth,
            name: name.clone(),
            path: path.clone(),
            count: node.count(),
            open,
        });
        if open {
            add_rows(rows, node, &path, depth + 1, opened);
        }
    }
    for (label, index) in &tree.topics {
        rows.push(TopicRow::Topic {
            depth,
            label: label.clone(),
            index: *index,
        });
    }
}
