use std::path::Path;

use rospeek_core::{
    BagReader, BagStats, DefinitionEncoding, ExportFormat, MessageDefinition, RawMessage,
    RosPeekResult, StorageType, Topic, export_topic, try_decode_series,
};

/// Reader with `/foo`, where the first message has an empty array and is newer than the second.
struct FakeReader(BagStats);

impl BagReader for FakeReader {
    fn open<P: AsRef<Path>>(path: P) -> RosPeekResult<Self> {
        Ok(Self(BagStats {
            path: path.as_ref().display().to_string(),
            size_bytes: 0.0,
            storage_type: StorageType::Mcap,
            duration_sec: 0.0,
            start_time: String::new(),
            end_time: String::new(),
            start_ns: 0,
            end_ns: 0,
        }))
    }

    fn stats(&self) -> &BagStats {
        &self.0
    }

    fn topics(&self) -> RosPeekResult<Vec<Topic>> {
        Ok(vec![Topic {
            id: 0,
            name: "/foo".to_string(),
            type_name: "foo_msgs/msg/Foo".to_string(),
            count: 2,
            serialization_format: "cdr".to_string(),
            offered_qos_profiles: None,
        }])
    }

    fn message_definition(&self, type_name: &str) -> RosPeekResult<Option<MessageDefinition>> {
        Ok(Some(MessageDefinition {
            type_name: type_name.to_string(),
            encoding: DefinitionEncoding::Ros2Msg,
            text: "uint8[] a\nuint8 b".to_string(),
        }))
    }

    fn read_messages(&self, _topic_name: &str) -> RosPeekResult<Vec<RawMessage>> {
        let header = [0x00, 0x01, 0x00, 0x00];
        Ok([&[0, 0, 0, 0, 7][..], &[2, 0, 0, 0, 1, 2, 8][..]]
            .into_iter()
            .zip([20, 10])
            .map(|(body, timestamp)| RawMessage {
                timestamp,
                topic_id: 0,
                data: [&header, body].concat(),
            })
            .collect())
    }
}

fn export(topic: &str, format: ExportFormat, path: &Path) -> RosPeekResult<()> {
    let reader = FakeReader::open("")?;
    export_topic(&reader, topic, format, path, None, None, None, None)
}

#[test]
fn test_export_csv_with_different_columns() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("foo.csv");
    export("/foo", ExportFormat::Csv, &path).unwrap();

    let text = std::fs::read_to_string(path).unwrap();
    assert_eq!(text, "a,b\n,7\n\"[1,2]\",8\n");
}

#[test]
fn test_export_json() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("foo.json");
    export("/foo", ExportFormat::Json, &path).unwrap();

    let text = std::fs::read_to_string(path).unwrap();
    let values: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        values,
        serde_json::json!([{"a": [], "b": 7}, {"a": [1, 2], "b": 8}])
    );
}

#[test]
fn test_file_is_not_created_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bar.json");

    assert!(export("/bar", ExportFormat::Json, &path).is_err());
    assert!(!path.exists());
}

#[test]
fn test_decode_series() {
    let reader = FakeReader::open("").unwrap();

    let series = try_decode_series(&reader, "/foo", "b").unwrap();
    assert_eq!(series, [(10, 8.0), (20, 7.0)]);

    // the first message does not have the element
    let series = try_decode_series(&reader, "/foo", "a[1]").unwrap();
    assert_eq!(series, [(10, 2.0)]);
}
