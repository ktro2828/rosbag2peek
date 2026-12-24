use std::collections::HashMap;

use std::path::Path;

use rospeek_core::{BagReader, DefinitionEncoding, MessageInfo, Stamp};
use rospeek_db3::Db3Reader;

mod generate_db3;

#[test]
fn test_open_and_read_topics() {
    let path = Path::new("tests/data/test.db3");
    generate_db3::generate_test_db(path);

    let reader = Db3Reader::open("tests/data/test.db3").expect("Failed to open test.db3");
    let topics = reader.topics().expect("Failed to read topics");

    assert_eq!(topics.len(), 1);
    assert_eq!(topics[0].name, "/test_topic");
}

#[test]
fn test_read_messages() {
    // let path = Path::new("tests/data/test.db3");
    // generate_db3::generate_test_db(path);

    let reader = Db3Reader::open("tests/data/test.db3").expect("Failed to open test.db3");
    let messages = reader
        .read_messages("/test_topic")
        .expect("Failed to read messages");

    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].timestamp, 1234567890);
    assert_eq!(
        reader.read_timestamps().unwrap(),
        HashMap::from([("/test_topic".to_string(), vec![1234567890])])
    );
    let info = MessageInfo {
        log_time: 1234567890,
        size: messages[0].data.len() as u64,
        stamp: Stamp::None,
    };
    assert_eq!(
        reader.read_message_infos(false).unwrap(),
        HashMap::from([("/test_topic".to_string(), vec![info])])
    );
    assert_eq!(
        messages[0].data,
        vec![
            0x00, 0x01, 0x00, 0x00, // CDR header
            0x06, 0x00, 0x00, 0x00, // length = 6
            b'h', b'e', b'l', b'l', b'o', 0x00, // "hello\0"
        ]
    );
}

#[test]
fn test_message_definition() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db3");
    generate_db3::generate_test_db(&path);

    // bags without the `message_definitions` table
    let reader = Db3Reader::open(&path).unwrap();
    assert!(
        reader
            .message_definition("std_msgs/msg/String")
            .unwrap()
            .is_none()
    );

    // same table as the one created by rosbag2_storage_sqlite3 since ROS 2 Iron
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            r#"
            CREATE TABLE message_definitions(
                id INTEGER PRIMARY KEY,
                topic_type TEXT NOT NULL,
                encoding TEXT NOT NULL,
                encoded_message_definition TEXT NOT NULL,
                type_description_hash TEXT NOT NULL
            );
            INSERT INTO message_definitions VALUES
                (1, 'std_msgs/msg/String', 'ros2msg', 'string data', ''),
                (2, 'foo_msgs/msg/Unknown', 'unknown', '', ''),
                (3, 'foo_msgs/msg/NonUtf8', 'ros2msg', CAST(x'23ff' AS TEXT), '');
            "#,
        )
        .unwrap();

    let reader = Db3Reader::open(&path).unwrap();
    let definition = reader
        .message_definition("std_msgs/msg/String")
        .unwrap()
        .unwrap();
    assert_eq!(definition.encoding, DefinitionEncoding::Ros2Msg);
    assert_eq!(definition.text, "string data");
    assert!(
        reader
            .message_definition("foo_msgs/msg/Unknown")
            .unwrap()
            .is_none()
    );

    let definition = reader
        .message_definition("foo_msgs/msg/NonUtf8")
        .unwrap()
        .unwrap();
    assert_eq!(definition.text, "#\u{fffd}");
}

#[test]
fn test_open_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing.db3");
    assert!(Db3Reader::open(&path).is_err());
    assert!(!path.exists());
}

#[test]
fn test_read_stamps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db3");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            r#"
            CREATE TABLE topics(id INTEGER PRIMARY KEY, name TEXT, type TEXT,
                serialization_format TEXT, offered_qos_profiles TEXT);
            CREATE TABLE messages(id INTEGER PRIMARY KEY, topic_id INTEGER, timestamp INTEGER,
                data BLOB);
            CREATE TABLE message_definitions(id INTEGER PRIMARY KEY, topic_type TEXT,
                encoding TEXT, encoded_message_definition TEXT, type_description_hash TEXT);
            INSERT INTO topics VALUES
                (1, '/a', 'foo_msgs/msg/Foo', 'cdr', ''),
                (2, '/no_stamp', 'foo_msgs/msg/Bar', 'cdr', ''),
                (3, '/no_definition', 'foo_msgs/msg/Baz', 'cdr', '');
            INSERT INTO message_definitions VALUES
                (1, 'foo_msgs/msg/Foo', 'ros2msg', 'builtin_interfaces/Time stamp', ''),
                (2, 'foo_msgs/msg/Bar', 'ros2msg', 'int32 x', '');
            -- the 3rd one is broken
            INSERT INTO messages VALUES
                (7, 1, 20, x'000100000000000002000000'),
                (8, 1, 10, x'000100000000000001000000'),
                (9, 1, 30, x'0001'),
                (10, 2, 40, x'000100000000000001000000'),
                (11, 3, 50, x'000100000000000001000000');
            "#,
        )
        .unwrap();

    let reader = Db3Reader::open(&path).unwrap();
    let infos = reader.read_message_infos(true).unwrap();
    let stamps = |topic: &str| -> Vec<_> {
        let infos = infos[topic].iter();
        infos.map(|it| (it.log_time, it.size, it.stamp)).collect()
    };
    let expected = [
        (10, 12, Stamp::Ns(1)),
        (20, 12, Stamp::Ns(2)),
        (30, 2, Stamp::Unreadable),
    ];
    assert_eq!(stamps("/a"), expected);
    assert_eq!(stamps("/no_stamp"), [(40, 12, Stamp::None)]);
    assert_eq!(stamps("/no_definition"), [(50, 12, Stamp::Unreadable)]);

    let infos = reader.read_message_infos(false).unwrap();
    assert!(infos.values().flatten().all(|it| it.stamp == Stamp::None));
}
