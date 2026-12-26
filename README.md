<div align="center">

<img src="./docs/assets/icon.png" alt="rospeek icon" width="200"/>

# rospeek

**⚡ A blazing-fast, cross-platform ROS 2 bag analyzer written in Rust 🦀**

[![build-and-test](https://github.com/ktro2828/rosbag2peek/actions/workflows/build-and-test.yml/badge.svg?branch=main)](https://github.com/ktro2828/rosbag2peek/actions/workflows/build-and-test.yml)
![Rust](https://img.shields.io/badge/Rust-2024_edition-6a4ce2?logo=rust)
![Bag formats](https://img.shields.io/badge/bag-.mcap_%7C_.db3-6a4ce2)

**[📖 Documentation](https://ktro2828.github.io/rosbag2peek/)** • [📦 Installation](#-installation) • [🚀 Usage](#-usage) • [🤝 Contributing](#-contributing)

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

## 📦 Installation

```bash
cargo install rospeek

# Without the GUI, for machines without a display
cargo install rospeek --no-default-features
```

## 🚀 Usage

`<BAG>` is a `.mcap` or `.db3` file, or the directory made by `ros2 bag record`.

```bash
# Show the overview and topics
rospeek info <BAG>

# Show the content of the first message
rospeek show <BAG> -t /odom --count 1

# Export messages as CSV, only the fields and messages you need
rospeek dump <BAG> -t /diagnostics -f csv --fields status.name,status.level --where "status.level >= 1"

# Search for a text in all topics
rospeek search <BAG> "timed out"

# Find gaps, wrong rates and delays
rospeek check <BAG>

# Browse, plot and play messages in the terminal or the desktop application
rospeek tui <BAG>
rospeek gui <BAG>
```

See the documentation for details:

- [Getting started](https://ktro2828.github.io/rosbag2peek/getting-started/)
- [Export messages](https://ktro2828.github.io/rosbag2peek/guide/export/), [search for a text](https://ktro2828.github.io/rosbag2peek/guide/search/) and [check the health of a bag](https://ktro2828.github.io/rosbag2peek/guide/check/)
- [TUI](https://ktro2828.github.io/rosbag2peek/guide/tui/) and [GUI](https://ktro2828.github.io/rosbag2peek/guide/gui/)
- [All commands](https://ktro2828.github.io/rosbag2peek/reference/cli/), [limitations](https://ktro2828.github.io/rosbag2peek/reference/limitations/) and [benchmark](https://ktro2828.github.io/rosbag2peek/reference/benchmark/)

> [!NOTE]
> `.db3` files recorded by ROS 2 Humble or older cannot be decoded, because they have no definitions of messages.

## 🤝 Contributing

Bug reports, ideas and pull requests are welcome. See [CONTRIBUTING.md](./CONTRIBUTING.md) to get started.

## 📄 License

[Apache License 2.0](./LICENSE)
