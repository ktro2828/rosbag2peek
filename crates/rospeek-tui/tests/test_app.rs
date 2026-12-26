use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc,
        mpsc::{Receiver, channel},
    },
    time::Duration,
};

use anyhow::bail;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};
use rospeek_app::backend::Backend;
use rospeek_core::{
    BagStats, CdrDecoder, DefinitionEncoding, ExportFormat, Filter, MessageDefinition, RawMessage,
    RosPeekResult, SchemaSet, StorageType, Topic,
};
use rospeek_tui::app::App;

const COUNT: usize = 250;

/// Backend with topics, whose messages have the index in `value`.
struct FakeBackend;

impl Backend for FakeBackend {
    fn open<P: AsRef<Path>>(path: P) -> RosPeekResult<Self> {
        if path.as_ref() == Path::new("broken.mcap") {
            bail!("broken bag");
        }
        Ok(Self)
    }

    fn stats(&self) -> BagStats {
        BagStats {
            path: "test.mcap".to_string(),
            size_bytes: 1.0,
            storage_type: StorageType::Mcap,
            duration_sec: 1.0,
            start_time: String::new(),
            end_time: String::new(),
            start_ns: 0,
            end_ns: 1_000_000_000,
        }
    }

    fn topics(&self) -> RosPeekResult<Vec<Topic>> {
        // `/quiet` has no messages
        let topics = ["/bar", "/foo/data", "/quiet"].map(|name| Topic {
            id: 0,
            name: name.to_string(),
            type_name: format!("{}_msgs/msg/Data", &name[1..4]),
            count: if name == "/quiet" { 0 } else { COUNT as u64 },
            serialization_format: "cdr".to_string(),
            offered_qos_profiles: None,
        });
        Ok(topics.into())
    }

    fn schemas(&self, type_name: &str) -> RosPeekResult<SchemaSet> {
        SchemaSet::from_definition(&MessageDefinition {
            type_name: type_name.to_string(),
            encoding: DefinitionEncoding::Ros2Msg,
            text: match type_name {
                "qui_msgs/msg/Data" => "builtin_interfaces/Time stamp",
                _ => "uint8 value\nuint8[2] array\nuint8[] long",
            }
            .to_string(),
        })
    }

    fn read_messages(
        &self,
        _topic: &str,
        _start_ns: Option<u64>,
        limit: usize,
        offset: Option<usize>,
    ) -> RosPeekResult<Vec<RawMessage>> {
        Ok((0..COUNT)
            .skip(offset.unwrap_or(0))
            .take(limit)
            .map(|i| RawMessage {
                timestamp: i as u64 * 4_000_000,
                topic_id: 0,
                data: to_data(i as u8),
            })
            .collect())
    }

    fn export(&self, topic: &str, _format: ExportFormat, path: &Path) -> RosPeekResult<()> {
        Ok(std::fs::write(path, topic)?)
    }

    fn series(&self, _topic: &str, _path: &str) -> RosPeekResult<Vec<(u64, f64)>> {
        Ok((0..COUNT as u64)
            .map(|i| (i * 4_000_000, i as f64))
            .collect())
    }

    fn delays(&self, _topic: &str) -> RosPeekResult<Vec<(u64, f64)>> {
        Ok((0..COUNT as u64).map(|i| (i * 4_000_000, 0.25)).collect())
    }

    fn find(&self, topic: &str, filter: &Filter) -> RosPeekResult<Vec<(u64, usize)>> {
        let schemas = self.schemas("foo_msgs/msg/Data")?;
        let matcher = filter.compile(&schemas)?;
        let mut decoder = CdrDecoder::from_schemas(&schemas);
        let messages = self.read_messages(topic, None, COUNT, None)?;
        let mut found = Vec::new();
        for (offset, message) in messages.iter().enumerate() {
            if matcher.is_match(&decoder.reset(&message.data).decode(schemas.root())?) {
                found.push((message.timestamp, offset));
            }
        }
        Ok(found)
    }

    fn timestamps(&self) -> RosPeekResult<HashMap<String, Vec<u64>>> {
        // `/bar` is recorded only in the first half, and stops 0.504 s before the end
        let to_timestamps = |count| (0..count).map(|i| i as u64 * 4_000_000).collect();
        Ok(HashMap::from([
            ("/foo/data".to_string(), to_timestamps(COUNT)),
            ("/bar".to_string(), to_timestamps(COUNT / 2 - 1)),
        ]))
    }
}

/// Serializes a message whose `long` has 150 elements.
fn to_data(value: u8) -> Vec<u8> {
    let mut data = vec![0x00, 0x01, 0x00, 0x00, value, 7, 8, 0, 150, 0, 0, 0];
    data.extend(0..150);
    data
}

struct Harness {
    app: App<FakeBackend>,
    terminal: Terminal<TestBackend>,
    notified: Receiver<()>,
}

impl Harness {
    fn open(path: &str) -> Self {
        let (tx, notified) = channel();
        let notify = Arc::new(move || {
            let _ = tx.send(());
        });
        Self {
            app: App::open(path.into(), notify),
            terminal: Terminal::new(TestBackend::new(100, 24)).unwrap(),
            notified,
        }
    }

    /// Waits for results of the worker until the text is shown.
    ///
    /// Notifications are not counted, because a call can handle more than one result.
    #[track_caller]
    fn wait_for(&mut self, text: &str) {
        while !self.screen().contains(text) {
            if self.notified.recv_timeout(Duration::from_secs(5)).is_err() {
                self.assert_shown(text);
            }
            self.app.handle_events();
        }
    }

    /// Waits for the topics and the timeline.
    fn wait_opened(&mut self) {
        self.wait_for("/ 1.000 s");
    }

    fn press(&mut self, code: KeyCode) {
        self.app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn type_text(&mut self, text: &str) {
        text.chars().for_each(|c| self.press(KeyCode::Char(c)));
    }

    fn screen(&mut self) -> String {
        self.terminal.draw(|frame| self.app.draw(frame)).unwrap();
        self.terminal.backend().to_string()
    }

    #[track_caller]
    fn assert_shown(&mut self, text: &str) {
        let screen = self.screen();
        assert!(screen.contains(text), "`{text}` is not shown:\n{screen}");
    }

    #[track_caller]
    fn assert_not_shown(&mut self, text: &str) {
        let screen = self.screen();
        assert!(!screen.contains(text), "`{text}` is shown:\n{screen}");
    }

    /// Opens the bag and selects `/foo/data`.
    fn open_messages() -> Self {
        let mut harness = Self::open("test.mcap");
        harness.wait_opened();
        harness.assert_shown("▸ foo/");
        harness.press(KeyCode::Enter);
        harness.press(KeyCode::Down);
        harness.press(KeyCode::Enter);
        harness.wait_for("▸ #0 ");
        harness
    }
}

#[test]
fn test_browse_messages() {
    let mut harness = Harness::open_messages();
    harness.assert_shown("▾ foo/");
    harness.assert_shown("1 - 100 / 250");
    harness.assert_shown("▸ #0 ");

    // open the message and the array
    harness.press(KeyCode::Enter);
    harness.assert_shown("array  [7, 8]");
    harness.assert_not_shown("[1]  8");
    harness.press(KeyCode::Down);
    harness.press(KeyCode::Right);
    harness.assert_shown("[1]  8");

    // go back to the message
    harness.press(KeyCode::Left);
    harness.assert_not_shown("[1]  8");
    harness.press(KeyCode::Left);
    harness.press(KeyCode::Left);
    harness.assert_not_shown("array");

    // the last page
    harness.press(KeyCode::Char('n'));
    harness.press(KeyCode::Char('n'));
    harness.press(KeyCode::Char('n'));
    harness.wait_for("#200 ");
    harness.assert_shown("201 - 250 / 250");
}

#[test]
fn test_view_modes() {
    let mut harness = Harness::open_messages();
    harness.press(KeyCode::Enter);
    harness.press(KeyCode::Char('v'));
    harness.assert_shown("\"array\": [");
    harness.press(KeyCode::Char('v'));
    harness.assert_shown("00000000: 00 01 00 00 | 00 07 08");
}

#[test]
fn test_search() {
    let mut harness = Harness::open("test.mcap");
    harness.wait_opened();

    // the keys are not regarded as shortcuts
    harness.press(KeyCode::Char('/'));
    harness.type_text("BAR_msgs/q");
    assert!(!harness.app.should_quit());
    harness.assert_shown("No topics match");
    harness.press(KeyCode::Backspace);
    harness.press(KeyCode::Enter);
    harness.assert_not_shown("foo/");

    harness.press(KeyCode::Enter);
    harness.wait_for("▸ #0 ");
    harness.press(KeyCode::Enter);
    harness.press(KeyCode::Char('/'));
    harness.type_text("array[1]");
    harness.press(KeyCode::Enter);
    harness.press(KeyCode::Down);
    harness.assert_shown("array");
    harness.assert_not_shown("value  0");

    harness.press(KeyCode::Esc);
    harness.assert_shown("value  0");
}

#[test]
fn test_copy() {
    // fields are sorted by name: array, long, value
    let mut harness = Harness::open_messages();
    harness.press(KeyCode::Enter);
    harness.press(KeyCode::Down);
    harness.press(KeyCode::Down);
    harness.press(KeyCode::Down);
    harness.press(KeyCode::Char('y'));
    assert_eq!(harness.app.take_copied().as_deref(), Some("0"));
    assert_eq!(harness.app.take_copied(), None);

    // only the elements in the range are copied, instead of the whole array
    harness.press(KeyCode::Up);
    harness.press(KeyCode::Right);
    harness.assert_shown("[100 .. 149]");
    harness.press(KeyCode::Down);
    harness.press(KeyCode::Down);
    harness.press(KeyCode::Char('y'));
    let copied: Vec<u8> = serde_json::from_str(&harness.app.take_copied().unwrap()).unwrap();
    assert_eq!(copied, Vec::from_iter(100..150));
}

#[test]
fn test_filter_while_opening() {
    let mut harness = Harness::open("test.mcap");
    harness.press(KeyCode::Char('/'));
    harness.type_text("bar");
    harness.wait_for("3 topics");
    harness.assert_shown("Filter topics: bar");
    harness.assert_not_shown("foo/");
}

#[test]
fn test_export() {
    let dir = std::env::temp_dir().join(format!("rospeek-tui-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("out.csv");
    let mut harness = Harness::open_messages();

    let export = |harness: &mut Harness, path: &str| {
        harness.press(KeyCode::Char('e'));
        harness.assert_shown("foo.data.json");
        harness
            .app
            .handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        harness.type_text(path);
        harness.press(KeyCode::Enter);
    };
    export(&mut harness, "out.txt");
    harness.assert_shown("must be .json or .csv");
    harness.press(KeyCode::Esc);

    export(&mut harness, path.to_str().unwrap());
    // quitting is confirmed until the result arrives
    harness.press(KeyCode::Char('q'));
    harness.assert_shown("Still exporting");
    assert!(!harness.app.should_quit());
    harness.wait_for("Exported to");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "/foo/data");

    // the existing file is overwritten only after confirming
    std::fs::write(&path, "old").unwrap();
    export(&mut harness, path.to_str().unwrap());
    harness.assert_shown("Press Enter again to overwrite");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
    harness.press(KeyCode::Enter);
    harness.wait_for("Exported to");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "/foo/data");

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn test_open_broken_bag() {
    let mut harness = Harness::open("broken.mcap");
    harness.wait_for("Failed to open");
    harness.press(KeyCode::Down);
    harness.assert_shown("Failed to open broken.mcap: broken bag");
    harness.press(KeyCode::Char('?'));
    harness.assert_shown("Switch topics, messages and plots");
    harness.press(KeyCode::Esc);
    harness.press(KeyCode::Char('q'));
    assert!(harness.app.should_quit());
}

#[test]
fn test_plot() {
    let mut harness = Harness::open_messages();
    harness.press(KeyCode::Char('a'));
    harness.assert_shown("Move to a number or a boolean");

    // `value` is the last field of the message
    harness.press(KeyCode::Enter);
    (0..3).for_each(|_| harness.press(KeyCode::Down));
    harness.press(KeyCode::Char('a'));
    harness.assert_shown("● value Loading...  /foo/data");
    harness.wait_for("● value  0  /foo/data");
    harness.assert_shown("0.996 s");

    // zoom in to the center
    harness.press(KeyCode::Tab);
    harness.press(KeyCode::Char('+'));
    harness.assert_shown("0.747 s");
    harness.assert_not_shown("0.996 s");
    harness.press(KeyCode::Char('0'));
    harness.assert_shown("0.996 s");

    // the value at the cursor of the timeline
    harness.press(KeyCode::Char('>'));
    harness.assert_shown("● value  249  /foo/data");

    harness.press(KeyCode::Char('d'));
    harness.assert_not_shown("●");
}

#[test]
fn test_playback() {
    let mut harness = Harness::open_messages();
    harness.press(KeyCode::Char(' '));
    assert!(harness.app.is_playing());
    harness.app.tick(Duration::from_millis(100));
    harness.assert_shown("0.100 / 1.000 s");
    harness.assert_shown("#25 ");
    harness.assert_not_shown("#24 ");

    // opened branches are kept
    harness.press(KeyCode::Down);
    harness.press(KeyCode::Enter);
    harness.assert_shown("[1]  8");
    harness.app.tick(Duration::from_millis(100));
    harness.assert_shown("#50 ");
    harness.assert_shown("[1]  8");

    // stops at the end
    harness.app.tick(Duration::from_secs(2));
    assert!(!harness.app.is_playing());
    harness.assert_shown("1.000 / 1.000 s");
    harness.wait_for("#249 ");

    // paging goes back to the list, and does not go back from the last page
    harness.assert_shown("226 - 250 / 250");
    harness.press(KeyCode::Char('n'));
    harness.assert_shown("226 - 250 / 250");
    harness.assert_shown("▸ #249 ");
    harness.press(KeyCode::Char('p'));
    harness.wait_for("▸ #130 ");
}

#[test]
fn test_seek() {
    let mut harness = Harness::open_messages();
    harness.press(KeyCode::Char(']'));
    harness.press(KeyCode::Char(']'));
    harness.assert_shown("0.008 / 1.000 s");
    harness.assert_shown("#2 ");
    harness.press(KeyCode::Char('['));
    harness.assert_shown("▾ #1 ");

    // the list is shown at the same message
    harness.press(KeyCode::Char('f'));
    harness.assert_shown("▸ #0 ");
    harness.assert_shown("▸ #1 ");

    harness.press(KeyCode::Char('.'));
    harness.assert_shown("1.000 / 1.000 s");
    harness.assert_not_shown("/bar ");
    harness.press(KeyCode::Char('t'));
    harness.assert_shown("/bar ");
}

#[test]
fn test_gaps_on_timeline() {
    let mut harness = Harness::open("test.mcap");
    harness.wait_opened();
    harness.assert_shown("Gaps in 1 topic");
    harness.assert_not_shown("░");

    harness.press(KeyCode::Char('t'));
    let screen = harness.screen();
    let lane = |name: &str| screen.lines().rfind(|line| line.contains(name)).unwrap();
    assert!(lane("/bar").contains("░░░"), "{screen}");
    assert!(!lane("/foo/data").contains("░"), "{screen}");
    // the lane is blank except for the cursor
    let (_, track) = lane("/quiet").split_once('┃').unwrap();
    assert_eq!(track.trim_end_matches('"').trim(), "", "{screen}");
}

#[test]
fn test_plot_delay() {
    let mut harness = Harness::open_messages();
    harness.press(KeyCode::Char('D'));
    harness.assert_shown("Messages of this topic do not start with a stamp");
    harness.assert_not_shown("●");

    // select `/quiet`, whose type starts with a stamp
    harness.press(KeyCode::Tab);
    harness.press(KeyCode::End);
    harness.press(KeyCode::Enter);
    harness.wait_for("qui_msgs/msg/Data");
    harness.press(KeyCode::Char('D'));
    harness.wait_for("● delay [s]  0.25  /quiet");
}

#[test]
fn test_jump() {
    let mut harness = Harness::open_messages();
    harness.press(KeyCode::Char('m'));
    harness.assert_shown("Press w to input a condition first");

    // jump to the first match, which is in another page
    harness.press(KeyCode::Char('w'));
    harness.type_text("value >= 248");
    harness.assert_shown("value >= 248█");
    harness.press(KeyCode::Enter);
    harness.wait_for("(1 / 2 matches) value >= 248");
    // the last message of the previous page is not a match
    harness.assert_not_shown("#99 ");
    harness.wait_for("▾ #248 ");
    harness.assert_shown("0.992 / 1.000 s");

    harness.press(KeyCode::Char('m'));
    harness.assert_shown("2 / 2 matches");
    harness.assert_shown("#249 ");
    harness.press(KeyCode::Char('m'));
    harness.assert_shown("No more matches after this");
    harness.assert_shown("#249 ");
    harness.press(KeyCode::Char('M'));
    harness.assert_shown("1 / 2 matches");
    harness.press(KeyCode::Char('M'));
    harness.assert_shown("No more matches before this");

    // the condition can be fixed
    harness.press(KeyCode::Char('w'));
    harness.press(KeyCode::Char('0'));
    harness.press(KeyCode::Enter);
    harness.wait_for("(no matches) value >= 2480");
    harness.press(KeyCode::Char('w'));
    harness
        .app
        .handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    harness.type_text("foo == 1");
    harness.press(KeyCode::Enter);
    harness.wait_for("Field not found: foo");
    // the error is not shown as the one of the prompt for the export
    harness.press(KeyCode::Char('w'));
    harness.press(KeyCode::Char('0'));
    harness.press(KeyCode::Enter);
    harness.press(KeyCode::Char('e'));
    harness.wait_for("(failed) foo == 10");
    harness.assert_shown("Export to (.json or .csv)");
    harness.press(KeyCode::Esc);
    harness.press(KeyCode::Char('m'));
    harness.assert_shown("Field not found: foo");
    harness.press(KeyCode::Char('w'));
    for _ in 0.."foo == 10".len() {
        harness.press(KeyCode::Backspace);
    }
    harness.press(KeyCode::Enter);
    harness.assert_not_shown("foo == 1");

    // the end of the input is visible even if it is long
    harness.press(KeyCode::Char('w'));
    harness.assert_shown("e.g. status.level >= 1");
    harness.type_text(&"a".repeat(100));
    harness.type_text(" >= 5");
    harness.assert_shown("a >= 5█");
}
