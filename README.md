# rospeek

<div align="center">
    <img src="./docs/assets/icon.png" alt="icon" width="40%"/>
</div>

`rospeek` is a blazing-fast, cross-platform ROS 2 bag analyzer written in Rust.

## Features

- Cross-platform -- Works on Linux, macOS, and Windows
- Format support -- ROS 2 `.db3`, `.mcap`
- No ROS 2 environment required -- Decodes messages with the definitions embedded in bags

### Limitations

The following messages cannot be decoded, while `info` and `show` are still available:

- Messages in `.db3` recorded by ROS 2 Humble or older, which has no embedded definitions
- Empty message types such as `std_msgs/msg/Empty`, whose definitions are recorded as empty
- Messages including `wstring`

## Benchmark

| Command                                                 | rospeek | ROS 2 Jazzy |              |
| ------------------------------------------------------- | ------: | ----------: | -----------: |
| `info`                                                  | 0.005 s |     0.180 s | ~36x faster  |
| `dump` `/localization/kinematic_state` (2,828 messages) | 0.489 s |     0.943 s | ~1.9x faster |
| `dump` `/tf` (2,838 messages)                           | 0.478 s |     0.700 s | ~1.5x faster |
| `dump` `/diagnostics` (34,579 messages)                 | 0.798 s |     4.175 s | ~5.2x faster |

- Median execution time for a 325 MiB `.mcap` (zstd, 211 topics, 214,065 messages) with warm page cache. `.db3` is not measured.
- `info` is compared with `ros2 bag info`, which includes about 0.15 s to start the `ros2` command.
- `dump` is compared with a Python script using `rosbag2_py` and `rclpy` that writes the same JSON, since `ros2 bag` has no equivalent command.
- `info` is fast for `.mcap` with a summary section. Otherwise, all messages are scanned once.

## Quick Start

### Build

```bash
git clone https://github.com/ktro2828/rosbag2peek.git
cd rosbag2peek
cargo build --release
```

### Install CLI

```bash
cargo install --path crates/rospeek-cli
```

Then, you can refer to usage of CLI with `rospeek -h`.

#### 1. Show Bag Information and List Topics

This command shows overviews of a bag file, similar to `ros2 bag info`:

```bash
rospeek info <BAG_FILE>
```

#### 2. List Topic Messages

This command shows the timestamp and size of serialized messages:

```bash
rospeek show <BAG_FILE> -t <TOPIC_NAME> [-c <COUNT>] [--offset <OFFSET>]
```

#### 3. Decode Topic Messages and Dump into JSON/CSV

This command decodes topic messages and dumps them into JSON or CSV format.

```bash
rospeek dump <BAG_FILE> -t <TOPIC_NAME> [-f json|csv]
```

The output file is saved with the filename that separates the topic namespace by dots.

For example, the following command dumps `/foo/bar` into `foo.bar.json`:

```bash
rospeek dump <BAG_FILE> -t /foo/bar -f json
```

You can also dump messages between two timestamps in nanoseconds:

```bash
rospeek dump <BAG_FILE> -t /foo/bar -f json --since 1640995200000000000 --until 1640995260000000000
```

`--limit` and `--offset` are also available to dump a part of messages:

```bash
rospeek dump <BAG_FILE> -t /foo/bar -f json --limit 100 --offset 200
```

#### 4. Spawn GUI

This command spawns a GUI application for visualizing bag files:

```bash
rospeek app
```
