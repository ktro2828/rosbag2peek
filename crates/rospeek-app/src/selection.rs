use std::{cell::OnceCell, collections::HashMap, sync::Arc};

use rospeek_core::{CdrDecoder, RawMessage, SchemaSet, Topic};
use serde_json::Value;

use crate::{
    matches::Matches,
    timeline::Playback,
    worker::{Page, PageRequest},
};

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
    /// Whether the cursor has jumped to the message.
    is_jumped: bool,
    pub page: Option<Page>,
    pub decoded: DecodedMessages,
    /// Messages to jump to.
    pub matches: Option<Matches>,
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
            is_jumped: false,
            page: None,
            decoded: DecodedMessages::default(),
            matches: None,
        }
    }

    pub fn set_page(&mut self, page: Page) {
        self.page = Some(page);
        self.decoded.0.clear();
    }

    /// Updates the message at the cursor of the timeline.
    pub fn set_current(&mut self, playback: &Playback) {
        self.current = playback.current_offset(&self.topic.name);
        self.is_jumped = playback.is_jumped(&self.topic.name);
    }

    /// Returns the index in the page of the message at the cursor of the timeline.
    ///
    /// While the page including it is loading, the nearest one is returned to avoid flickering. It
    /// is `None` after a jump, because the nearest one could be mistaken for the match.
    pub fn current_index(&self) -> Option<usize> {
        let current = self.current?;
        let page = self.page.as_ref()?;
        let last = page.messages.as_ref().ok()?.len().checked_sub(1)?;
        let is_in_page = (page.request.offset..=page.request.offset + last).contains(&current);
        if !is_in_page && self.is_jumped && self.is_loading() {
            return None;
        }
        Some(current.saturating_sub(page.request.offset).min(last))
    }

    /// Sets messages found for the condition, and jumps to the nearest one. Results of the previous
    /// conditions are ignored.
    ///
    /// # Returns
    /// Whether the cursor of the playback is moved, or the error of the condition.
    pub fn set_found(
        &mut self,
        topic: &str,
        condition: &str,
        messages: Result<Vec<(u64, usize)>, String>,
        playback: &mut Playback,
    ) -> Result<bool, String> {
        let Some(matches) = self.matches.as_mut().filter(|matches| {
            self.topic.name == topic && matches.condition == condition && matches.found.is_none()
        }) else {
            return Ok(false);
        };
        let error = messages.as_ref().err().cloned();
        matches.found = Some(messages);
        match error {
            Some(error) => Err(error),
            None => Ok(self.jump(playback, Matches::nearest)),
        }
    }

    /// Jumps to the next or previous match, and returns whether it exists.
    pub fn jump_to_neighbor(&self, playback: &mut Playback, forward: bool) -> bool {
        self.jump(playback, |matches, current| {
            matches.neighbor(current, forward)
        })
    }

    fn jump(
        &self,
        playback: &mut Playback,
        choose: impl FnOnce(&Matches, Option<(u64, usize)>) -> Option<(u64, usize)>,
    ) -> bool {
        let topic = &self.topic.name;
        let target = self
            .matches
            .as_ref()
            .and_then(|matches| choose(matches, playback.current_message(topic)));
        target.is_some_and(|message| playback.jump(topic, message))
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
    use crate::timeline::Timeline;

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

    fn selection(name: &str) -> Selection {
        let topic = Topic {
            id: 0,
            name: name.to_string(),
            type_name: "foo_msgs/msg/Foo".to_string(),
            count: 4,
            serialization_format: "cdr".to_string(),
            offered_qos_profiles: None,
        };
        Selection::new(0, topic, 2)
    }

    fn playback() -> Playback {
        let timestamps = HashMap::from([("/foo".to_string(), vec![10, 20, 20, 30])]);
        let mut playback = Playback::default();
        playback.set_timeline(Ok(Timeline::new(timestamps, 10, 30)));
        playback
    }

    #[test]
    fn test_set_found() {
        let mut selection = selection("/foo");
        let mut playback = playback();
        let mut set = |selection: &mut Selection, topic, condition, messages| {
            let result = selection.set_found(topic, condition, messages, &mut playback);
            (result, playback.current_offset("/foo"))
        };
        let found = || Ok(vec![(20, 1), (30, 3)]);

        // results of other topics and conditions are ignored
        assert_eq!(
            set(&mut selection, "/foo", "a == 1", found()),
            (Ok(false), Some(0))
        );
        selection.matches = Some(Matches::new("a == 1".to_string()));
        for (topic, condition) in [("/bar", "a == 1"), ("/foo", "a == 2")] {
            let result = set(&mut selection, topic, condition, found());
            assert_eq!(result, (Ok(false), Some(0)));
        }
        // the third message has the same timestamp
        let result = set(&mut selection, "/foo", "a == 1", found());
        assert_eq!(result, (Ok(true), Some(1)));
        // the same condition can be submitted twice
        let result = set(&mut selection, "/foo", "a == 1", Ok(vec![(30, 3)]));
        assert_eq!(result, (Ok(false), Some(1)));

        selection.matches = Some(Matches::new("b == 1".to_string()));
        let result = set(&mut selection, "/foo", "b == 1", Err("error".to_string()));
        assert_eq!(result, (Err("error".to_string()), Some(1)));
    }

    #[test]
    fn test_current_index() {
        let mut selection = selection("/foo");
        let mut playback = playback();
        let message = RawMessage {
            timestamp: 0,
            topic_id: 0,
            data: Vec::new(),
        };
        selection.set_page(Page {
            request: selection.request.clone(),
            messages: Ok(vec![message; 2]),
            schemas: Err(String::new()),
        });
        selection.request.offset = 2;

        // the nearest one is shown while loading the next page, except for jumps
        playback.seek(30);
        selection.set_current(&playback);
        assert_eq!(selection.current_index(), Some(1));
        playback.jump("/foo", (30, 3));
        selection.set_current(&playback);
        assert_eq!(selection.current_index(), None);
        playback.jump("/foo", (20, 1));
        selection.set_current(&playback);
        assert_eq!(selection.current_index(), Some(1));
    }
}
