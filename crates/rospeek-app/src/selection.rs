use std::{cell::OnceCell, collections::HashMap, sync::Arc};

use rospeek_core::{CdrDecoder, RawMessage, SchemaSet, Topic};
use serde_json::Value;

use crate::worker::{Page, PageRequest};

/// Decoded message, which is expensive to make in every frame.
pub struct Decoded {
    pub value: Value,
    /// Text made when it is necessary for the first time.
    json: OnceCell<String>,
}

impl Decoded {
    pub fn json(&self) -> &str {
        self.json
            .get_or_init(|| serde_json::to_string_pretty(&self.value).unwrap_or_default())
    }
}

/// Messages of a page that have been shown, by the index in the page.
#[derive(Default)]
pub struct DecodedMessages(HashMap<usize, Result<Decoded, String>>);

impl DecodedMessages {
    /// Returns the decoded message, which is decoded only at the first time.
    pub fn get(
        &mut self,
        index: usize,
        page: &Page,
        message: &RawMessage,
    ) -> &Result<Decoded, String> {
        self.0
            .entry(index)
            .or_insert_with(|| decode(&page.schemas, &message.data))
    }

    /// Discards messages other than the one.
    pub fn keep_only(&mut self, index: usize) {
        self.0.retain(|i, _| *i == index);
    }
}

/// State of the selected topic.
pub struct Selection {
    pub index: usize,
    pub topic: Topic,
    /// Requested page, which can be different from the shown one while loading.
    pub request: PageRequest,
    /// Offset of the message at the cursor of the timeline.
    pub current: Option<usize>,
    pub page: Option<Page>,
    pub decoded: DecodedMessages,
}

impl Selection {
    pub fn new(index: usize, topic: Topic, limit: usize) -> Self {
        let request = PageRequest {
            topic: topic.name.clone(),
            type_name: topic.type_name.clone(),
            offset: 0,
            limit,
        };
        Self {
            index,
            topic,
            request,
            current: None,
            page: None,
            decoded: DecodedMessages::default(),
        }
    }

    pub fn set_page(&mut self, page: Page) {
        self.page = Some(page);
        self.decoded.0.clear();
    }

    /// Returns whether messages start with a stamp, or `None` while loading or if it is unknown.
    pub fn is_stamped(&self) -> Option<bool> {
        let schemas = self.page.as_ref()?.schemas.as_ref().ok()?;
        Some(schemas.is_stamped())
    }

    pub fn is_loading(&self) -> bool {
        self.page
            .as_ref()
            .is_none_or(|page| page.request != self.request)
    }

    /// Returns the offset of the page to request for the message at the cursor, or `None` if the
    /// requested page is enough.
    ///
    /// The next page is requested before the end of the page, because reading takes time and the
    /// playback should not wait for it.
    pub fn offset_to_follow(&self) -> Option<usize> {
        let current = self.current?;
        let PageRequest { offset, limit, .. } = self.request;
        let margin = limit / 4;

        let end = offset + limit;
        let near_end = current + margin >= end && end < self.topic.count as usize;
        (current < offset || current >= end || near_end).then(|| current / margin * margin)
    }

    /// Returns the offset of the last page.
    pub fn last_offset(&self) -> usize {
        (self.topic.count as usize).saturating_sub(1) / self.request.limit * self.request.limit
    }
}

fn decode(schemas: &Result<Arc<SchemaSet>, String>, data: &[u8]) -> Result<Decoded, String> {
    let schemas = schemas.as_ref().map_err(String::clone)?;
    let value = CdrDecoder::from_schemas(schemas)
        .reset(data)
        .decode(schemas.root())
        .map_err(|e| format!("Failed to decode: {e:#}"))?;
    Ok(Decoded {
        value,
        json: OnceCell::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_offset_to_follow() {
        let topic = Topic {
            id: 0,
            name: "/foo".to_string(),
            type_name: "foo_msgs/msg/Foo".to_string(),
            count: 230,
            serialization_format: "cdr".to_string(),
            offered_qos_profiles: None,
        };
        let mut selection = Selection::new(0, topic, 100);
        assert_eq!(selection.offset_to_follow(), None);

        // the next page includes the current message, and is requested before the end
        for (offset, current, expected) in [
            (0, 0, None),
            (0, 74, None),
            (0, 75, Some(75)),
            (75, 80, None),
            (0, 180, Some(175)),
            (100, 30, Some(25)),
            // there are no more messages
            (150, 229, None),
        ] {
            selection.request.offset = offset;
            selection.current = Some(current);
            assert_eq!(selection.offset_to_follow(), expected, "{offset} {current}");
        }
    }
}
