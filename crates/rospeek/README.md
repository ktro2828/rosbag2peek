# rospeek

Inspect ROS 2 bags (`.mcap` and `.db3`) in the CLI, TUI and GUI, without a ROS environment.

See the [repository](https://github.com/ktro2828/rosbag2peek) for details.

## Usage

```shell
cargo install rospeek

# Without the GUI
cargo install rospeek --no-default-features
```

`<BAG>` is a `.mcap` or `.db3` file, or the directory made by `ros2 bag record`.

### Show File Information and List Topics

```shell
rospeek info <BAG>
```

```txt
File:             test.db3
Bag size:         0.000 GiB
Storage type:     Sqlite3
Duration:         0 s
Start:            1970-01-01 00:00:01
End:              1970-01-01 00:00:01
Topic Information:
   - Topic: /test_topic | Type: std_msgs/msg/String | Count: 1 | Serialization Format: cdr
```

### Show a Specific Topic

```shell
rospeek show <BAG> --topic <TOPIC_NAME> --count <NUM_COUNT>
```

```txt
[0] t = 1234567890 ns, 14 bytes
```

### Decode Messages and Dump into JSON/CSV

```shell
rospeek dump <BAG> --topic <TOPIC_NAME> --format <json|csv>
```

The results are saved in the current directory, such as `test_topic.json` for `/test_topic`:

```json
[
  {
    "data": "hello"
  }
]
```

### Spawn GUI

```shell
rospeek gui [BAG]
```

### Browse in the terminal

```shell
rospeek tui <BAG>
```
