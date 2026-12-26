# Check the health of a bag

`check` measures the rate and size of topics, and reports problems such as gaps:

```console
$ rospeek check robot_demo -t /imu/data -t /gps/fix --expect-rate /odom=50
Topic          Count  Rate [Hz]  Jitter [ms]  Max gap [s]        Size   Share     Bandwidth  Status
/gps/fix         261       4.35       481.33        7.971    31.9 KiB    0.7%       544 B/s  PROBLEM
/imu/data      6,000     100.00         0.82        0.012     1.9 MiB   40.5%    31.6 KiB/s  ok
/odom          3,000      50.00         1.62        0.024     2.1 MiB   45.3%    35.4 KiB/s  ok

/gps/fix: no messages for 7.971 s from 2026-01-01 09:00:20.030
1 problem found
```

Without options, all topics are checked.

In a terminal, topics with problems and the values that caused them are in red, and values that are not checked are dimmed. Colors are removed when the output goes to a file or another command. Set `NO_COLOR=1` to turn them off, or `CLICOLOR_FORCE=1` to keep them, such as for `less -R`.

## Problems

| Problem         | Reported when                                                                                   |
| --------------- | ----------------------------------------------------------------------------------------------- |
| Gap             | An interval is longer than 5 times the usual period and 0.5 s, or than `--max-gap <SEC>`        |
| Early stop      | A topic becomes silent before the end of the bag                                                |
| Empty bag       | The bag has no messages at all                                                                  |
| Unexpected rate | The rate is out of the range of `--expect-rate <TOPIC>=<HZ>`, whose tolerance is 10% by default |
| Missing topic   | A topic specified in the options has no messages                                                |
| Too long delay  | The [delay](#delay) is longer than `--max-delay <SEC>`                                          |

Gaps and early stops are checked for periodic topics, and for topics with `--expect-rate`. `--max-gap` also applies to any topics specified with `-t`. Topics whose status is `not periodic` are not checked.

Gaps and early stops are also marked in red on the timelines of the [TUI](tui.md) and [GUI](gui.md). They are the ones reported without options.

## Size

Run with `--sort size` to find what takes up the bag.

- `Size` is the total of messages before `.mcap` files are compressed
- `Share` is its ratio to all topics in the bag
- `Bandwidth` is the average over the bag

If the bag was recorded with `--compression-mode message`, they are based on the compressed size of messages.

## Delay

`--delay` shows the delay from the stamp of messages to the time they were recorded, which reveals latency and wrong clocks. `--max-delay` also reports longer delays as problems, in either direction:

```console
$ rospeek check <BAG> -t /camera/image -t /imu/data --max-delay 0.2
...
Topic          Min delay [ms]     Median [ms]        Max [ms]  Backward    Not set  Unreadable
/camera/image           41.45           74.68          501.40         1          0           0
/imu/data                0.50            1.81            3.00         0          0           0

/camera/image: too long delay in 1 message, up to 0.501 s
1 problem found
```

| Column       | Number of messages                                                                                                                                                           |
| ------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Backward`   | Whose stamps are earlier than the previous one                                                                                                                               |
| `Not set`    | Whose stamps are zero. They are problems for topics specified in the options with `--max-delay`                                                                              |
| `Unreadable` | Whose stamps are unknown, because messages are broken, compressed or [without definitions](../reference/limitations.md). They are problems for any topics with `--max-delay` |

Only messages that start with `std_msgs/msg/Header` or a field named `stamp` are supported. Other topics are listed as `Not checked`, and are not problems.

To see when the delay grows, plot it with `D` in the TUI or `Delay` in the GUI.

## Use in CI

| Exit code | Meaning          |
| --------- | ---------------- |
| 0         | No problems      |
| 1         | Problems found   |
| 2         | The check failed |

Specify the topics you need with `-t`, because others can be silent by design:

```bash
rospeek check <BAG> -t /imu/data -t /odom --expect-rate /imu/data=100 --max-gap 0.5
```
