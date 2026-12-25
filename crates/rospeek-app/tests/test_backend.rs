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
