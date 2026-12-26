# Inspect a bag

## Overview

`info` shows the period of the bag and its topics:

```console
$ rospeek info robot_demo
Path:      robot_demo
Format:    MCAP
Size:      5.3 MiB
Duration:  59.99 s
Start:     2026-01-01 09:00:00.000537456 UTC
End:       2026-01-01 09:00:59.990722144 UTC
Messages:  15,932
Topics:    8

Topic               Count  Type
/battery_state         60  sensor_msgs/msg/BatteryState
/cmd_vel              551  geometry_msgs/msg/Twist
/diagnostics           60  diagnostic_msgs/msg/DiagnosticArray
...
```

In a bag with many topics, list only the ones whose name or type includes a text, or sort them:

```bash
rospeek info <BAG> --filter sensor_msgs
rospeek info <BAG> --sort count
```

To see the rate and size of topics as well, use [`check`](check.md).

### JSON

`--json` prints the same information for scripts, with the exact size:

```console
$ rospeek info robot_demo --filter /odom --json
{
  "path": "robot_demo",
  "format": "mcap",
  "size_bytes": 5597842,
  "duration_sec": 59.990184688,
  "start_time": "2026-01-01T09:00:00.000537456Z",
  "end_time": "2026-01-01T09:00:59.990722144Z",
  "start_ns": 1767258000000537456,
  "end_ns": 1767258059990722144,
  "message_count": 15932,
  "topic_count": 8,
  "topics": [
    {
      "name": "/odom",
      "type": "nav_msgs/msg/Odometry",
      "message_count": 3000,
      "serialization_format": "cdr"
    }
  ]
}
```

- `format` is `mcap` or `sqlite3`
- `message_count` and `topic_count` are the ones of the whole bag, even with `--filter`
- Times are `null` if the bag has no messages
- Some tools round `start_ns` and `end_ns`, because they are larger than numbers in JavaScript can represent exactly. Use `start_time` and `end_time` there

For example, dump all odometry topics with [jq](https://jqlang.org):

```bash
rospeek info <BAG> --filter nav_msgs/msg/Odometry --json | jq -r '.topics[].name' |
  while read -r topic; do rospeek dump <BAG> -t "$topic"; done
```

## Messages of a topic

`show` prints the [recorded time](../reference/fields-conditions-time.md#time), the size and the content of messages:

```console
$ rospeek show robot_demo -t /diagnostics --count 1
[0] 2026-01-01 09:00:00.134944980 UTC, 93 bytes
header:
  frame_id: ""
  stamp:
    nanosec: 134944980
    sec: 1767258000
status:
  - hardware_id: ""
    level: 0
    message: "OK"
    name: "motor_driver"
    values:
      - key: "temperature"
        value: "40.0"
```

Choose [fields](../reference/fields-conditions-time.md#paths), messages that match a [condition](../reference/fields-conditions-time.md#conditions), or a range of [time](../reference/fields-conditions-time.md#time) in the same way as [`dump`](export.md):

```console
$ rospeek show robot_demo -t /odom --where "pose.pose.position.x < -7" --since +10s --count 1 --fields pose.pose.position
[0] 2026-01-01 09:00:20.103840286 UTC, 724 bytes
pose.pose.position:
  x: -7.013550997883405
  y: 3.3738595770102537
  z: 0.0
```

- The number in the brackets is the one of messages before it, which can be passed to `--offset`. With `--where`, only messages that match are counted
- Arrays are cut after 100 elements, or 1,000 elements in all arrays of a message, and texts after 1,000 characters. Use [`dump`](export.md) to get all of them
- Messages that [cannot be decoded](../reference/limitations.md) are shown without the content

`--brief` shows only the time and size, which is faster and works for any bags:

```console
$ rospeek show robot_demo -t /odom --count 3 --brief
[0] 2026-01-01 09:00:00.000537456 UTC, 724 bytes
[1] 2026-01-01 09:00:00.023389734 UTC, 724 bytes
[2] 2026-01-01 09:00:00.043055098 UTC, 724 bytes
```

To browse messages interactively, use the [TUI](tui.md) or the [GUI](gui.md).

If the topic is not found, similar names are suggested:

```console
$ rospeek show robot_demo -t /odm
error: topic not found: /odm

  Did you mean `/odom`?
  Run `rospeek info robot_demo` to list all topics.
```
