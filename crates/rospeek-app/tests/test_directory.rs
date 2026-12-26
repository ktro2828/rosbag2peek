use std::{collections::BTreeMap, fs, fs::File, ops::ControlFlow, path::Path};

use mcap::records::MessageHeader;
use rospeek_app::backend::create_reader;
use rospeek_core::{BagReader, MessageInfo, RosPeekResult, Stamp};

/// Writes messages as pairs of the topic and the time, whose data is the time.
fn write_mcap(path: &Path, messages: &[(&str, u64)]) {
    let mut writer = mcap::Writer::new(File::create(path).unwrap()).unwrap();
    let mut channels = BTreeMap::new();
    for &(topic, time) in messages {
        let channel_id = *channels.entry(topic).or_insert_with(|| {
            let name = format!("test_msgs/msg/{}", &topic[1..]);
            let schema = writer.add_schema(&name, "ros2msg", b"uint8 x").unwrap();
            writer
                .add_channel(schema, topic, "cdr", &BTreeMap::new())
                .unwrap()
        });
        let header = MessageHeader {
            channel_id,
            sequence: 0,
            log_time: time,
            publish_time: time,
        };
        writer
            .write_to_known_channel(&header, &[time as u8])
            .unwrap();
    }
    writer.finish().unwrap();
}

fn write_metadata(directory: &Path, files: &[&str]) {
    let mut text = String::from("rosbag2_bagfile_information:\n  relative_file_paths:\n");
    for file in files {
        text += &format!("    - {file}\n");
    }
    fs::write(directory.join("metadata.yaml"), text).unwrap();
}

/// Writes a bag of 3 files. `/a` has times 1 to 5, and `/b` is only in the last file.
fn write_split_bag(directory: &Path) {
    // the order in the metadata is used, instead of the one of names
    write_mcap(&directory.join("z.mcap"), &[("/a", 1), ("/a", 2)]);
    write_mcap(&directory.join("y.mcap"), &[]);
    write_mcap(
        &directory.join("x.mcap"),
        &[("/b", 3), ("/a", 3), ("/a", 4), ("/a", 5)],
    );
    write_metadata(directory, &["z.mcap", "y.mcap", "x.mcap"]);
}

fn times(
    reader: &dyn BagReader,
    since: Option<u64>,
    until: Option<u64>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Vec<u64> {
    reader
        .read_messages_range("/a", since, until, limit, offset)
        .unwrap()
        .iter()
        .map(|message| message.timestamp)
        .collect()
}

fn to_error(result: RosPeekResult<Box<dyn BagReader>>) -> String {
    format!("{:#}", result.err().unwrap())
}

#[test]
fn test_overview() {
    let dir = tempfile::tempdir().unwrap();
    write_split_bag(dir.path());
    let reader = create_reader(dir.path()).unwrap();

    let stats = reader.stats();
    assert_eq!(stats.path, dir.path().display().to_string());
    assert_eq!((stats.start_ns, stats.end_ns), (1, 5));

    let topics = reader.topics().unwrap();
    let topics: Vec<_> = topics.iter().map(|t| (t.name.as_str(), t.count)).collect();
    assert_eq!(topics, [("/a", 5), ("/b", 1)]);
    for name in ["test_msgs/msg/a", "test_msgs/msg/b"] {
        assert!(reader.message_definition(name).unwrap().is_some());
    }
}

#[test]
fn test_read_messages() {
    let dir = tempfile::tempdir().unwrap();
    write_split_bag(dir.path());
    let reader = create_reader(dir.path()).unwrap();
    let reader = reader.as_ref();

    assert_eq!(times(reader, None, None, None, None), [1, 2, 3, 4, 5]);
    assert_eq!(reader.read_timestamps().unwrap()["/a"], [1, 2, 3, 4, 5]);
    let infos = (1..=5).map(|log_time| MessageInfo {
        log_time,
        size: 1,
        stamp: Stamp::None,
    });
    assert_eq!(
        reader.read_message_infos(false).unwrap()["/a"],
        infos.collect::<Vec<_>>()
    );
    assert!(reader.read_messages("/c").is_err());

    // IDs of `/a` are different between files
    let messages = reader.read_messages("/a").unwrap();
    let id = reader.topics().unwrap()[0].id;
    assert!(messages.iter().all(|message| message.topic_id == id));
}

#[test]
fn test_read_messages_range() {
    let dir = tempfile::tempdir().unwrap();
    write_split_bag(dir.path());
    let reader = create_reader(dir.path()).unwrap();

    // compare all combinations with the simple implementation
    let bounds = || std::iter::once(None).chain((0..=6).map(Some));
    let numbers = || std::iter::once(None).chain((0..=6).map(Some));
    for since in bounds() {
        for until in bounds() {
            for limit in numbers() {
                for offset in numbers() {
                    let expected: Vec<u64> = (1..=5)
                        .filter(|time| since.is_none_or(|since| *time >= since))
                        .filter(|time| until.is_none_or(|until| *time <= until))
                        .skip(offset.unwrap_or(0))
                        .take(limit.unwrap_or(usize::MAX))
                        .collect();
                    assert_eq!(
                        times(reader.as_ref(), since, until, limit, offset),
                        expected,
                        "{since:?} {until:?} {limit:?} {offset:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn test_paths_including_directory() {
    let dir = tempfile::tempdir().unwrap();
    write_mcap(&dir.path().join("foo_0.mcap"), &[("/a", 1)]);
    write_metadata(dir.path(), &["foo/foo_0.mcap"]);
    let reader = create_reader(dir.path()).unwrap();
    assert_eq!(times(reader.as_ref(), None, None, None, None), [1]);
}

#[test]
fn test_without_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let error = to_error(create_reader(dir.path()));
    assert_eq!(error, "No bag files in the directory");

    write_mcap(&dir.path().join("0.mcap"), &[("/a", 1)]);
    let reader = create_reader(dir.path()).unwrap();
    assert_eq!(times(reader.as_ref(), None, None, None, None), [1]);

    write_mcap(&dir.path().join("1.mcap"), &[("/a", 2)]);
    let error = to_error(create_reader(dir.path()));
    assert!(error.starts_with("metadata.yaml is missing"), "{error}");
}

#[test]
fn test_invalid_metadata() {
    let dir = tempfile::tempdir().unwrap();

    write_metadata(dir.path(), &["missing.mcap"]);
    let error = to_error(create_reader(dir.path()));
    assert!(
        error.starts_with("missing.mcap in metadata.yaml"),
        "{error}"
    );

    fs::write(dir.path().join("metadata.yaml"), "").unwrap();
    let error = to_error(create_reader(dir.path()));
    assert!(
        error.contains("`relative_file_paths` is missing"),
        "{error}"
    );
}

#[test]
fn test_compressed_file() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("foo_0.mcap.zstd"), "").unwrap();
    write_metadata(dir.path(), &["foo_0.mcap.zstd"]);
    let error = to_error(create_reader(dir.path()));
    assert!(error.contains("`zstd -d <FILE> -o <OUTPUT>`"), "{error}");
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
    write_split_bag(dir.path());
    let reader = create_reader(dir.path()).unwrap();
    let reader = reader.as_ref();

    let visited = visit(reader, &["/a", "/b"], Some(2), Some(4), 9);
    assert_eq!(
        visited,
        [
            ("/a".to_string(), 2),
            ("/b".to_string(), 3),
            ("/a".to_string(), 3),
            ("/a".to_string(), 4)
        ]
    );
    // files out of the range are skipped, but not the ones partially in it
    for since in 0..=6 {
        for until in 0..=6 {
            let expected: Vec<_> = (since.max(1)..=until.min(5))
                .map(|time| ("/a".to_string(), time))
                .collect();
            let visited = visit(reader, &["/a"], Some(since), Some(until), 9);
            assert_eq!(visited, expected, "{since} {until}");
        }
    }
    // the next files are not read after stopping
    let visited = visit(reader, &["/a"], None, None, 1);
    assert_eq!(visited, [("/a".to_string(), 1)]);
}
