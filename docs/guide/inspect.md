# Inspect a bag

## Overview

`info` shows the period of the bag and its topics:

```console
$ rospeek info robot_demo
File:             robot_demo
Bag size:         0.005 GiB
Storage type:     Mcap
Duration:         59.990184688 s
Start:            2026-01-01 09:00:00
End:              2026-01-01 09:00:59
Topic Information:
   - Topic: /battery_state | Type: sensor_msgs/msg/BatteryState | Count: 60 | Serialization Format: cdr
   - Topic: /cmd_vel | Type: geometry_msgs/msg/Twist | Count: 551 | Serialization Format: cdr
   ...
```

To see the rate and size of topics as well, use [`check`](check.md).

## Messages of a topic

`show` lists the [recorded time](../reference/fields-conditions-time.md#time) and size of messages without decoding them, so that it works for any bags:

```console
$ rospeek show robot_demo -t /odom --count 3
[0] t = 1767258000000537456 ns, 724 bytes
[1] t = 1767258000023389734 ns, 724 bytes
[2] t = 1767258000043055098 ns, 724 bytes
```

To see their contents, use [`dump`](export.md), the [TUI](tui.md) or the [GUI](gui.md).

If the topic is not found, similar names are suggested:

```console
$ rospeek show robot_demo -t /odm
error: topic not found: /odm

  Did you mean `/odom`?
  Run `rospeek info robot_demo` to list all topics.
```
