//! Background thread that owns a bag, so that the UI is never blocked by reading.

use std::{collections::HashMap, fmt, path::PathBuf, sync::Arc};

use crossbeam_channel::{Receiver, Sender, unbounded};
use rospeek_core::{BagStats, ExportFormat, RawMessage, RosPeekResult, SchemaSet, Topic};

use crate::{backend::Backend, timeline::Timeline};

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

/// Values of a topic over time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesKey {
    pub topic: String,
    pub source: SeriesSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeriesSource {
    /// Numeric field at the path.
    Field(String),
    /// Time from the stamp to when the message was recorded.
    Delay,
}

impl fmt::Display for SeriesSource {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Field(path) => write!(f, "{path}"),
            Self::Delay => write!(f, "delay [s]"),
        }
    }
}

pub enum Event {
    Opened {
        stats: BagStats,
        topics: Vec<Topic>,
    },
    OpenFailed(String),
    Page(Page),
    /// Path to the exported file.
    Exported(Result<PathBuf, String>),
    Series {
        key: SeriesKey,
        values: Result<Vec<(u64, f64)>, String>,
    },
    /// Timestamps and offsets of messages that match the condition.
    Found {
        topic: String,
        condition: String,
        messages: Result<Vec<(u64, usize)>, String>,
    },
    Timeline(Result<Timeline, String>),
}

/// Function called from other threads when an event is ready, such as to request drawing.
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// Handle of the thread, which stops when this is dropped.
pub struct Worker {
    path: PathBuf,
    requests: Sender<PageRequest>,
    events: Receiver<Event>,
    /// Sender for the threads other than the one for requests.
    event_tx: Sender<Event>,
    notify: Notify,
}

impl Worker {
    /// Starts the thread and opens a bag in it.
    pub fn open<B: Backend + 'static>(path: PathBuf, notify: Notify) -> Self {
        let (request_tx, requests) = unbounded();
        let (event_tx, event_rx) = unbounded();
        let worker = Self {
            path: path.clone(),
            requests: request_tx,
            events: event_rx,
            event_tx: event_tx.clone(),
            notify: notify.clone(),
        };

        std::thread::spawn(move || {
            let send = |event| {
                let sent = event_tx.send(event).is_ok();
                notify();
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

        worker
    }

    /// Exports a topic in another thread, so that messages can be browsed in the meantime.
    pub fn export<B: Backend + 'static>(
        &self,
        topic: String,
        format: ExportFormat,
        destination: PathBuf,
    ) {
        self.spawn(move |bag| {
            let result = B::open(bag)
                .and_then(|backend| backend.export(&topic, format, &destination))
                .map(|()| destination);
            Event::Exported(to_message(result))
        });
    }

    /// Reads values of all messages in another thread.
    pub fn load_series<B: Backend + 'static>(&self, key: SeriesKey) {
        self.spawn(move |bag| {
            let values = B::open(bag).and_then(|backend| match &key.source {
                SeriesSource::Field(path) => backend.series(&key.topic, path),
                SeriesSource::Delay => backend.delays(&key.topic),
            });
            Event::Series {
                key,
                values: to_message(values),
            }
        });
    }

    /// Finds messages that match the condition in another thread.
    pub fn find<B: Backend + 'static>(&self, topic: String, condition: String) {
        self.spawn(move |bag| {
            let messages = condition
                .parse()
                .and_then(|filter| B::open(bag)?.find(&topic, &filter));
            Event::Found {
                topic,
                condition,
                messages: to_message(messages),
            }
        });
    }

    /// Reads the time of all messages in another thread.
    pub fn load_timeline<B: Backend + 'static>(&self) {
        self.spawn(move |bag| {
            let timeline = B::open(bag).and_then(|backend| {
                let stats = backend.stats();
                Ok(Timeline::new(
                    backend.timestamps()?,
                    stats.start_ns,
                    stats.end_ns,
                ))
            });
            Event::Timeline(to_message(timeline))
        });
    }

    /// Runs a task that opens the bag by itself, so that it does not block page requests.
    fn spawn(&self, task: impl FnOnce(PathBuf) -> Event + Send + 'static) {
        let (bag, events) = (self.path.clone(), self.event_tx.clone());
        let notify = self.notify.clone();
        std::thread::spawn(move || {
            let _ = events.send(task(bag));
            notify();
        });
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
