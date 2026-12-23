use std::collections::BTreeMap;

use egui::{Align, Layout, RichText, ScrollArea, TextEdit, Ui, collapsing_header::CollapsingState};
use rospeek_core::Topic;

use crate::theme::format_count;

/// Namespace of topics.
#[derive(Debug, Default)]
pub struct TopicTree {
    namespaces: BTreeMap<String, TopicTree>,
    /// Pairs of the topic name without the namespace and the index of the topic.
    topics: Vec<(String, usize)>,
}

impl TopicTree {
    pub fn new(topics: &[Topic]) -> Self {
        let mut root = Self::default();
        for (index, topic) in topics.iter().enumerate() {
            let (namespace, name) = topic.name.rsplit_once('/').unwrap_or(("", &topic.name));
            let mut node = &mut root;
            for part in namespace.split('/').filter(|part| !part.is_empty()) {
                node = node.namespaces.entry(part.to_string()).or_default();
            }
            node.topics.push((name.to_string(), index));
        }
        root.compress();
        root
    }

    /// Merges namespaces that only have a namespace, such as `foo` and `bar` into `foo/bar`.
    fn compress(&mut self) {
        self.namespaces = std::mem::take(&mut self.namespaces)
            .into_iter()
            .map(|(mut name, mut node)| {
                node.compress();
                if node.topics.is_empty() && node.namespaces.len() == 1 {
                    let (child_name, child) = node.namespaces.pop_first().unwrap();
                    name = format!("{name}/{child_name}");
                    node = child;
                }
                (name, node)
            })
            .collect();
    }

    fn len(&self) -> usize {
        self.topics.len() + self.namespaces.values().map(Self::len).sum::<usize>()
    }
}

/// Shows topics and returns the index of the clicked one.
pub fn show(
    ui: &mut Ui,
    topics: &[Topic],
    tree: &TopicTree,
    filter: &mut String,
    selected: Option<usize>,
) -> Option<usize> {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_enabled(!filter.is_empty(), egui::Button::new("✖"))
                .on_hover_text("Clear the filter")
                .clicked()
            {
                filter.clear();
            }
            ui.add(
                TextEdit::singleline(filter)
                    .hint_text("🔍 Filter by topic or type")
                    .desired_width(f32::INFINITY),
            );
        });
    });

    let mut clicked = None;
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let filter = filter.trim().to_lowercase();
        if filter.is_empty() {
            show_tree(ui, topics, tree, selected, &mut clicked);
            return;
        }

        let mut matched = false;
        for (index, topic) in topics.iter().enumerate() {
            if topic.name.to_lowercase().contains(&filter)
                || topic.type_name.to_lowercase().contains(&filter)
            {
                matched = true;
                show_topic(
                    ui,
                    &to_flat_label(&topic.name),
                    topic,
                    selected == Some(index),
                )
                .then(|| clicked = Some(index));
            }
        }
        if !matched {
            ui.weak("No topics match the filter.");
        }
    });
    clicked
}

fn show_tree(
    ui: &mut Ui,
    topics: &[Topic],
    tree: &TopicTree,
    selected: Option<usize>,
    clicked: &mut Option<usize>,
) {
    for (name, node) in &tree.namespaces {
        let id = ui.make_persistent_id(("namespace", name));
        let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
        let header = ui.horizontal(|ui| {
            state.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
            let label = ui.selectable_label(false, format!("{name}/"));
            ui.weak(node.len().to_string());
            label.clicked()
        });
        if header.inner {
            state.toggle(ui);
        }
        state.show_body_indented(&header.response, ui, |ui| {
            show_tree(ui, topics, node, selected, clicked);
        });
    }
    for (name, index) in &tree.topics {
        if show_topic(ui, name, &topics[*index], selected == Some(*index)) {
            *clicked = Some(*index);
        }
    }
}

/// Puts the name before its namespace, since the end of a long label is truncated.
fn to_flat_label(name: &str) -> String {
    match name.rsplit_once('/') {
        Some((namespace, name)) if !namespace.is_empty() => format!("{name}  ({namespace})"),
        _ => name.to_string(),
    }
}

/// Shows a topic with the number of messages, and returns whether it is clicked.
fn show_topic(ui: &mut Ui, label: &str, topic: &Topic, selected: bool) -> bool {
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.label(RichText::new(format_count(topic.count)).weak().small());
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(egui::Button::selectable(selected, label).truncate())
                .on_hover_text(format!("{}\n{}", topic.name, topic.type_name))
                .clicked()
        })
        .inner
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topic(name: &str) -> Topic {
        Topic {
            id: 0,
            name: name.to_string(),
            type_name: String::new(),
            count: 0,
            serialization_format: String::new(),
            offered_qos_profiles: None,
        }
    }

    #[test]
    fn test_topic_tree() {
        let topics = ["/a/b/c/x", "/a/b/c/y", "/d", "/d/e", "/f/g", "/f/h/i"].map(topic);
        let tree = TopicTree::new(&topics);

        assert_eq!(tree.len(), topics.len());
        assert_eq!(tree.topics, [("d".to_string(), 2)]);
        assert_eq!(
            tree.namespaces.keys().collect::<Vec<_>>(),
            ["a/b/c", "d", "f"]
        );
        // namespaces with topics are not merged
        assert_eq!(tree.namespaces["f"].topics, [("g".to_string(), 4)]);
        assert!(tree.namespaces["f"].namespaces.contains_key("h"));
    }
}
