use std::{collections::BTreeMap, fs::File, ops::ControlFlow, path::Path};

use mcap::{WriteOptions, Writer, records::MessageHeader};
use rospeek_core::{BagReader, DefinitionEncoding, MessageInfo, Stamp};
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
        publish_time: 7,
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

/// Writes messages on two topics, one of which has two channels, and a channel without messages.
fn write_multi_topics(path: &Path, options: WriteOptions) {
    let mut writer = options.create(File::create(path).unwrap()).unwrap();
    let foo_schema = writer
        .add_schema("foo_msgs/msg/Foo", "ros2msg", b"uint8 data")
        .unwrap();
    let bar_schema = writer
        .add_schema("foo_msgs/msg/Bar", "ros2msg", b"uint8 value")
        .unwrap();
    let mut add_channel = |schema, topic, publisher: &str| {
        let metadata = BTreeMap::from([("publisher".to_string(), publisher.to_string())]);
        writer.add_channel(schema, topic, "cdr", &metadata).unwrap()
    };
    let channels = [
        add_channel(foo_schema, "/foo", "a"),
        add_channel(bar_schema, "/bar", "a"),
        add_channel(foo_schema, "/foo", "b"),
    ];
    add_channel(foo_schema, "/no_messages", "a");

    for (i, log_time) in [30, 10, 20, 40].into_iter().enumerate() {
        let header = MessageHeader {
            channel_id: channels[i % channels.len()],
            sequence: 0,
            log_time,
            publish_time: log_time,
        };
        writer
            .write_to_known_channel(&header, &[0x00, 0x01, 0x00, 0x00, i as u8])
            .unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn test_overview_with_and_without_summary() {
    let dir = tempfile::tempdir().unwrap();
    for (name, options) in [
        ("full", WriteOptions::new()),
        (
            "no_summary",
            WriteOptions::new()
                .emit_summary_records(false)
                .emit_summary_offsets(false),
        ),
        ("no_statistics", WriteOptions::new().emit_statistics(false)),
        ("no_channels", WriteOptions::new().repeat_channels(false)),
        ("no_schemas", WriteOptions::new().repeat_schemas(false)),
    ] {
        let path = dir.path().join(format!("{name}.mcap"));
        write_multi_topics(&path, options);

        let reader = McapReader::open(&path).unwrap_or_else(|e| panic!("{name}: {e}"));

        let stats = reader.stats();
        assert_eq!(stats.duration_sec, 30.0 / 1e9, "{name}");

        let topics: Vec<_> = reader
            .topics()
            .unwrap()
            .into_iter()
            .map(|t| (t.name, t.type_name, t.count))
            .collect();
        assert_eq!(
            topics,
            [
                ("/bar", "foo_msgs/msg/Bar", 1),
                ("/foo", "foo_msgs/msg/Foo", 3)
            ]
            .map(|(name, t, count)| (name.to_string(), t.to_string(), count)),
            "{name}"
        );
        for type_name in ["foo_msgs/msg/Foo", "foo_msgs/msg/Bar"] {
            let definition = reader.message_definition(type_name).unwrap();
            assert!(definition.is_some(), "{name}: {type_name}");
        }
        let messages = reader.read_messages("/foo").unwrap();
        assert_eq!(messages.len(), 3, "{name}");

        let timestamps = reader.read_timestamps().unwrap();
        let expected: Vec<_> = messages.iter().map(|message| message.timestamp).collect();
        assert_eq!(timestamps["/foo"], expected, "{name}");
        assert_eq!(timestamps.len(), topics.len(), "{name}");
    }
}

#[test]
fn test_empty_bag() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("empty.mcap");
    Writer::new(File::create(&path).unwrap())
        .unwrap()
        .finish()
        .unwrap();

    let reader = McapReader::open(&path).unwrap();
    assert_eq!(reader.stats().duration_sec, 0.0);
    assert!(reader.topics().unwrap().is_empty());
}

#[test]
fn test_read_times_and_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.mcap");
    write_mcap(&path, "foo_msgs/msg/Foo", "ros2msg", b"uint8 data\n");

    let reader = McapReader::open(&path).unwrap();
    // the time of the recording is used, instead of the one of the publisher
    assert_eq!(reader.read_timestamps().unwrap()["/topic"], [10]);
    assert_eq!(reader.read_messages("/topic").unwrap()[0].timestamp, 10);
    for (since, until, count) in [(10, 10, 1), (7, 7, 0)] {
        let messages = reader.read_messages_range("/topic", Some(since), Some(until), None, None);
        assert_eq!(messages.unwrap().len(), count);
    }
    let stats = reader.stats();
    assert_eq!((stats.start_ns, stats.end_ns), (10, 10));
    let info = MessageInfo {
        log_time: 10,
        size: 5,
        stamp: Stamp::None,
    };
    assert_eq!(reader.read_message_infos(true).unwrap()["/topic"], [info]);
}

/// Visits messages up to the limit, and returns pairs of the topic and the time.
fn visit(
    reader: &dyn BagReader,
    topics: &[&str],
    since: Option<u64>,
    until: Option<u64>,
    limit: usize,
) -> Vec<(String, u64)> {
    let mut visited = Vec::new();
    let flow = reader
        .visit_messages(topics, since, until, &mut |topic, time, _| {
            visited.push((topic.to_string(), time));
            if visited.len() == limit {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap();
    assert_eq!(flow.is_break(), visited.len() == limit);
    visited
}

#[test]
fn test_visit_messages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.mcap");
    write_multi_topics(&path, WriteOptions::new());
    let reader = McapReader::open(&path).unwrap();

    // in the order of recording, and both channels of `/foo`
    let visited = visit(&reader, &["/foo", "/bar"], None, None, 9);
    assert_eq!(
        visited,
        [
            ("/foo".to_string(), 30),
            ("/bar".to_string(), 10),
            ("/foo".to_string(), 20),
            ("/foo".to_string(), 40)
        ]
    );
    let visited = visit(&reader, &["/foo"], Some(20), Some(30), 9);
    assert_eq!(
        visited,
        [("/foo".to_string(), 30), ("/foo".to_string(), 20)]
    );
    assert_eq!(visit(&reader, &["/foo"], None, None, 1).len(), 1);
    assert!(visit(&reader, &[], None, None, 9).is_empty());
}
