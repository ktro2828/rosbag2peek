use std::collections::BTreeMap;

use rospeek_core::Topic;

/// Namespace of topics.
#[derive(Debug, Default)]
pub struct TopicTree {
    pub namespaces: BTreeMap<String, TopicTree>,
    /// Pairs of the topic name without the namespace and the index of the topic.
    pub topics: Vec<(String, usize)>,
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

    /// Returns the number of topics including those in inner namespaces.
    pub fn count(&self) -> usize {
        self.topics.len() + self.namespaces.values().map(Self::count).sum::<usize>()
    }
}

/// Returns whether the name or the type of the topic includes the lowercase text.
pub fn matches_filter(topic: &Topic, filter: &str) -> bool {
    topic.name.to_lowercase().contains(filter) || topic.type_name.to_lowercase().contains(filter)
}

/// Puts the name before its namespace, since the end of a long label is truncated.
pub fn to_flat_label(name: &str) -> String {
    match name.rsplit_once('/') {
        Some((namespace, name)) if !namespace.is_empty() => format!("{name}  ({namespace})"),
        _ => name.to_string(),
    }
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

        assert_eq!(tree.count(), topics.len());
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
