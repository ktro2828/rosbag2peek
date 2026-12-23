//! Background thread that owns a bag, so that the UI is never blocked by reading.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::Context;
use rospeek_core::{BagStats, RawMessage, RosPeekResult, SchemaSet, Topic};

use crate::backend::Backend;

/// Request to read messages of a topic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRequest {
    pub topic: String,
    pub type_name: String,
    pub offset: usize,
    pub limit: usize,
}

/// Response to [`PageRequest`].
pub struct Page {
    pub request: PageRequest,
    pub messages: Result<Vec<RawMessage>, String>,
    pub schemas: Result<Arc<SchemaSet>, String>,
}

pub enum Event {
    Opened { stats: BagStats, topics: Vec<Topic> },
    OpenFailed(String),
    Page(Page),
}

/// Handle of the thread, which stops when this is dropped.
pub struct Worker {
    requests: Sender<PageRequest>,
    events: Receiver<Event>,
}

impl Worker {
    /// Starts the thread and opens a bag in it.
    pub fn open<B: Backend + 'static>(ctx: &Context, path: PathBuf) -> Self {
        let (request_tx, requests) = unbounded();
        let (events, event_rx) = unbounded();

        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let send = |event| {
                let sent = events.send(event).is_ok();
                ctx.request_repaint();
                sent
            };

            let opened = B::open(&path).and_then(|backend| {
                let topics = backend.topics()?;
                Ok((backend, topics))
            });
            match opened {
                Ok((backend, topics)) => {
                    let stats = backend.stats();
                    if send(Event::Opened { stats, topics }) {
                        serve(&backend, &requests, send);
                    }
                }
                Err(e) => {
                    send(Event::OpenFailed(format!("{e:#}")));
                }
            }
        });

        Self {
            requests: request_tx,
            events: event_rx,
        }
    }

    pub fn request(&self, request: PageRequest) {
        // the thread has already stopped only if opening the bag failed
        let _ = self.requests.send(request);
    }

    pub fn poll(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

/// Responds to requests until the handle is dropped.
fn serve<B: Backend>(backend: &B, requests: &Receiver<PageRequest>, send: impl Fn(Event) -> bool) {
    let mut schemas = HashMap::<String, Result<Arc<SchemaSet>, String>>::new();

    while let Ok(mut request) = requests.recv() {
        // only the latest request is necessary
        while let Ok(latest) = requests.try_recv() {
            request = latest;
        }

        let schemas = schemas
            .entry(request.type_name.clone())
            .or_insert_with(|| to_message(backend.schemas(&request.type_name)).map(Arc::new))
            .clone();
        let messages = to_message(backend.read_messages(
            &request.topic,
            None,
            request.limit,
            Some(request.offset),
        ));

        if !send(Event::Page(Page {
            request,
            messages,
            schemas,
        })) {
            break;
        }
    }
}

fn to_message<T>(result: RosPeekResult<T>) -> Result<T, String> {
    result.map_err(|e| format!("{e:#}"))
}
