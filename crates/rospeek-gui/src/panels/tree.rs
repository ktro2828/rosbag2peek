use egui::{Button, CollapsingHeader, Label, RichText, Sense, Ui};
use serde_json::Value;

use crate::theme::{format_count, value_color};

/// Maximum number of elements shown at once. Longer arrays are divided into ranges.
const MAX_ELEMENTS: usize = 100;
/// Maximum number of elements of the array shown in a line.
const MAX_PREVIEW: usize = 4;

/// Shows a decoded message as a tree.
///
/// # Arguments
/// * `value` - Decoded message.
/// * `query` - Lowercase text to filter fields by path, or empty to show all.
///
/// # Returns
/// The path of the numeric field to plot if the button is clicked.
pub fn show(ui: &mut Ui, value: &Value, query: &str) -> Option<String> {
    if !matches(value, "", query) {
        ui.weak("No fields match the search.");
        return None;
    }
    let mut plot = None;
    show_children(ui, value, "", query, &mut plot);
    plot
}

/// Returns whether the path or any of its descendants includes the query.
fn matches(value: &Value, path: &str, query: &str) -> bool {
    if query.is_empty() || path.to_lowercase().contains(query) {
        return true;
    }
    match value {
        Value::Object(object) => object
            .iter()
            .any(|(key, child)| matches(child, &join(path, key), query)),
        // indices of scalars are not worth searching, and such arrays can be huge like images
        Value::Array(array) => array
            .iter()
            .enumerate()
            .take_while(|(_, child)| is_container(child))
            .any(|(i, child)| matches(child, &format!("{path}[{i}]"), query)),
        _ => false,
    }
}

fn is_container(value: &Value) -> bool {
    value.is_object() || value.is_array()
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn show_children(ui: &mut Ui, value: &Value, path: &str, query: &str, plot: &mut Option<String>) {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                show_node(ui, key, child, &join(path, key), query, plot);
            }
        }
        Value::Array(array) => show_elements(ui, array, 0, path, query, plot),
        _ => {}
    }
}

/// Shows elements of an array, where `start` is the index of the first one.
fn show_elements(
    ui: &mut Ui,
    elements: &[Value],
    start: usize,
    path: &str,
    query: &str,
    plot: &mut Option<String>,
) {
    if elements.len() <= MAX_ELEMENTS {
        for (i, child) in elements.iter().enumerate() {
            let index = format!("[{}]", start + i);
            show_node(ui, &index, child, &format!("{path}{index}"), query, plot);
        }
        return;
    }

    // divide into at most `MAX_ELEMENTS` ranges
    let mut size = MAX_ELEMENTS;
    while elements.len().div_ceil(size) > MAX_ELEMENTS {
        size *= MAX_ELEMENTS;
    }
    let searching = !query.is_empty();
    for (i, range) in elements.chunks(size).enumerate() {
        let first = start + i * size;
        let matched = range
            .iter()
            .enumerate()
            .any(|(i, child)| matches(child, &format!("{path}[{}]", first + i), query));
        if !matched {
            continue;
        }
        CollapsingHeader::new(format!("[{first} .. {}]", first + range.len() - 1))
            .id_salt((path, first, size, searching))
            .default_open(searching)
            .show(ui, |ui| show_elements(ui, range, first, path, query, plot));
    }
}

fn show_node(
    ui: &mut Ui,
    key: &str,
    value: &Value,
    path: &str,
    query: &str,
    plot: &mut Option<String>,
) {
    if !matches(value, path, query) {
        return;
    }
    // show all descendants once the path matches
    let query = if path.to_lowercase().contains(query) {
        ""
    } else {
        query
    };

    if !is_container(value) {
        ui.horizontal(|ui| {
            // align with the text of collapsing headers
            ui.add_space(ui.spacing().indent);
            ui.label(key);
            let text = RichText::new(to_text(value))
                .monospace()
                .color(value_color(ui, value));
            let label = ui.add(Label::new(text).truncate().sense(Sense::click()));
            show_copy_menu(&label, value, path);
            if (value.is_number() || value.is_boolean())
                && ui
                    .add(Button::new(RichText::new("📈").weak()).small().frame(false))
                    .on_hover_text(format!("Plot {path}"))
                    .clicked()
            {
                *plot = Some(path.to_string());
            }
        });
        return;
    }

    // open branches while searching, without changing the state for the normal view
    let searching = !query.is_empty();
    let header = CollapsingHeader::new(format!("{key}  {}", to_preview(value)))
        .id_salt((path, searching))
        .default_open(searching)
        .show(ui, |ui| show_children(ui, value, path, query, plot))
        .header_response;
    show_copy_menu(&header, value, path);
}

fn show_copy_menu(response: &egui::Response, value: &Value, path: &str) {
    response.context_menu(|ui| {
        if ui.button("Copy value").clicked() {
            let text = if is_container(value) {
                serde_json::to_string_pretty(value).unwrap_or_default()
            } else {
                to_text(value)
            };
            ui.ctx().copy_text(text);
            ui.close();
        }
        if ui.button("Copy path").clicked() {
            ui.ctx().copy_text(path.to_string());
            ui.close();
        }
    });
}

/// Returns the text of a scalar. Strings are not quoted.
fn to_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        value => value.to_string(),
    }
}

/// Returns the summary of an object or an array.
fn to_preview(value: &Value) -> String {
    match value {
        Value::Object(object) => {
            let scalars = object.values().all(|child| !is_container(child));
            if !scalars || object.len() > MAX_PREVIEW {
                return String::new();
            }
            let fields: Vec<_> = object
                .iter()
                .map(|(key, child)| format!("{key}: {}", to_text(child)))
                .collect();
            format!("{{{}}}", fields.join(", "))
        }
        Value::Array(array) if array.len() <= MAX_PREVIEW && !array.iter().any(is_container) => {
            let elements: Vec<_> = array.iter().map(to_text).collect();
            format!("[{}]", elements.join(", "))
        }
        Value::Array(array) => format!("[{}]", format_count(array.len() as u64)),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_matches() {
        let value = json!({"pose": {"position": {"x": 1.0}}, "status": [{"name": "a"}]});

        assert!(matches(&value, "", ""));
        assert!(matches(&value, "", "position.x"));
        assert!(matches(&value, "", "status[0].name"));
        assert!(!matches(&value, "", "velocity"));
    }

    #[test]
    fn test_to_preview() {
        assert_eq!(to_preview(&json!({"x": 1, "y": 2})), "{x: 1, y: 2}");
        assert_eq!(to_preview(&json!({"x": {}})), "");
        assert_eq!(to_preview(&json!([1, 2])), "[1, 2]");
        assert_eq!(to_preview(&json!(vec![0; 1234])), "[1,234]");
    }
}
