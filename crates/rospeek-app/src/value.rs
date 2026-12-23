//! Helpers to show decoded messages as a tree.

use serde_json::Value;

use crate::format::format_count;

/// Maximum number of elements shown at once. Longer arrays are divided into ranges.
pub const MAX_ELEMENTS: usize = 100;
/// Maximum number of elements of the array shown in a line.
const MAX_PREVIEW: usize = 4;

/// Returns whether the path or any of its descendants includes the query.
pub fn matches(value: &Value, path: &str, query: &str) -> bool {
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

/// Returns whether the value has children.
pub fn is_container(value: &Value) -> bool {
    value.is_object() || value.is_array()
}

/// Returns the path to the field of an object.
pub fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

/// Returns the value at the path, such as `pose.position.x` or `status[0].level`.
pub fn get<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return Some(value);
    }
    let pointer = path.replace(['.', '['], "/").replace(']', "");
    value.pointer(&format!("/{pointer}"))
}

/// Returns the size of ranges to divide a long array into at most [`MAX_ELEMENTS`] ranges.
pub fn range_size(length: usize) -> usize {
    let mut size = MAX_ELEMENTS;
    while length.div_ceil(size) > MAX_ELEMENTS {
        size *= MAX_ELEMENTS;
    }
    size
}

/// Returns the text of a scalar. Strings are not quoted.
pub fn to_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        value => value.to_string(),
    }
}

/// Returns the summary of an object or an array.
pub fn to_preview(value: &Value) -> String {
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
    fn test_get() {
        let value = json!({"status": [{"level": 1}, {"level": 2}]});

        assert_eq!(get(&value, "status[1].level"), Some(&json!(2)));
        assert_eq!(get(&value, ""), Some(&value));
        assert_eq!(get(&value, "status[2]"), None);
    }

    #[test]
    fn test_to_preview() {
        assert_eq!(to_preview(&json!({"x": 1, "y": 2})), "{x: 1, y: 2}");
        assert_eq!(to_preview(&json!({"x": {}})), "");
        assert_eq!(to_preview(&json!([1, 2])), "[1, 2]");
        assert_eq!(to_preview(&json!(vec![0; 1234])), "[1,234]");
    }

    #[test]
    fn test_range_size() {
        assert_eq!(range_size(101), 100);
        assert_eq!(range_size(10_000), 100);
        assert_eq!(range_size(10_001), 10_000);
    }
}
