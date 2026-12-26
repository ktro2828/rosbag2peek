# rospeek

Inspect ROS 2 bags (`.mcap` and `.db3`) in the CLI, TUI and GUI, without a ROS environment.

```shell
cargo install rospeek

# Without the GUI
cargo install rospeek --no-default-features
```

| Command                         | Description                                      |
| ------------------------------- | ------------------------------------------------ |
| `rospeek info <BAG>`            | Show the overview of a bag and list topics       |
| `rospeek show <BAG> -t <TOPIC>` | Show the time, size and content of messages      |
| `rospeek dump <BAG> -t <TOPIC>` | Decode messages and dump them into JSON or CSV   |
| `rospeek search <BAG> <TEXT>`   | Search string fields of all topics for a text    |
| `rospeek check <BAG>`           | Check the rate and size of topics, and find gaps |
| `rospeek tui <BAG>`             | Browse a bag in the terminal                     |
| `rospeek gui [BAG]`             | Browse a bag in the GUI application              |

`<BAG>` is a `.mcap` or `.db3` file, or the directory made by `ros2 bag record`.

See the [documentation](https://ktro2828.github.io/rosbag2peek/) for details.
