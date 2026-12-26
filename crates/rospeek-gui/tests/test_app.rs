use std::{collections::HashMap, fs::File, path::Path, time::Duration};

use anyhow::bail;
use egui::{ViewportCommand, ViewportEvent, ViewportId};
use egui_kittest::{Harness, kittest::Queryable};
use rospeek_app::backend::Backend;
use rospeek_core::{
    BagStats, CdrDecoder, DefinitionEncoding, ExportFormat, Filter, MessageDefinition, RawMessage,
    RosPeekResult, SchemaSet, StorageType, Topic,
};
use rospeek_gui::app::App;

const TOPIC: &str = "/foo/data";
const TYPE_NAME: &str = "foo_msgs/msg/Foo";
const COUNT: usize = 250;

/// Backend with a topic, whose messages have the index in `value`.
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
        Ok(vec![Topic {
            id: 0,
            name: TOPIC.to_string(),
            type_name: TYPE_NAME.to_string(),
            count: COUNT as u64,
            serialization_format: "cdr".to_string(),
            offered_qos_profiles: None,
        }])
    }

    fn schemas(&self, type_name: &str) -> RosPeekResult<SchemaSet> {
        SchemaSet::from_definition(&MessageDefinition {
            type_name: type_name.to_string(),
            encoding: DefinitionEncoding::Ros2Msg,
            text: "builtin_interfaces/Time stamp\nuint8 value\nuint8 other".to_string(),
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
                timestamp: to_timestamp(i),
                topic_id: 0,
                data: vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, i as u8, 0],
            })
            .collect())
    }

    /// Finishes when the file is created by the test.
    fn export(&self, _topic: &str, _format: ExportFormat, path: &Path) -> RosPeekResult<()> {
        while !path.exists() {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }

    fn series(&self, _topic: &str, _path: &str) -> RosPeekResult<Vec<(u64, f64)>> {
        Ok((0..COUNT).map(|i| (to_timestamp(i), i as f64)).collect())
    }

    fn delays(&self, _topic: &str) -> RosPeekResult<Vec<(u64, f64)>> {
        Ok((0..COUNT).map(|i| (to_timestamp(i), 0.25)).collect())
    }

    fn find(&self, topic: &str, filter: &Filter) -> RosPeekResult<Vec<(u64, usize)>> {
        let schemas = self.schemas(TYPE_NAME)?;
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
        // the other topic stops in the first half
        let to_timestamps = |count| (0..count).map(to_timestamp).collect();
        Ok(HashMap::from([
            (TOPIC.to_string(), to_timestamps(COUNT)),
            ("/stopped".to_string(), to_timestamps(COUNT / 4)),
        ]))
    }
}

/// Messages are recorded every 4 ms.
fn to_timestamp(index: usize) -> u64 {
    index as u64 * 4_000_000
}

type AppHarness = Harness<'static, Option<App<FakeBackend>>>;

/// Opens a bag at the first frame, since the context of the harness is necessary.
fn open(path: &'static str) -> AppHarness {
    Harness::builder().with_size([1200.0, 800.0]).build_state(
        move |ctx, app: &mut Option<App<FakeBackend>>| {
            app.get_or_insert_with(|| {
                let mut app = App::new(ctx);
                app.open(ctx, path.into());
                app
            })
            .ui(ctx);
        },
        None,
    )
}

/// Runs frames until the label appears, because the bag is read by another thread.
fn wait_for(harness: &mut AppHarness, label: &str) {
    for _ in 0..200 {
        harness.step();
        if harness.query_all_by_label_contains(label).next().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("`{label}` is not shown");
}

fn click(harness: &mut AppHarness, label: &str) {
    // the widget moves in the next frame if the layout has just changed, such as by loaded data
    harness.step();
    harness.get_by_label(label).click();
    harness.step();
}

#[test]
fn test_browse_messages() {
    let mut harness = open("test.mcap");

    wait_for(&mut harness, "foo/");
    click(&mut harness, "foo/");
    wait_for(&mut harness, "data");
    click(&mut harness, "data");
    wait_for(&mut harness, "1 - 100 / 250");
    wait_for(&mut harness, "#0 ");

    click(&mut harness, "▶");
    wait_for(&mut harness, "101 - 200 / 250");
    wait_for(&mut harness, "#100 ");

    click(&mut harness, "⏭");
    wait_for(&mut harness, "201 - 250 / 250");
    wait_for(&mut harness, "#200 ");

    harness.key_press(egui::Key::ArrowLeft);
    wait_for(&mut harness, "101 - 200 / 250");
}

#[test]
fn test_filter_topics() {
    let mut harness = open("test.mcap");
    wait_for(&mut harness, "foo/");

    harness
        .get_by_role(egui::accesskit::Role::TextInput)
        .focus();
    harness.step();
    harness
        .get_by_role(egui::accesskit::Role::TextInput)
        .type_text("FOO_MSGS");
    wait_for(&mut harness, "data  (/foo)");

    harness
        .get_by_role(egui::accesskit::Role::TextInput)
        .type_text("x");
    wait_for(&mut harness, "No topics match");
}

#[test]
fn test_open_broken_bag() {
    let mut harness = open("broken.mcap");
    wait_for(&mut harness, "Failed to open broken.mcap: broken bag");
}

#[test]
fn test_search_fields() {
    let mut harness = open("test.mcap");
    wait_for(&mut harness, "foo/");
    click(&mut harness, "foo/");
    wait_for(&mut harness, "data");
    click(&mut harness, "data");
    wait_for(&mut harness, "#3 ");

    harness
        .query_all_by_label_contains("#3 ")
        .next()
        .unwrap()
        .click();
    wait_for(&mut harness, "value");
    wait_for(&mut harness, "other");

    // the first input is the topic filter
    let search = |harness: &AppHarness| {
        harness
            .get_all_by_role(egui::accesskit::Role::TextInput)
            .nth(1)
            .unwrap()
            .focus();
    };
    search(&harness);
    harness.step();
    harness
        .get_all_by_role(egui::accesskit::Role::TextInput)
        .nth(1)
        .unwrap()
        .type_text("VAL");
    for _ in 0..3 {
        harness.step();
    }
    assert!(harness.query_by_label("value").is_some());
    assert!(harness.query_by_label("other").is_none());
}

#[test]
fn test_plot_field() {
    let mut harness = open("test.mcap");
    wait_for(&mut harness, "foo/");
    click(&mut harness, "foo/");
    wait_for(&mut harness, "data");
    click(&mut harness, "data");
    wait_for(&mut harness, "#3 ");
    harness
        .query_all_by_label_contains("#3 ")
        .next()
        .unwrap()
        .click();
    wait_for(&mut harness, "📈");

    // fields are sorted by name, so that the first one is `other`
    harness.get_all_by_label("📈").next().unwrap().click();
    wait_for(&mut harness, "⏺ /foo/data other");

    click(&mut harness, "Clear");
    harness.step();
    assert!(harness.query_by_label("⏺ /foo/data other").is_none());
}

#[test]
fn test_playback() {
    let mut harness = open("test.mcap");
    wait_for(&mut harness, "foo/");
    click(&mut harness, "foo/");
    wait_for(&mut harness, "data");
    click(&mut harness, "data");
    wait_for(&mut harness, "#3 ");
    wait_for(&mut harness, "0.000 / 1.000 s");
    wait_for(&mut harness, "Gaps in 1 topic");

    // only the message at the cursor is shown, until the end of the bag
    click(&mut harness, "▶ Play");
    wait_for(&mut harness, "1.000 / 1.000 s");
    wait_for(&mut harness, "#249 ");
    assert!(
        harness
            .query_all_by_label_contains("#248 ")
            .next()
            .is_none()
    );
    wait_for(&mut harness, "▶ Play");

    // paging goes back to the list
    click(&mut harness, "⏮");
    wait_for(&mut harness, "#0 ");
    wait_for(&mut harness, "#1 ");
}

#[test]
fn test_seek() {
    let mut harness = open("test.mcap");
    wait_for(&mut harness, "foo/");
    click(&mut harness, "foo/");
    wait_for(&mut harness, "data");
    click(&mut harness, "data");
    wait_for(&mut harness, "#3 ");
    wait_for(&mut harness, "0.000 / 1.000 s");

    // click the right end of the lane at the bottom
    let pos = egui::pos2(1180.0, 780.0);
    harness
        .input_mut()
        .events
        .push(egui::Event::PointerMoved(pos));
    harness.step();
    for pressed in [true, false] {
        harness.input_mut().events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    wait_for(&mut harness, "0.99");
    wait_for(&mut harness, "#24");
    assert!(harness.query_all_by_label_contains("#3 ").next().is_none());

    harness.key_press(egui::Key::Space);
    wait_for(&mut harness, "1.000 / 1.000 s");
}

/// Opens a bag, and starts exporting a topic.
fn start_export(path: &Path) -> AppHarness {
    let mut harness = open("test.mcap");
    wait_for(&mut harness, "foo/");
    click(&mut harness, "foo/");
    wait_for(&mut harness, "data");
    click(&mut harness, "data");
    let app = harness.state_mut().as_mut().unwrap();
    app.export(ExportFormat::Json, path.to_path_buf());
    wait_for(&mut harness, "Exporting...");
    harness
}

/// Requests to close the window, and returns whether it is closed.
fn close_window(harness: &mut AppHarness) -> bool {
    let viewport = |harness: &mut AppHarness, events| {
        let viewports = &mut harness.input_mut().viewports;
        viewports.entry(ViewportId::ROOT).or_default().events = events;
    };
    viewport(harness, vec![ViewportEvent::Close]);
    harness.step();
    viewport(harness, vec![]);
    !has_command(harness, &ViewportCommand::CancelClose)
}

fn has_command(harness: &AppHarness, command: &ViewportCommand) -> bool {
    harness.output().viewport_output[&ViewportId::ROOT]
        .commands
        .contains(command)
}

#[test]
fn test_close_window_while_exporting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.json");
    let mut harness = start_export(&path);

    assert!(!close_window(&mut harness));
    wait_for(&mut harness, "Still exporting");
    click(&mut harness, "Continue exporting");
    harness.step();
    assert!(harness.query_by_label("Still exporting").is_none());

    // the dialog is closed when the export finishes
    assert!(!close_window(&mut harness));
    wait_for(&mut harness, "Still exporting");
    File::create(&path).unwrap();
    wait_for(&mut harness, "Exported to");
    harness.step();
    assert!(harness.query_by_label("Still exporting").is_none());
    assert!(close_window(&mut harness));
}

#[test]
fn test_quit_while_exporting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.json");
    let mut harness = start_export(&path);

    assert!(!close_window(&mut harness));
    wait_for(&mut harness, "Still exporting");
    harness.get_by_label("Quit anyway").click();
    let closed = (0..5).any(|_| {
        harness.step();
        has_command(&harness, &ViewportCommand::Close)
    });
    assert!(closed);
    assert!(close_window(&mut harness));

    // stop the thread
    File::create(&path).unwrap();
}

#[test]
fn test_open_another_bag_while_exporting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.json");
    let mut harness = start_export(&path);

    let ctx = harness.ctx.clone();
    let app = harness.state_mut().as_mut().unwrap();
    app.open(&ctx, "another.mcap".into());
    wait_for(&mut harness, "foo/");
    assert!(!close_window(&mut harness));

    File::create(&path).unwrap();
    wait_for(&mut harness, "Exported to");
    assert!(close_window(&mut harness));
}

#[test]
fn test_plot_delay() {
    let mut harness = open("test.mcap");
    wait_for(&mut harness, "foo/");
    click(&mut harness, "foo/");
    wait_for(&mut harness, "data");
    click(&mut harness, "data");
    wait_for(&mut harness, "#3 ");
    click(&mut harness, "⏱ Delay");
    wait_for(&mut harness, "⏺ /foo/data delay [s]");
}

/// Types the condition to jump to messages, after the text that is already in the input.
fn type_condition(harness: &mut AppHarness, condition: &str) {
    // inputs are the topic filter, the search for fields, and the condition
    let input = |harness: &AppHarness, act: &dyn Fn(egui_kittest::Node)| {
        let mut inputs = harness.get_all_by_role(egui::accesskit::Role::TextInput);
        act(inputs.nth(2).unwrap());
    };
    input(harness, &|node| node.focus());
    harness.step();
    input(harness, &|node| node.type_text(condition));
    harness.step();
}

/// Finds messages that match the condition.
fn find(harness: &mut AppHarness, condition: &str) {
    type_condition(harness, "");
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.step();
    type_condition(harness, condition);
    harness.key_press(egui::Key::Enter);
    harness.step();
}

#[test]
fn test_jump() {
    let mut harness = open("test.mcap");
    wait_for(&mut harness, "foo/");
    click(&mut harness, "foo/");
    wait_for(&mut harness, "data");
    click(&mut harness, "data");
    wait_for(&mut harness, "#3 ");
    wait_for(&mut harness, "0.000 / 1.000 s");

    // jump to the first match, which is in another page
    find(&mut harness, "value >= 248");
    wait_for(&mut harness, "1 / 2 matches");
    wait_for(&mut harness, "#248 ");
    wait_for(&mut harness, "0.992 / 1.000 s");

    click(&mut harness, "Next match");
    wait_for(&mut harness, "2 / 2 matches");
    wait_for(&mut harness, "#249 ");
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::F3);
    wait_for(&mut harness, "1 / 2 matches");
    harness.key_press(egui::Key::F3);
    wait_for(&mut harness, "2 / 2 matches");

    // the condition is kept when the selected topic is clicked again
    click(&mut harness, "data");
    wait_for(&mut harness, "2 / 2 matches");
    // the active condition is shown while another one is being input
    type_condition(&mut harness, "0");
    wait_for(&mut harness, "of value >= 248");

    find(&mut harness, "foo == 1");
    wait_for(&mut harness, "Field not found: foo");
    find(&mut harness, "value > 250");
    wait_for(&mut harness, "no matches");
    find(&mut harness, " ");
    harness.step();
    assert!(harness.query_by_label("Next match").is_none());
}
