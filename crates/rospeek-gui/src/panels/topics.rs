use egui::{Align, Layout, RichText, ScrollArea, TextEdit, Ui, collapsing_header::CollapsingState};
use rospeek_app::{
    format::format_count,
    topics::{TopicTree, matches_filter, to_flat_label},
};
use rospeek_core::Topic;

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
            if matches_filter(topic, &filter) {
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
            ui.weak(node.count().to_string());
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
