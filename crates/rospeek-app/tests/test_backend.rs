use std::{collections::BTreeMap, fs::File, path::Path};

use mcap::records::MessageHeader;
use rospeek_app::backend::{Backend, ReaderBackend};

/// Writes a message of `/foo` recorded at 3 seconds.
fn write_mcap(path: &Path, definition: &str, data: &[u8]) {
    let mut writer = mcap::Writer::new(File::create(path).unwrap()).unwrap();
    let schema = writer
        .add_schema("foo_msgs/msg/Foo", "ros2msg", definition.as_bytes())
        .unwrap();
    let channel_id = writer
        .add_channel(schema, "/foo", "cdr", &BTreeMap::new())
        .unwrap();
    let header = MessageHeader {
        channel_id,
        sequence: 0,
        log_time: 3_000_000_000,
        publish_time: 0,
    };
    writer.write_to_known_channel(&header, data).unwrap();
    writer.finish().unwrap();
}

#[test]
fn test_delays() {
    const DEFINITION: &str = "builtin_interfaces/Time stamp";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("foo.mcap");
    let delays = |definition, data: &[u8]| {
        write_mcap(&path, definition, data);
        let backend = ReaderBackend::open(&path).unwrap();
        backend.delays("/foo").map_err(|e| e.to_string())
    };

    let data = [0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(delays(DEFINITION, &data), Ok(vec![(3_000_000_000, 2.0)]));

    // the reason is told even if stamps are unreadable
    let error = delays("", &data).unwrap_err();
    assert!(
        error.contains("No definition of foo_msgs/msg/Foo"),
        "{error}"
    );
    let error = delays(DEFINITION, &[0x28, 0xb5, 0x2f, 0xfd]).unwrap_err();
    assert!(error.contains("compressed or broken"), "{error}");
}

#[test]
fn test_find() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("foo.mcap");
    let mut writer = mcap::Writer::new(File::create(&path).unwrap()).unwrap();
    let schema = writer
        .add_schema("foo_msgs/msg/Foo", "ros2msg", b"uint8 a")
        .unwrap();
    let channel_id = writer
        .add_channel(schema, "/foo", "cdr", &BTreeMap::new())
        .unwrap();
    // some messages have the same timestamp, and they are not in the order of time
    let times = [20, 10, 20, 30, 20];
    for (value, log_time) in (0..).zip(times) {
        let header = MessageHeader {
            channel_id,
            sequence: 0,
            log_time,
            publish_time: 0,
        };
        let data = [0, 1, 0, 0, value];
        writer.write_to_known_channel(&header, &data).unwrap();
    }
    writer.finish().unwrap();

    let backend = ReaderBackend::open(&path).unwrap();
    let found = backend.find("/foo", &"a != 2".parse().unwrap()).unwrap();
    assert_eq!(found, [(10, 1), (20, 0), (20, 4), (30, 3)]);
    // offsets are the same as the ones of pages and the timeline
    let timestamps = backend.timestamps().unwrap();
    for (time, offset) in found {
        let page = backend
            .read_messages("/foo", None, 1, Some(offset))
            .unwrap();
        assert_eq!((page[0].timestamp, page[0].data[4]), (time, offset as u8));
        assert_eq!(timestamps["/foo"][offset], time);
    }
}
