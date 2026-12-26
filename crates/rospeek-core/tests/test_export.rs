use std::path::Path;

use rospeek_core::{
    BagReader, BagStats, DefinitionEncoding, ExportFormat, MessageDefinition, Query, RawMessage,
    RosPeekResult, StorageType, Topic, export_topic, try_decode_csv, try_decode_json,
    try_decode_series, try_find_messages,
};

/// Reader with `/foo`, where the first message has an empty array and is newer than the second.
struct FakeReader(BagStats, &'static str);

impl BagReader for FakeReader {
    fn open<P: AsRef<Path>>(path: P) -> RosPeekResult<Self> {
        Ok(Self(
            BagStats {
                path: path.as_ref().display().to_string(),
                size_bytes: 0.0,
                storage_type: StorageType::Mcap,
                duration_sec: 0.0,
                start_time: String::new(),
                end_time: String::new(),
                start_ns: 0,
                end_ns: 0,
            },
            "uint8[] a\nuint8 b",
        ))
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
            text: self.1.to_string(),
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
    export_topic(&reader, topic, format, path, &Query::default())?;
    Ok(())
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
fn test_find_messages() {
    let reader = FakeReader::open("").unwrap();
    let find = |filter: &str| try_find_messages(&reader, "/foo", &filter.parse().unwrap());

    // the second message is older
    assert_eq!(find("b >= 7").unwrap(), [(10, 1), (20, 0)]);
    assert_eq!(find("b == 7").unwrap(), [(20, 0)]);
    assert!(find("b == 0").unwrap().is_empty());
    assert!(find("c == 0").is_err());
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

fn export_fields(fields: &[&str], format: ExportFormat) -> RosPeekResult<String> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("output");
    let query = Query {
        fields: fields
            .iter()
            .map(|it| it.parse())
            .collect::<RosPeekResult<_>>()?,
        ..Default::default()
    };
    export_topic(&FakeReader::open("")?, "/foo", format, &path, &query)?;
    Ok(std::fs::read_to_string(path)?)
}

#[test]
fn test_export_fields() {
    // columns are in the given order, and the row without the element is kept
    let text = export_fields(&["b", "a[1]", "b"], ExportFormat::Csv).unwrap();
    assert_eq!(text, "b,a[1]\n7,\n8,2\n");
    // a column exists even if no messages have it
    let text = export_fields(&["a[9]"], ExportFormat::Csv).unwrap();
    assert_eq!(text.lines().next(), Some("a[9]"));

    let text = export_fields(&["b", "a[1]"], ExportFormat::Json).unwrap();
    let values: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        values,
        serde_json::json!([{"a[1]": null, "b": 7}, {"a[1]": 2, "b": 8}])
    );

    let error = export_fields(&["c"], ExportFormat::Csv).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Field not found: c, fields of foo_msgs/msg/Foo are: a, b"
    );
}

#[test]
fn test_filter() {
    let reader = FakeReader::open("").unwrap();
    let decode = |filters: &[&str], limit, offset| {
        let query = Query {
            fields: vec!["b".parse().unwrap()],
            filters: filters.iter().map(|it| it.parse().unwrap()).collect(),
            limit,
            offset,
            ..Default::default()
        };
        try_decode_csv(&reader, "/foo", &query).map(|(_, rows)| rows.concat())
    };

    assert_eq!(decode(&["b >= 7"], None, None).unwrap(), ["7", "8"]);
    // the field does not have to be selected
    assert_eq!(decode(&["a == 2"], None, None).unwrap(), ["8"]);
    assert!(
        decode(&["b == 7", "a == 2"], None, None)
            .unwrap()
            .is_empty()
    );
    // messages are filtered before they are counted
    assert_eq!(decode(&["b == 8"], Some(1), None).unwrap(), ["8"]);
    assert_eq!(decode(&["b >= 7"], Some(1), Some(1)).unwrap(), ["8"]);
    assert!(decode(&["b == 8"], None, Some(1)).unwrap().is_empty());

    assert!(decode(&["c == 1"], None, None).is_err());
}

/// Reader whose `/foo` has the given number of messages with `b` of 0, 1, ..., and then a broken one.
struct LongReader(FakeReader, u8);

impl BagReader for LongReader {
    fn open<P: AsRef<Path>>(path: P) -> RosPeekResult<Self> {
        Ok(Self(FakeReader::open(path)?, 200))
    }

    fn stats(&self) -> &BagStats {
        self.0.stats()
    }

    fn topics(&self) -> RosPeekResult<Vec<Topic>> {
        self.0.topics()
    }

    fn message_definition(&self, type_name: &str) -> RosPeekResult<Option<MessageDefinition>> {
        self.0.message_definition(type_name)
    }

    fn read_messages(&self, _topic_name: &str) -> RosPeekResult<Vec<RawMessage>> {
        let message = |timestamp: u8, data: &[u8]| RawMessage {
            timestamp: timestamp.into(),
            topic_id: 0,
            data: data.to_vec(),
        };
        let mut messages: Vec<_> = (0..self.1)
            .map(|b| message(b, &[0, 1, 0, 0, 0, 0, 0, 0, b]))
            .collect();
        messages.push(message(self.1, &[0, 1, 0, 0]));
        Ok(messages)
    }
}

#[test]
fn test_limit_of_filtered_messages() {
    let reader = LongReader::open("").unwrap();
    let decode = |filter: &str, limit, offset| {
        let query = Query {
            fields: vec!["b".parse().unwrap()],
            filters: vec![filter.parse().unwrap()],
            limit,
            offset,
            ..Default::default()
        };
        try_decode_csv(&reader, "/foo", &query).map(|(_, rows)| rows.concat())
    };

    // the broken message is not reached
    assert_eq!(decode("b >= 0", Some(2), None).unwrap(), ["0", "1"]);
    assert!(decode("b >= 0", Some(0), None).unwrap().is_empty());
    // matched messages are counted over chunks
    let expected: Vec<_> = (70..140).map(|b| b.to_string()).collect();
    assert_eq!(decode("b >= 60", Some(70), Some(10)).unwrap(), expected);

    // the broken message right after the last one does not matter
    assert_eq!(decode("b == 199", Some(1), None).unwrap(), ["199"]);
    assert!(decode("b == 199", Some(2), None).is_err());
    assert!(decode("b >= 0", None, None).is_err());
}

#[test]
fn test_export_csv_without_messages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("foo.csv");
    let reader = FakeReader::open("").unwrap();
    for (fields, expected) in [(vec![], ""), (vec!["b".parse().unwrap()], "b\n")] {
        let query = Query {
            fields,
            filters: vec!["b == 0".parse().unwrap()],
            ..Default::default()
        };
        let count = export_topic(&reader, "/foo", ExportFormat::Csv, &path, &query).unwrap();
        assert_eq!(count, 0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    }
}

#[test]
fn test_log_time() {
    let reader = FakeReader::open("").unwrap();
    let mut query = Query {
        log_time: true,
        ..Default::default()
    };
    // it is the first column, not in the alphabetical order
    let (columns, rows) = try_decode_csv(&reader, "/foo", &query).unwrap();
    assert_eq!(columns, ["log_time", "a", "b"]);
    assert_eq!(rows, [["20", "", "7"], ["10", "[1,2]", "8"]]);
    assert_eq!(
        try_decode_json(&reader, "/foo", &query).unwrap()[1],
        serde_json::json!({"a": [1, 2], "b": 8, "log_time": 10})
    );

    query.fields = vec!["b".parse().unwrap()];
    query.filters = vec!["b == 8".parse().unwrap()];
    let (columns, rows) = try_decode_csv(&reader, "/foo", &query).unwrap();
    assert_eq!(columns, ["log_time", "b"]);
    assert_eq!(rows, [["10", "8"]]);
    assert_eq!(
        try_decode_json(&reader, "/foo", &query).unwrap(),
        [serde_json::json!({"b": 8, "log_time": 10})]
    );

    // a field of the message must not be overwritten
    let mut reader = FakeReader::open("").unwrap();
    reader.1 = "uint8[] log_time\nuint8 b";
    for (fields, expected) in [
        (&[][..], None),
        (&["log_time"], None),
        (&["b"], Some(vec!["log_time", "b"])),
        (&["log_time[0]"], Some(vec!["log_time", "log_time[0]"])),
    ] {
        query.fields = fields.iter().map(|it| it.parse().unwrap()).collect();
        match (try_decode_csv(&reader, "/foo", &query), expected) {
            (Ok((columns, _)), Some(expected)) => assert_eq!(columns, expected),
            (Err(e), None) => assert!(e.to_string().contains("Foo has log_time"), "{e}"),
            (result, _) => panic!("{fields:?}: {result:?}"),
        }
    }
    query.log_time = false;
    query.fields.clear();
    let (columns, _) = try_decode_csv(&reader, "/foo", &query).unwrap();
    assert_eq!(columns, ["b", "log_time"]);
}
