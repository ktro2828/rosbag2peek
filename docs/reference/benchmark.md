# Benchmark

![Execution time of rospeek and ROS 2 Jazzy. rospeek is 36x faster for info, and 1.5x to 5.2x faster for dump.](../assets/benchmark-light.svg#only-light)
![Execution time of rospeek and ROS 2 Jazzy. rospeek is 36x faster for info, and 1.5x to 5.2x faster for dump.](../assets/benchmark-dark.svg#only-dark)

| Command                                      | Messages | rospeek | ROS 2 Jazzy | Speedup |
| -------------------------------------------- | -------: | ------: | ----------: | ------: |
| `info`                                       |        - | 0.005 s |     0.180 s |     36x |
| `dump` `tf2_msgs/msg/TFMessage`              |    2,838 | 0.478 s |     0.700 s |    1.5x |
| `dump` `diagnostic_msgs/msg/DiagnosticArray` |   34,579 | 0.798 s |     4.175 s |    5.2x |

## Conditions

- Median execution time for a 325 MiB `.mcap` (zstd, 211 topics, 214,065 messages) with warm page cache. `.db3` is not measured.
- `info` is compared with `ros2 bag info`, which includes about 0.15 s to start the `ros2` command.
- `dump` is compared with a Python script using `rosbag2_py` and `rclpy` that writes the same JSON, since `ros2 bag` has no equivalent command.
- `info` is fast for `.mcap` with a summary section. Otherwise, all messages are scanned once.
