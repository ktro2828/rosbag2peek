# Getting started

## Installation

Install [Rust](https://rustup.rs) and a C compiler first. ROS 2 is not required.

```bash
cargo install rospeek
```

On machines without a display, you can leave out the GUI:

```bash
cargo install rospeek --no-default-features
```

To install the latest version from the source:

```bash
git clone https://github.com/ktro2828/rosbag2peek.git
cd rosbag2peek
cargo install --path crates/rospeek
```

## First steps

All commands take a bag, which is a `.mcap` or `.db3` file, or the directory made by `ros2 bag record`. Split files in the directory are read as one bag. In this documentation, `<BAG>` stands for its path, and `robot_demo` is an example of it.

See which topics are in the bag:

```bash
rospeek info <BAG>
```

Browse messages in the terminal, or in the desktop application:

```bash
rospeek tui <BAG>
rospeek gui <BAG>
```

Export messages of a topic to analyze them with other tools:

```bash
rospeek dump <BAG> -t /odom -f csv
```

Run `rospeek <COMMAND> -h` to see the options of a command, or see [all commands](reference/cli.md).

> [!NOTE]
> `.db3` files recorded by ROS 2 Humble or older cannot be decoded, because they have no definitions of messages. See [limitations](reference/limitations.md) for other cases.
