use std::collections::HashMap;

use std::path::Path;

use rospeek_core::{BagReader, DefinitionEncoding, MessageInfo};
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
    };
    assert_eq!(
        reader.read_message_infos().unwrap(),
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
