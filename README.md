<div align="center">

<img src="./docs/assets/icon.png" alt="rospeek icon" width="200"/>

# rospeek

**⚡ A blazing-fast, cross-platform ROS 2 bag analyzer written in Rust 🦀**

[![build-and-test](https://github.com/ktro2828/rosbag2peek/actions/workflows/build-and-test.yml/badge.svg?branch=main)](https://github.com/ktro2828/rosbag2peek/actions/workflows/build-and-test.yml)
![Rust](https://img.shields.io/badge/Rust-2024_edition-6a4ce2?logo=rust)
![Bag formats](https://img.shields.io/badge/bag-.mcap_%7C_.db3-6a4ce2)

[✨ Features](#-features) • [📊 Benchmark](#-benchmark) • [📦 Installation](#-installation) • [🚀 Usage](#-usage) • [🚧 Limitations](#-limitations)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/gui-dark.png">
  <img src="./docs/assets/gui-light.png" alt="GUI of rospeek, which shows a message of /odom that matches a condition, a plot of its position, and the timeline of all topics with gaps in red" width="820"/>
</picture>

</div>

## ✨ Features

<table>
  <tr>
    <td align="center" width="33%"><h3>⚡</h3><b>Fast</b><br/>Shows the overview of a 325 MiB bag in 5 ms</td>
    <td align="center" width="33%"><h3>🔓</h3><b>No ROS 2 required</b><br/>Decodes messages with the definitions embedded in bags</td>
    <td align="center" width="33%"><h3>🎒</h3><b>Two formats</b><br/>Reads both <code>.mcap</code> and <code>.db3</code></td>
  </tr>
  <tr>
    <td align="center" width="33%"><h3>💾</h3><b>Export</b><br/>Dumps decoded messages into JSON or CSV</td>
    <td align="center" width="33%"><h3>💻</h3><b>CLI, TUI, and GUI</b><br/>Inspects messages in the terminal or in a desktop application</td>
    <td align="center" width="33%"><h3>🌍</h3><b>Cross-platform</b><br/>Works on Linux, macOS, and Windows</td>
  </tr>
</table>

## 📊 Benchmark

<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/benchmark-dark.svg">
    <img src="./docs/assets/benchmark-light.svg" alt="Execution time of rospeek and ROS 2 Jazzy. rospeek is 36x faster for info, and 1.5x to 5.2x faster for dump." width="820"/>
  </picture>
</div>

<details>
<summary>🔬 Results and conditions</summary>

| Command                                      | Messages | rospeek | ROS 2 Jazzy | Speedup |
| -------------------------------------------- | -------: | ------: | ----------: | ------: |
| `info`                                       |        - | 0.005 s |     0.180 s |     36x |
| `dump` `tf2_msgs/msg/TFMessage`              |    2,838 | 0.478 s |     0.700 s |    1.5x |
| `dump` `diagnostic_msgs/msg/DiagnosticArray` |   34,579 | 0.798 s |     4.175 s |    5.2x |

- Median execution time for a 325 MiB `.mcap` (zstd, 211 topics, 214,065 messages) with warm page cache. `.db3` is not measured.
- `info` is compared with `ros2 bag info`, which includes about 0.15 s to start the `ros2` command.
- `dump` is compared with a Python script using `rosbag2_py` and `rclpy` that writes the same JSON, since `ros2 bag` has no equivalent command.
- `info` is fast for `.mcap` with a summary section. Otherwise, all messages are scanned once.

</details>

## 📦 Installation

```bash
cargo install rospeek

# Without the GUI, for machines without a display
cargo install rospeek --no-default-features
```

To install the latest version from the source:

```bash
git clone https://github.com/ktro2828/rosbag2peek.git
cd rosbag2peek
cargo install --path crates/rospeek
```

## 🚀 Usage

| Command                               | Description                                      |
| ------------------------------------- | ------------------------------------------------ |
| [`rospeek info`](#-bag-overview)      | Show the overview of a bag and list topics       |
| [`rospeek show`](#-message-list)      | List the timestamp and size of messages          |
| [`rospeek dump`](#-decode-and-export) | Decode messages and dump them into JSON or CSV   |
| [`rospeek search`](#-search)          | Search string fields of all topics for a text    |
| [`rospeek check`](#-health-check)     | Check the rate and size of topics, and find gaps |
| [`rospeek tui`](#-tui)                | Browse a bag in the terminal                     |
| [`rospeek gui`](#-gui)                | Browse a bag in the GUI application              |

💡 Run `rospeek <COMMAND> -h` to see all options.

`<BAG>` is a `.mcap` or `.db3` file, or the directory made by `ros2 bag record`. Split files in the directory are read as one bag.

### 🔍 Bag overview

```console
$ rospeek info test.db3
File:             test.db3
Bag size:         0.000 GiB
Storage type:     Sqlite3
Duration:         0 s
Start:            1970-01-01 00:00:01
End:              1970-01-01 00:00:01
Topic Information:
   - Topic: /test_topic | Type: std_msgs/msg/String | Count: 1 | Serialization Format: cdr
```

### 📋 Message list

```console
$ rospeek show test.db3 -t /test_topic --count 1
[0] t = 1234567890 ns, 14 bytes
```

If the topic is not found, similar names are suggested:

```console
$ rospeek show test.db3 -t /test_topc
error: topic not found: /test_topc

  Did you mean `/test_topic`?
  Run `rospeek info test.db3` to list all topics.
```

### 💾 Decode and export

```bash
# Dump all messages of /foo/bar into foo.bar.json
rospeek dump <BAG> -t /foo/bar

# Dump into foo.bar.csv
rospeek dump <BAG> -t /foo/bar -f csv

# Dump only some fields, whose columns are in this order
rospeek dump <BAG> -t /odom -f csv --fields header.stamp,pose.pose.position.x,twist.twist.linear.x

# Add the recorded time in nanoseconds as `log_time`, which is the first column of CSV
rospeek dump <BAG> -t /cmd_vel -f csv --log-time

# Dump only messages that match all conditions
rospeek dump <BAG> -t /diagnostics --where "status.level >= 1" --where "status.name == motor"

# Dump messages between two timestamps in nanoseconds
rospeek dump <BAG> -t /foo/bar --since 1640995200000000000 --until 1640995260000000000

# Skip 200 messages and dump the next 100
rospeek dump <BAG> -t /foo/bar --offset 200 --limit 100
```

The output file is saved in the current directory, and named after the topic with its namespaces separated by dots.

`--fields` takes paths to fields separated by commas:

| Path              | Value                               |
| ----------------- | ----------------------------------- |
| `pose.position.x` | A field of a nested message         |
| `pose.position`   | All fields of a nested message      |
| `status[0].level` | A field of an element of an array   |
| `status.level`    | A field of all elements of an array |

In JSON, each message becomes an object with these paths as the keys. If an array is shorter than the index, the value is `null` in JSON and empty in CSV.

`--where` takes a path, an operator and a value. Quote the whole condition, since `>` and `<` have a meaning in the shell. Repeat it to add more conditions, all of which must match.

- Numbers can be compared with `==`, `!=`, `>=`, `<=`, `>` and `<`, while strings and booleans only with `==` and `!=`
- A condition on an array, such as `status.level >= 1`, matches if any element does. Each condition is checked separately, so different elements can match them
- NaN and infinity never match, since they are decoded as `null`
- `--offset` and `--limit` count only the messages that match

### 🔍 Search

```console
$ rospeek search robot_demo motor --limit 2
1767258000134944980 /diagnostics status[0].name: motor_driver
1767258001001747075 /diagnostics status[0].name: motor_driver
```

Each line is the time when the message was recorded in nanoseconds, the topic, and the field with its value, in the order of recording. The time can be passed to `--since` and `--until`, and the field to `--fields` and `--where`.

```bash
# Search only some topics
rospeek search <BAG> "timed out" -t /rosout -t /diagnostics

# Search messages between two timestamps in nanoseconds
rospeek search <BAG> motor --since 1640995200000000000 --until 1640995260000000000
```

- All string fields are searched, but not numbers. Use [`dump --where`](#-decode-and-export) for them
- The case of ASCII letters is ignored
- Long values are cut around the text
- Topics that cannot be decoded are reported as warnings. If they are specified with `-t`, the exit code is 1

### 🩺 Health check

```console
$ rospeek check robot_demo -t /imu/data -t /gps/fix --expect-rate /odom=50
Topic          Count  Rate [Hz]  Jitter [ms]  Max gap [s]        Size   Share     Bandwidth  Status
/gps/fix         261       4.35       481.33        7.971    31.9 KiB    0.7%       544 B/s  PROBLEM
/imu/data      6,000     100.00         0.82        0.012     1.9 MiB   40.5%    31.6 KiB/s  ok
/odom          3,000      50.00         1.62        0.024     2.1 MiB   45.3%    35.4 KiB/s  ok

/gps/fix: no messages for 7.971 s from 2026-01-01 09:00:20.030
1 problem found
```

The following are reported as problems:

- **Gaps**: intervals longer than 5 times the usual period and 0.5 s, or than `--max-gap <SEC>`
- **Early stops**: topics that become silent before the end of the bag
- **Empty bags**: no messages at all
- **Unexpected rates**: topics out of the range of `--expect-rate <TOPIC>=<HZ>`, whose tolerance is 10% by default
- **Missing topics**: topics specified in the options but without messages

Gaps and early stops are checked for periodic topics, and for topics with `--expect-rate`. `--max-gap` also applies to any topics specified with `-t`. Topics whose status is `not periodic` are not checked.

`Size` is the total of messages before `.mcap` files are compressed, `Share` is its ratio to all topics in the bag, and `Bandwidth` is the average over the bag. Run with `--sort size` to find what takes up the bag. If the bag was recorded with `--compression-mode message`, they are based on the compressed size of messages.

Add `--delay` to see the delay from the stamp of messages to the time they were recorded, which reveals latency and wrong clocks:

```console
$ rospeek check robot_demo -t /camera/image -t /imu/data --max-delay 0.2
...
Topic          Min delay [ms]     Median [ms]        Max [ms]  Backward    Not set  Unreadable
/camera/image           41.45           74.68          501.40         1          0           0
/imu/data                0.50            1.81            3.00         0          0           0

/camera/image: too long delay in 1 message, up to 0.501 s
1 problem found
```

- `Backward` is the number of messages whose stamps are earlier than the previous one, and `Not set` is the one of messages whose stamps are zero
- `Unreadable` is the number of messages whose stamps are unknown, because the bag does not have their definition, such as `.db3` files recorded by ROS 2 Humble or older, or messages are broken or compressed
- `--max-delay <SEC>` reports longer delays as problems, in either direction. For topics specified in the options, stamps that are not set are also problems. Unreadable stamps are problems for any topics
- Only messages that start with `std_msgs/msg/Header` or a field named `stamp` are supported. Other topics are listed as `Not checked`, and are not problems

To see when the delay grows, plot it with `D` in the TUI or `Delay` in the GUI.

Specify the topics you need with `-t` in CI, because others can be silent by design. The time is when messages were recorded, not when they were published.

The exit code is 0 without problems, 1 with problems, and 2 if the check fails, so that it can be used in CI.

Gaps and early stops are also marked in red on the timelines of the TUI and GUI. They are the ones reported without options.

### 📟 TUI

<div align="center">
  <img src="./docs/assets/tui.png" alt="TUI of rospeek, which shows a message of /odom that matches a condition, a plot of its position, and the timeline of all topics with gaps in red" width="820"/>
</div>

```bash
# Browse topics and messages in the terminal, which also works over SSH
rospeek tui <BAG>
```

Messages, search, export, plots of numeric fields and the delay, jumps to matched messages, and playback are available like the GUI. Press `?` to see all keys.

### 🎨 GUI

```bash
# Open a bag from the application, or drop it on the window
rospeek gui

# Open a bag at startup
rospeek gui <BAG>
```

- 🌳 **Browse** messages as a tree, search fields, and copy values
- 📈 **Plot** numeric fields of any topics over time, or the delay from stamps to the time messages were recorded
- 🎯 **Jump** to messages that match a condition such as `status.level >= 1`, which is the same as [`--where`](#-decode-and-export)
- ⏯️ **Play** the bag, or seek on the timeline that shows when messages are recorded
- 💾 **Export** messages of a topic as JSON or CSV

## 🚧 Limitations

> [!NOTE]
> The following messages cannot be decoded, while `info` and `show` are still available.
>
> - Messages in `.db3` recorded by ROS 2 Humble or older, which has no embedded definitions
> - Empty message types such as `std_msgs/msg/Empty`, whose definitions are recorded as empty
> - Messages including `wstring`
> - Messages recorded with `--compression-mode message`

To decode a bag recorded with `--compression-mode message`, decompress it with `ros2 bag convert -i <BAG> -o output.yaml`, where `output.yaml` is as follows:

```yaml
output_bags:
  - uri: decompressed
    storage_id: mcap
    all_topics: true
```

## 🤝 Contributing

Bug reports, ideas and pull requests are welcome. See [CONTRIBUTING.md](./CONTRIBUTING.md) to get started.

## 📄 License

[Apache License 2.0](./LICENSE)
