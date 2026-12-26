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

/// Write a bag whose `/a` has messages every 100 ms, but not between 2 s and 5 s.
fn write_bag_with_gap(dir: &Path) {
    let path = dir.join("gap.mcap");
    let mut writer = mcap::Writer::new(File::create(&path).unwrap()).unwrap();
    let schema_id = writer
        .add_schema("std_msgs/msg/UInt8", "ros2msg", b"uint8 data")
        .unwrap();
    for topic in ["/a", "/b"] {
        let channel_id = writer
            .add_channel(schema_id, topic, "cdr", &BTreeMap::new())
            .unwrap();
        for ms in (0..10_000).step_by(100) {
            if topic == "/a" && (2_000..5_000).contains(&ms) {
                continue;
            }
            let header = MessageHeader {
                channel_id,
                sequence: 0,
                log_time: ms * 1_000_000,
                publish_time: ms * 1_000_000,
            };
            writer
                .write_to_known_channel(&header, b"\x00\x01\x00\x00\x00")
                .unwrap();
        }
    }
    writer.finish().unwrap();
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
    for args in [&["info", &bag][..], &["info", &bag, "--json"]] {
        assert_quiet_success(&run_with_closed_stdout(args, dir.path()));
    }
}

#[test]
fn test_show_with_closed_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let bag = write_bag(dir.path());
    let args = ["show", &bag, "--topic", TOPIC];
    assert_quiet_success(&run_with_closed_stdout(&args, dir.path()));
    let args = [&args[..], &["--where", "data == hi"]].concat();
    assert_quiet_success(&run_with_closed_stdout(&args, dir.path()));
}

#[test]
fn test_dump_with_closed_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let bag = write_bag(dir.path());
    let args = ["dump", &bag, "--topic", TOPIC];
    let output = run_with_closed_stdout(&args, dir.path());
    assert!(output.status.success(), "{output:?}");
    let json = fs::read_to_string(dir.path().join("test_topic.json")).unwrap();
    assert!(json.contains("\"hi\""), "{json}");

    for format in ["json", "csv"] {
        let args = ["dump", &bag, "--topic", TOPIC, "-o", "-", "-f", format];
        assert_quiet_success(&run_with_closed_stdout(&args, dir.path()));
    }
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
fn test_dump_fields() {
    let dir = tempfile::tempdir().unwrap();
    write_bag(dir.path());
    let args = ["dump", "test.mcap", "-t", TOPIC, "-f", "csv", "--fields"];

    let output = run(&[&args[..], &["data"]].concat(), dir.path());
    assert_eq!(output.status.code(), Some(0));
    let csv = dir.path().join("test_topic.csv");
    assert!(fs::read_to_string(&csv).unwrap().starts_with("data\n"));
    fs::remove_file(&csv).unwrap();

    let output = run(&[&args[..], &["data", "--log-time"]].concat(), dir.path());
    assert_eq!(output.status.code(), Some(0));
    let text = fs::read_to_string(&csv).unwrap();
    assert!(text.starts_with("log_time,data\n1,"), "{text}");
    fs::remove_file(&csv).unwrap();

    let output = run(&[&args[..], &["data,dat"]].concat(), dir.path());
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "error: Field not found: dat, fields of std_msgs/msg/String are: data\n"
    );
    assert!(!csv.exists());
}

#[test]
fn test_dump_where() {
    let dir = tempfile::tempdir().unwrap();
    write_bag(dir.path());
    let args = ["dump", "test.mcap", "-t", TOPIC, "--where", "data == hi"];

    for (more, count) in [(&[][..], 1), (&["--where", "data != 'hi'"], 0)] {
        let output = run(&[&args[..], more].concat(), dir.path());
        assert_eq!(output.status.code(), Some(0));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.starts_with(&format!("Dumped {count} ")), "{stderr}");
        let json = fs::read_to_string(dir.path().join("test_topic.json")).unwrap();
        assert_eq!(json.contains("\"hi\""), count == 1, "{json}");
    }

    let output = run(&[&args[..5], &["data > hi"]].concat(), dir.path());
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "error: Invalid operator in `data > hi`, use == or != for string\n"
    );
}

#[test]
fn test_dump_output() {
    let dir = tempfile::tempdir().unwrap();
    write_bag(dir.path());
    let dump = |args: &[&str]| {
        let args = [&["dump", "test.mcap", "-t", TOPIC], args].concat();
        let output = run(&args, dir.path());
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    let count_files = || fs::read_dir(dir.path()).unwrap().count();
    let json = "[\n  {\n    \"data\": \"hi\"\n  }\n]";
    let csv = "data\n\"\"\"hi\"\"\"\n";

    // only messages are written into stdout
    assert_eq!(dump(&["-o", "-"]), (0, format!("{json}\n"), String::new()));
    let args = ["-o", "-", "-f", "csv"];
    assert_eq!(dump(&args), (0, csv.to_string(), String::new()));
    let (code, stdout, stderr) = dump(&["-o", "-", "--fields", "foo"]);
    assert_eq!((code, stdout.as_str()), (1, ""));
    assert!(stderr.starts_with("error: Field not found"), "{stderr}");
    assert_eq!(count_files(), 1);

    // the format is chosen by the extension, unless it is specified
    for (args, path, expected) in [
        (&["-o", "a.csv"][..], "a.csv", csv),
        (&["-o", "a.CSV"], "a.CSV", csv),
        (&["-o", "a.txt"], "a.txt", json),
        (&["-o", "b.json", "-f", "csv"], "b.json", csv),
        (&[], "test_topic.json", json),
    ] {
        let status = format!("Dumped 1 message into {path}\n");
        assert_eq!(dump(args), (0, String::new(), status));
        assert_eq!(fs::read_to_string(dir.path().join(path)).unwrap(), expected);
    }

    let (code, _, stderr) = dump(&["-o", "missing/a.json"]);
    assert_eq!(code, 1);
    assert!(
        stderr.starts_with("error: failed to create missing/a.json: "),
        "{stderr}"
    );

    // bags are never overwritten
    let bag = fs::read(dir.path().join("test.mcap")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("test.mcap", dir.path().join("link.json")).unwrap();
    for path in ["test.mcap", "new.DB3", "link.json"] {
        if path == "link.json" && !cfg!(unix) {
            continue;
        }
        let error = format!("error: cannot write messages into a bag file: {path}\n");
        assert_eq!(dump(&["-o", path]), (1, String::new(), error));
    }
    assert_eq!(fs::read(dir.path().join("test.mcap")).unwrap(), bag);
}

#[test]
fn test_show() {
    let dir = tempfile::tempdir().unwrap();
    write_logs(dir.path());
    let show = |args: &[&str]| {
        let output = run(&[&["show", "logs.mcap", "-t"], args].concat(), dir.path());
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    let clean = |args: &[&str]| {
        let (code, stdout, stderr) = show(args);
        assert_eq!((code, stderr.as_str()), (0, ""));
        stdout
    };

    let first = "[0] 1970-01-01 00:00:00.000000001 UTC, 22 bytes\n";
    let second = "[1] 1970-01-01 00:00:00.000000005 UTC, 22 bytes\n";
    let (motor, stopped) = (
        "data: \"Motor\\nstarted\"\n\n",
        "data: \"motor stopped\"\n\n",
    );
    assert_eq!(clean(&["/b"]), [first, motor, second, stopped].concat());
    assert_eq!(clean(&["/b", "--brief"]), [first, second].concat());
    assert_eq!(clean(&["/b", "--count", "1"]), [first, motor].concat());
    assert_eq!(clean(&["/b", "--limit", "0"]), "");
    // the index can be passed to `--offset`
    assert_eq!(clean(&["/b", "--offset", "1"]), [second, stopped].concat());
    assert_eq!(clean(&["/b", "--offset", "2"]), "");
    assert_eq!(
        clean(&["/b", "--until", "+1ns", "--fields", "data"]),
        [first, motor].concat()
    );

    // messages are counted after filtering
    let matched = second.replace("[1]", "[0]");
    let condition = ["/b", "--where", "data == 'motor stopped'"];
    assert_eq!(clean(&condition), [&matched, stopped].concat());
    assert_eq!(clean(&[&condition[..], &["--brief"]].concat()), matched);
    assert_eq!(clean(&[&condition[..], &["--offset", "1"]].concat()), "");

    // the time and size are still available without the definition
    let undefined = "[0] 1970-01-01 00:00:00.000000002 UTC, 14 bytes\n";
    let (code, stdout, stderr) = show(&["/undefined"]);
    assert_eq!((code, stdout.as_str()), (0, undefined));
    assert!(
        stderr.starts_with("warning: /undefined cannot be decoded: "),
        "{stderr}"
    );
    assert_eq!(clean(&["/undefined", "--brief"]), undefined);
    for args in [
        ["/undefined", "--fields", "a"],
        ["/undefined", "--where", "a == 1"],
    ] {
        let (code, stdout, stderr) = show(&args);
        assert_eq!((code, stdout.as_str()), (1, ""));
        assert!(stderr.starts_with("error: No definition"), "{stderr}");
    }
    let (code, _, stderr) = show(&["/b", "--fields", "foo"]);
    assert_eq!(code, 1);
    assert!(
        stderr.starts_with("error: Field not found: foo"),
        "{stderr}"
    );
}

#[test]
fn test_info() {
    let dir = tempfile::tempdir().unwrap();
    write_logs(dir.path());
    let info = |args: &[&str]| {
        let output = run(&[&["info", "logs.mcap"], args].concat(), dir.path());
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };

    let text = info(&[]);
    let (overview, table) = text.split_once("\n\n").unwrap();
    for line in [
        "Path:      logs.mcap",
        "Format:    MCAP",
        "Start:     1970-01-01 00:00:00.000000001 UTC",
        "End:       1970-01-01 00:00:00.000000005 UTC",
        "Messages:  6",
        "Topics:    4",
    ] {
        assert!(overview.lines().any(|it| it == line), "{overview}");
    }
    assert_eq!(
        table,
        "Topic           Count  Type\n\
         /a                  2  std_msgs/msg/String\n\
         /b                  2  std_msgs/msg/String\n\
         /number             1  std_msgs/msg/UInt8\n\
         /undefined          1  foo_msgs/msg/Foo\n"
    );

    let names = |args: &[&str]| {
        let json = info(&[args, &["--json"]].concat());
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        // the numbers are of the whole bag
        assert_eq!(
            (&value["message_count"], &value["topic_count"]),
            (&6.into(), &4.into())
        );
        let topics = value["topics"].as_array().unwrap().iter();
        topics
            .map(|topic| topic["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&[]), ["/a", "/b", "/number", "/undefined"]);
    assert_eq!(
        names(&["--sort", "type"]),
        ["/undefined", "/a", "/b", "/number"]
    );
    assert_eq!(
        names(&["--sort", "count"]),
        ["/a", "/b", "/number", "/undefined"]
    );
    // names and types are searched
    assert_eq!(names(&["--filter", "UINT"]), ["/number"]);
    assert_eq!(names(&["--filter", "/b"]), ["/b"]);
    assert_eq!(names(&["--filter", "nothing"]), [""; 0]);
    assert!(info(&["--filter", "string"]).contains("Topics:    2 of 4\n"));
    assert!(info(&["--filter", "nothing"]).ends_with("Topics:    0 of 4\n"));
}

#[test]
fn test_info_json() {
    let dir = tempfile::tempdir().unwrap();
    let bag = write_bag(dir.path());
    let output = run(&["info", "test.mcap", "--json"], dir.path());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        value,
        serde_json::json!({
            "path": "test.mcap",
            "format": "mcap",
            "size_bytes": fs::metadata(bag).unwrap().len(),
            "duration_sec": 0.0,
            "start_time": "1970-01-01T00:00:00.000000001Z",
            "end_time": "1970-01-01T00:00:00.000000001Z",
            "start_ns": 1,
            "end_ns": 1,
            "message_count": 1,
            "topic_count": 1,
            "topics": [{
                "name": TOPIC,
                "type": "std_msgs/msg/String",
                "message_count": 1,
                "serialization_format": "cdr",
            }],
        })
    );

    // times are unknown without messages
    let path = dir.path().join("empty.mcap");
    mcap::Writer::new(File::create(path).unwrap())
        .unwrap()
        .finish()
        .unwrap();
    let output = run(&["info", "empty.mcap", "--json"], dir.path());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        (&value["start_time"], &value["start_ns"]),
        (&().into(), &().into())
    );
    let output = run(&["info", "empty.mcap"], dir.path());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Start:     -\n"));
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

#[test]
fn test_check() {
    let dir = tempfile::tempdir().unwrap();
    write_bag_with_gap(dir.path());

    let output = run(&["check", "gap.mcap"], dir.path());
    assert_eq!(output.status.code(), Some(1));
    let expected = "\
Topic      Count  Rate [Hz]  Jitter [ms]  Max gap [s]        Size   Share     Bandwidth  Status
/a            70       6.97       358.53        3.100       350 B   41.2%        35 B/s  PROBLEM
/b           100      10.00         0.00        0.100       500 B   58.8%        51 B/s  ok

/a: no messages for 3.100 s from 1970-01-01 00:00:01.900
1 problem found
";
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);

    let output = run(&["check", "gap.mcap", "--sort", "size"], dir.path());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let topics: Vec<_> = stdout
        .lines()
        .skip(1)
        .take(2)
        .map(|line| &line[..2])
        .collect();
    assert_eq!(topics, ["/b", "/a"]);

    for (args, code) in [
        (&["--topic", "/b"][..], 0),
        (&["--topic", "/c"], 1),
        (&["--max-gap", "4"], 0),
        (&["--topic", "/b", "--expect-rate", "/b=10"], 0),
        (&["--topic", "/b", "--expect-rate", "/b=12"], 1),
        (
            &[
                "--topic",
                "/b",
                "--expect-rate",
                "/b=12",
                "--rate-tolerance",
                "20",
            ],
            0,
        ),
        (&["--expect-rate", "/b"], 2),
        (&["--max-gap", "0"], 2),
    ] {
        let output = run(&[&["check", "gap.mcap"], args].concat(), dir.path());
        assert_eq!(output.status.code(), Some(code), "{args:?}");
    }

    // it is distinguished from problems of the bag
    let output = run(&["check", "missing.mcap"], dir.path());
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn test_check_colors() {
    let dir = tempfile::tempdir().unwrap();
    write_bag_with_gap(dir.path());
    let check = |envs: &[(&str, &str)]| {
        let output = Command::new(env!("CARGO_BIN_EXE_rospeek"))
            .args(["check", "gap.mcap"])
            .current_dir(dir.path())
            .env_remove("NO_COLOR")
            .env_remove("CLICOLOR_FORCE")
            .envs(envs.iter().copied())
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    };

    let plain = check(&[]);
    assert!(!plain.contains('\x1b'), "{plain:?}");

    let colored = check(&[("CLICOLOR_FORCE", "1")]);
    let red = |text: &str| format!("\x1b[1m\x1b[31m{text}\x1b[0m");
    for text in ["/a   ", "      3.100", "PROBLEM", "1 problem found"] {
        assert!(colored.contains(&red(text)), "{text}: {colored:?}");
    }
    assert!(colored.contains("\n\x1b[1m/a\x1b[0m: "), "{colored:?}");
    assert!(colored.contains("\n/b "), "{colored:?}");
    assert!(colored.contains("\x1b[32mok\x1b[0m"), "{colored:?}");
    // colors do not change the layout
    let removed = ["\x1b[0m", "\x1b[1m", "\x1b[31m", "\x1b[32m"]
        .iter()
        .fold(colored, |text, code| text.replace(code, ""));
    assert_eq!(removed, plain);
}

#[test]
fn test_check_empty_bag() {
    let dir = tempfile::tempdir().unwrap();
    let file = File::create(dir.path().join("empty.mcap")).unwrap();
    mcap::Writer::new(file).unwrap().finish().unwrap();
    let output = run(&["check", "empty.mcap"], dir.path());
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("The bag has no messages"), "{stdout}");
}

#[test]
fn test_check_with_clock_ahead() {
    // the clock of the publisher of `/b` is 2 seconds ahead
    let dir = tempfile::tempdir().unwrap();
    let mut writer = mcap::Writer::new(File::create(dir.path().join("a.mcap")).unwrap()).unwrap();
    for (topic, ahead) in [("/a", 0), ("/b", 2_000)] {
        let channel_id = writer
            .add_channel(0, topic, "cdr", &BTreeMap::new())
            .unwrap();
        for ms in (0..10_000).step_by(100) {
            let header = MessageHeader {
                channel_id,
                sequence: 0,
                log_time: ms * 1_000_000,
                publish_time: (ms + ahead) * 1_000_000,
            };
            writer.write_to_known_channel(&header, &[0; 5]).unwrap();
        }
    }
    writer.finish().unwrap();
    // a directory must also use the time of the recording
    for bag in ["a.mcap", "."] {
        let output = run(&["check", bag], dir.path());
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.code(), Some(0), "{stdout}");
    }
}

#[test]
fn test_check_bag_without_duration() {
    // neither the share nor the bandwidth can be calculated
    let dir = tempfile::tempdir().unwrap();
    let mut writer = mcap::Writer::new(File::create(dir.path().join("a.mcap")).unwrap()).unwrap();
    let channel_id = writer
        .add_channel(0, "/a", "cdr", &BTreeMap::new())
        .unwrap();
    let header = MessageHeader {
        channel_id,
        sequence: 0,
        log_time: 1,
        publish_time: 1,
    };
    writer.write_to_known_channel(&header, &[]).unwrap();
    writer.finish().unwrap();

    let output = run(&["check", "a.mcap"], dir.path());
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let row: Vec<_> = stdout.lines().nth(1).unwrap().split_whitespace().collect();
    assert_eq!(
        row,
        [
            "/a", "1", "-", "-", "-", "0", "B", "-", "-", "not", "periodic"
        ]
    );
}

#[test]
fn test_check_delay() {
    let dir = tempfile::tempdir().unwrap();
    let mut writer = mcap::Writer::new(File::create(dir.path().join("a.mcap")).unwrap()).unwrap();
    let definition = b"builtin_interfaces/Time stamp";
    let schema = writer
        .add_schema("foo_msgs/msg/Foo", "ros2msg", definition)
        .unwrap();
    let schema_b = writer
        .add_schema("foo_msgs/msg/Bar", "ros2msg", b"int32 x")
        .unwrap();
    for (topic, schema) in [("/a", schema), ("/b", schema_b)] {
        let channel_id = writer
            .add_channel(schema, topic, "cdr", &BTreeMap::new())
            .unwrap();
        // recorded at 1 s, and stamped at 0.75 s
        let header = MessageHeader {
            channel_id,
            sequence: 0,
            log_time: 1_000_000_000,
            publish_time: 1_000_000_000,
        };
        let mut data = vec![0, 1, 0, 0, 0, 0, 0, 0];
        data.extend(750_000_000u32.to_le_bytes());
        writer.write_to_known_channel(&header, &data).unwrap();
    }
    writer.finish().unwrap();

    let expected = "
Topic  Min delay [ms]     Median [ms]        Max [ms]  Backward    Not set  Unreadable
/a             250.00          250.00          250.00         0          0           0
Not checked, no stamps: /b

";
    for (args, code, result) in [
        (&["--delay"][..], 0, "No problems found\n"),
        (&["--max-delay", "0.3"], 0, "No problems found\n"),
        (
            &["--max-delay", "0.2"],
            1,
            "/a: too long delay in 1 message, up to 0.250 s\n1 problem found\n",
        ),
    ] {
        let output = run(&[&["check", "a.mcap"], args].concat(), dir.path());
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.ends_with(&format!("{expected}{result}")), "{stdout}");
        assert_eq!(output.status.code(), Some(code));
    }
}

#[test]
fn test_check_unreadable_delay() {
    // the definition is not embedded, so that it is unknown whether messages have stamps
    let dir = tempfile::tempdir().unwrap();
    let mut writer = mcap::Writer::new(File::create(dir.path().join("a.mcap")).unwrap()).unwrap();
    let channel_id = writer
        .add_channel(0, "/a", "cdr", &BTreeMap::new())
        .unwrap();
    let header = MessageHeader {
        channel_id,
        sequence: 0,
        log_time: 1,
        publish_time: 1,
    };
    writer.write_to_known_channel(&header, &[0; 12]).unwrap();
    writer.finish().unwrap();

    let args = ["check", "a.mcap", "--topic", "/a", "--max-delay", "0.2"];
    let output = run(&args, dir.path());
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("/a: delay of 1 message is unknown"),
        "{stdout}"
    );
    // it does not matter unless the delay is checked
    let output = run(&args[..4], dir.path());
    assert_eq!(output.status.code(), Some(0));
}

/// Write a bag whose messages are pairs of the topic and the time. `/undefined` has no definition.
fn write_logs(dir: &Path) -> String {
    let path = dir.join("logs.mcap");
    let mut writer = mcap::Writer::new(File::create(&path).unwrap()).unwrap();
    let mut channels = BTreeMap::new();
    for (topic, type_name, definition) in [
        ("/a", "std_msgs/msg/String", "string data"),
        ("/b", "std_msgs/msg/String", "string data"),
        ("/number", "std_msgs/msg/UInt8", "uint8 data"),
        ("/undefined", "foo_msgs/msg/Foo", ""),
    ] {
        let schema_id = writer
            .add_schema(type_name, "ros2msg", definition.as_bytes())
            .unwrap();
        let channel_id = writer
            .add_channel(schema_id, topic, "cdr", &BTreeMap::new())
            .unwrap();
        channels.insert(topic, channel_id);
    }
    for (topic, log_time, text) in [
        ("/b", 1, "Motor\nstarted"),
        ("/number", 2, "motor"),
        ("/undefined", 2, "motor"),
        ("/a", 3, "motor"),
        ("/a", 4, "battery"),
        ("/b", 5, "motor stopped"),
    ] {
        let header = MessageHeader {
            channel_id: channels[topic],
            sequence: 0,
            log_time,
            publish_time: log_time,
        };
        let size = (text.len() as u32 + 1).to_le_bytes();
        let data = [&[0, 1, 0, 0], &size[..], text.as_bytes(), &[0]].concat();
        writer.write_to_known_channel(&header, &data).unwrap();
    }
    writer.finish().unwrap();
    path.to_str().unwrap().to_string()
}

#[test]
fn test_search() {
    let dir = tempfile::tempdir().unwrap();
    let bag = write_logs(dir.path());
    let search = |args: &[&str]| {
        let output = run(&[&["search", &bag], args].concat(), dir.path());
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };

    // in the order of time, not of topics
    let (code, stdout, stderr) = search(&["motor"]);
    assert_eq!(
        stdout,
        "1 /b data: Motor\\nstarted\n3 /a data: motor\n5 /b data: motor stopped\n"
    );
    // topics that cannot be searched are not ignored silently
    assert_eq!(code, 0);
    assert!(
        stderr.starts_with("warning: /undefined was not fully searched: No definition"),
        "{stderr}"
    );
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert_eq!(search(&["motor", "-t", "/undefined"]).0, 1);

    let clean = |args: &[&str]| {
        let (code, stdout, stderr) = search(args);
        assert_eq!((code, stderr.as_str()), (0, ""));
        stdout
    };
    assert_eq!(clean(&["motor", "-t", "/a"]), "3 /a data: motor\n");
    assert_eq!(
        clean(&[
            "motor", "-t", "/a", "-t", "/b", "--since", "3", "--until", "4"
        ]),
        "3 /a data: motor\n"
    );
    // the bag starts at 1 ns
    assert_eq!(
        clean(&[
            "motor", "-t", "/a", "-t", "/b", "--since", "+2ns", "--until", "+3ns"
        ]),
        "3 /a data: motor\n"
    );
    assert_eq!(
        clean(&["motor", "-t", "/b", "--limit", "1"])
            .lines()
            .count(),
        1
    );
    assert_eq!(clean(&["motor", "-t", "/b", "--limit", "0"]), "");
    assert_eq!(clean(&["nothing", "-t", "/a"]), "");

    let (code, _, stderr) = search(&["motor", "-t", "/c"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("topic not found: /c"), "{stderr}");
}

#[test]
fn test_time_range() {
    let dir = tempfile::tempdir().unwrap();
    // messages every 100 ms from the Unix epoch
    write_bag_with_gap(dir.path());

    for (since, until, expected) in [
        ("200000000", "400000000", 3),
        ("1970-01-01T00:00:00.2Z", "1970-01-01T09:00:00.4+09:00", 3),
        ("1970-01-01 00:00:00.200", "+400ms", 3),
        ("+9.5s", "+1m", 5),
    ] {
        let args = [
            "dump", "gap.mcap", "-t", "/b", "--since", since, "--until", until,
        ];
        let output = run(&args, dir.path());
        assert!(output.status.success(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.starts_with(&format!("Dumped {expected} ")),
            "{since} {until}: {stderr}"
        );
    }

    // the file of the last dump is not overwritten
    let last = fs::read(dir.path().join("b.json")).unwrap();
    let args = [
        "dump",
        "gap.mcap",
        "-t",
        "/b",
        "--since",
        "+3s",
        "--until",
        "1970-01-01T00:00:02Z",
    ];
    assert_error(
        &run(&args, dir.path()),
        "error: --since (1970-01-01 00:00:03.000 UTC) is later than --until (1970-01-01 00:00:02.000 UTC)\n",
    );
    assert_eq!(fs::read(dir.path().join("b.json")).unwrap(), last);

    let args = ["dump", "gap.mcap", "-t", "/b", "--since", "10s"];
    let output = run(&args, dir.path());
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("such as +10s"));
}
