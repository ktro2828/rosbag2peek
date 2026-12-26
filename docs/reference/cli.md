# Commands

`<BAG>` is a `.mcap` or `.db3` file, or the directory made by `ros2 bag record`. Run `rospeek <COMMAND> -h` to see the options in the terminal.

| Command             | Description                                      |
| ------------------- | ------------------------------------------------ |
| [`info`](#info)     | Show the overview of a bag and list topics       |
| [`show`](#show)     | Show the time, size and content of messages      |
| [`dump`](#dump)     | Decode messages and dump them into JSON or CSV   |
| [`search`](#search) | Search string fields of all topics for a text    |
| [`check`](#check)   | Check the rate and size of topics, and find gaps |
| [`tui`](#tui)       | Browse a bag in the terminal                     |
| [`gui`](#gui)       | Browse a bag in the GUI application              |

## info

```txt
rospeek info [OPTIONS] <BAG>
```

| Option            | Description                                                                                      | Default    |
| ----------------- | ------------------------------------------------------------------------------------------------ | ---------- |
| `--filter <TEXT>` | List only topics whose name or type includes the text                                            | All topics |
| `--sort <SORT>`   | `name` or `type` for the alphabetical order, or `count` for the largest number of messages first | `name`     |
| `--json`          | Print [JSON](../guide/inspect.md#json)                                                           | Text       |

See [Inspect a bag](../guide/inspect.md).

## show

```txt
rospeek show [OPTIONS] --topic <TOPIC> <BAG>
```

| Option                | Description                                                         | Default      |
| --------------------- | ------------------------------------------------------------------- | ------------ |
| `-t, --topic <TOPIC>` | Topic to show                                                       | Required     |
| `--fields <FIELDS>`   | Fields to show, separated by commas                                 | All fields   |
| `--where <CONDITION>` | Show only messages that match, which can be repeated to match all   | All messages |
| `--since <TIME>`      | [Time](fields-conditions-time.md#time) since which to show messages | Start        |
| `--until <TIME>`      | [Time](fields-conditions-time.md#time) until which to show messages | End          |
| `-c, --count <COUNT>` | Maximum number of messages to show, also as `--limit`               | No limit     |
| `--offset <OFFSET>`   | Number of messages to skip after filtering                          | 0            |
| `--brief`             | Show only the time and size without the content                     | Not brief    |

See [Inspect a bag](../guide/inspect.md#messages-of-a-topic).

## dump

```txt
rospeek dump [OPTIONS] --topic <TOPIC> <BAG>
```

| Option                  | Description                                                         | Default                                     |
| ----------------------- | ------------------------------------------------------------------- | ------------------------------------------- |
| `-t, --topic <TOPIC>`   | Topic to decode                                                     | Required                                    |
| `-f, --format <FORMAT>` | `json` or `csv`                                                     | From the extension of `--output`, or `json` |
| `-o, --output <PATH>`   | File to write, or `-` for stdout                                    | Named after the topic                       |
| `--fields <FIELDS>`     | Fields to dump, separated by commas                                 | All fields                                  |
| `--log-time`            | Add the time when messages were recorded as `log_time`              | Not added                                   |
| `--where <CONDITION>`   | Dump only messages that match, which can be repeated to match all   | All messages                                |
| `--since <TIME>`        | [Time](fields-conditions-time.md#time) since which to read messages | Start                                       |
| `--until <TIME>`        | [Time](fields-conditions-time.md#time) until which to read messages | End                                         |
| `--limit <LIMIT>`       | Maximum number of messages to dump                                  | No limit                                    |
| `--offset <OFFSET>`     | Number of messages to skip after filtering                          | 0                                           |

See [Export messages](../guide/export.md).

## search

```txt
rospeek search [OPTIONS] <BAG> <TEXT>
```

| Option                | Description                                                           | Default    |
| --------------------- | --------------------------------------------------------------------- | ---------- |
| `-t, --topic <TOPIC>` | Topic to search, which can be repeated                                | All topics |
| `--since <TIME>`      | [Time](fields-conditions-time.md#time) since which to search messages | Start      |
| `--until <TIME>`      | [Time](fields-conditions-time.md#time) until which to search messages | End        |
| `--limit <LIMIT>`     | Maximum number of matches to show                                     | No limit   |

See [Search for a text](../guide/search.md).

## check

```txt
rospeek check [OPTIONS] <BAG>
```

| Option                       | Description                                                    | Default                          |
| ---------------------------- | -------------------------------------------------------------- | -------------------------------- |
| `-t, --topic <TOPIC>`        | Topic to check, which can be repeated                          | All topics                       |
| `--expect-rate <TOPIC=HZ>`   | Expected rate of a topic, which can be repeated                | Not checked                      |
| `--rate-tolerance <PERCENT>` | Allowed difference from the expected rate                      | 10                               |
| `--max-gap <SEC>`            | Maximum interval of messages                                   | 5 times the period, at least 0.5 |
| `--delay`                    | Show the delay from stamps to the recorded time                | Not shown                        |
| `--max-delay <SEC>`          | Report longer delays in either direction. Implies `--delay`    | Not checked                      |
| `--sort <SORT>`              | `name` for the alphabetical order, or `size` for largest first | `name`                           |

See [Check the health of a bag](../guide/check.md).

## tui

```txt
rospeek tui <BAG>
```

See [Browse in the terminal](../guide/tui.md).

## gui

```txt
rospeek gui [BAG]
```

See [Browse in the desktop application](../guide/gui.md).

## Exit codes

| Code | `check`          | Other commands          |
| ---- | ---------------- | ----------------------- |
| 0    | No problems      | Success                 |
| 1    | Problems found   | Failure                 |
| 2    | The check failed | Options are not correct |

`search` succeeds even without any matches.
