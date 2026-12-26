# rospeek

A fast, cross-platform analyzer of ROS 2 bags written in Rust. It reads `.mcap` and `.db3` in the CLI, TUI and GUI, without a ROS 2 environment.

![GUI of rospeek, which shows a message of /odom that matches a condition, a plot of its position, and the timeline of all topics with gaps in red](assets/gui-light.png#only-light)
![GUI of rospeek, which shows a message of /odom that matches a condition, a plot of its position, and the timeline of all topics with gaps in red](assets/gui-dark.png#only-dark)

[Get started](getting-started.md){ .md-button .md-button--primary }
[View on GitHub](https://github.com/ktro2828/rosbag2peek){ .md-button }

## What do you want to do?

<div class="grid cards" markdown>

- **[See what is in a bag](guide/inspect.md)** <br> List topics and messages with `info` and `show`
- **[Export messages](guide/export.md)** <br> Write JSON or CSV with `dump`, only the fields and messages you need
- **[Search for a text](guide/search.md)** <br> Find it in all topics with `search`
- **[Check the health of a bag](guide/check.md)** <br> Find gaps, wrong rates and delays with `check`, also in CI
- **[Browse in the terminal](guide/tui.md)** <br> Read and plot messages over SSH with `tui`
- **[Browse in the desktop application](guide/gui.md)** <br> Read, plot and play messages with `gui`

</div>

## Why rospeek?

- **Fast**: it shows the overview of a 325 MiB bag in 5 ms. See the [benchmark](reference/benchmark.md)
- **No ROS 2 required**: messages are decoded with the definitions embedded in bags, including your own message types
- **Cross-platform**: it works on Linux, macOS and Windows
