use mcap::records::MessageHeader;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::Path,
    process::{Command, Output, Stdio},
};

const TOPIC: &str = "/test_topic";

/// Write a bag that has a message of `std_msgs/msg/String`, and return its path.
fn write_bag(dir: &Path) -> String {
    let path = dir.join("test.mcap");
    let mut writer = mcap::Writer::new(File::create(&path).unwrap()).unwrap();
    let schema_id = writer
        .add_schema("std_msgs/msg/String", "ros2msg", b"string data")
        .unwrap();
    let channel_id = writer
        .add_channel(schema_id, TOPIC, "cdr", &BTreeMap::new())
        .unwrap();
    let header = MessageHeader {
        channel_id,
        sequence: 0,
        log_time: 1,
        publish_time: 1,
    };
    // CDR header, length of the string including NUL, and the string
    let data = b"\x00\x01\x00\x00\x03\x00\x00\x00hi\x00";
    writer.write_to_known_channel(&header, data).unwrap();
    writer.finish().unwrap();
    path.to_str().unwrap().to_string()
}

/// Run the command with stdout whose reader is already closed, like `rospeek ... | head`.
fn run_with_closed_stdout(args: &[&str], dir: &Path) -> Output {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);

    Command::new(env!("CARGO_BIN_EXE_rospeek"))
        .args(args)
        .current_dir(dir)
        .stdout(writer)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
        .wait_with_output()
        .unwrap()
}

fn assert_quiet_success(output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{}: {stderr}", output.status);
    assert_eq!(stderr, "");
}

#[test]
fn test_info_with_closed_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let bag = write_bag(dir.path());
    assert_quiet_success(&run_with_closed_stdout(&["info", &bag], dir.path()));
}

#[test]
fn test_show_with_closed_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let bag = write_bag(dir.path());
    let args = ["show", &bag, "--topic", TOPIC];
    assert_quiet_success(&run_with_closed_stdout(&args, dir.path()));
}

#[test]
fn test_dump_with_closed_stdout() {
    // the file must be written even if nobody reads the progress
    let dir = tempfile::tempdir().unwrap();
    let bag = write_bag(dir.path());
    let args = ["dump", &bag, "--topic", TOPIC];
    assert_quiet_success(&run_with_closed_stdout(&args, dir.path()));
    let json = fs::read_to_string(dir.path().join("test_topic.json")).unwrap();
    assert!(json.contains("\"hi\""), "{json}");
}

fn run(args: &[&str], dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rospeek"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn assert_error(output: &Output, expected: &str) {
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    assert_eq!(String::from_utf8_lossy(&output.stderr), expected);
}

#[test]
fn test_unknown_topic() {
    let dir = tempfile::tempdir().unwrap();
    write_bag(dir.path());
    for command in ["show", "dump"] {
        let output = run(&[command, "test.mcap", "-t", "/test_topc"], dir.path());
        assert_error(
            &output,
            "error: topic not found: /test_topc\n\n  \
             Did you mean `/test_topic`?\n  \
             Run `rospeek info test.mcap` to list all topics.\n",
        );
    }
}

#[test]
fn test_missing_bag() {
    let dir = tempfile::tempdir().unwrap();
    for bag in ["missing.mcap", "missing.db3"] {
        let output = run(&["info", bag], dir.path());
        assert_eq!(output.status.code(), Some(1));
        // the rest of the message depends on the OS
        let stderr = String::from_utf8_lossy(&output.stderr);
        let expected = format!("error: failed to open {bag}: ");
        assert!(stderr.starts_with(&expected), "{stderr}");
        assert!(!dir.path().join(bag).exists());
    }
}

#[test]
fn test_unsupported_bag() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("test.txt"), "").unwrap();
    assert_error(
        &run(&["info", "test.txt"], dir.path()),
        "error: failed to open test.txt: Unsupported bag format, expected .mcap or .db3\n",
    );
}
