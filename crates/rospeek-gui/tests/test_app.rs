use std::{path::Path, time::Duration};

use anyhow::bail;
use egui_kittest::{Harness, kittest::Queryable};
use rospeek_core::{
    BagStats, DefinitionEncoding, ExportFormat, MessageDefinition, RawMessage, RosPeekResult,
    SchemaSet, StorageType, Topic,
};
use rospeek_gui::{app::App, backend::Backend};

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
            text: "uint8 value\nuint8 other".to_string(),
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
                timestamp: i as u64,
                topic_id: 0,
                data: vec![0x00, 0x01, 0x00, 0x00, i as u8, 0],
            })
            .collect())
    }

    fn export(&self, _topic: &str, _format: ExportFormat, _path: &Path) -> RosPeekResult<()> {
        Ok(())
    }

    fn series(&self, _topic: &str, _path: &str) -> RosPeekResult<Vec<(u64, f64)>> {
        Ok((0..COUNT).map(|i| (i as u64, i as f64)).collect())
    }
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
