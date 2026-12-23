use std::{collections::BTreeMap, fs::File, path::Path};

use mcap::{Writer, records::MessageHeader};
use rospeek_core::{BagReader, DefinitionEncoding};
use rospeek_mcap::McapReader;

/// Writes one message on `/topic` with the given schema.
fn write_mcap(path: &Path, type_name: &str, encoding: &str, definition: &[u8]) {
    let mut writer = Writer::new(File::create(path).unwrap()).unwrap();
    let schema_id = writer.add_schema(type_name, encoding, definition).unwrap();
    let channel_id = writer
        .add_channel(schema_id, "/topic", "cdr", &BTreeMap::new())
        .unwrap();
    let header = MessageHeader {
        channel_id,
        sequence: 0,
        log_time: 10,
        publish_time: 10,
    };
    writer
        .write_to_known_channel(&header, &[0x00, 0x01, 0x00, 0x00, 0x01])
        .unwrap();
    writer.finish().unwrap();
}

#[test]
fn test_message_definition() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.mcap");
    write_mcap(&path, "foo_msgs/msg/Foo", "ros2msg", b"uint8 data\n");

    let reader = McapReader::open(&path).unwrap();
    let definition = reader
        .message_definition("foo_msgs/msg/Foo")
        .unwrap()
        .unwrap();

    assert_eq!(definition.type_name, "foo_msgs/msg/Foo");
    assert_eq!(definition.encoding, DefinitionEncoding::Ros2Msg);
    assert_eq!(definition.text, "uint8 data\n");
    assert!(
        reader
            .message_definition("foo_msgs/msg/Bar")
            .unwrap()
            .is_none()
    );
}

#[test]
fn test_unusable_message_definition() {
    let dir = tempfile::tempdir().unwrap();
    for (encoding, definition) in [("ros2msg", &b""[..]), ("protobuf", &b"\x0a\xff"[..])] {
        let path = dir.path().join(format!("{encoding}.mcap"));
        write_mcap(&path, "foo_msgs/msg/Foo", encoding, definition);

        let reader = McapReader::open(&path).unwrap();
        assert!(
            reader
                .message_definition("foo_msgs/msg/Foo")
                .unwrap()
                .is_none()
        );
    }
}
