# Fields, conditions and time

Paths to fields and conditions are written in the same way in [`dump`](../guide/export.md), [`show`](../guide/inspect.md#messages-of-a-topic), the [TUI](../guide/tui.md) and the [GUI](../guide/gui.md). [`search`](../guide/search.md) prints fields as paths, too.

## Paths

| Path              | Value                               |
| ----------------- | ----------------------------------- |
| `pose.position.x` | A field of a nested message         |
| `pose.position`   | All fields of a nested message      |
| `status[0].level` | A field of an element of an array   |
| `status.level`    | A field of all elements of an array |

If the path is wrong, the error shows the fields you can use:

<div class="wrap" markdown>

```console
$ rospeek dump robot_demo -t /diagnostics --fields status.nam
error: Field not found: status.nam, fields of diagnostic_msgs/msg/DiagnosticStatus are: level, name, message, hardware_id, values
```

</div>

## Conditions

A condition is a path, an operator and a value, such as `status.level >= 1` or `status.name == motor`.

| Type of the field | Operators                        |
| ----------------- | -------------------------------- |
| Number            | `==`, `!=`, `>=`, `<=`, `>`, `<` |
| String, boolean   | `==`, `!=`                       |

- A condition on an array, such as `status.level >= 1`, matches if any element does
- If `--where` is repeated, each condition is checked separately, so different elements of an array can match them
- NaN and infinity never match, since they are decoded as `null`

> [!TIP]
> Quote the whole condition in the shell, because `>` and `<` have a meaning there.

## Time

All commands use the time when messages were recorded, not when they were published.

`--since` and `--until` of [`dump`](../guide/export.md), [`show`](../guide/inspect.md#messages-of-a-topic) and [`search`](../guide/search.md) take one of the following, and include messages at that time:

| Format                           | Example                                               |
| -------------------------------- | ----------------------------------------------------- |
| RFC 3339                         | `2026-01-01T09:00:20Z`, `2026-01-01T18:00:20.5+09:00` |
| Offset from the start of the bag | `+10s`, `+1.5s`, `+1m30s`                             |
| Nanoseconds since 1970-01-01 UTC | `1767258020000000000`                                 |

- Times without a time zone, such as `2026-01-01 09:00:20.030` shown by [`check`](../guide/check.md) and `show`, are in UTC. Quote them if they have a space
- Units of offsets are `h`, `m`, `s`, `ms`, `us` and `ns`
- The start of the bag is `Start` of [`info`](../guide/inspect.md), which is the first message of all topics

To find the time of a message, use `show`, `search`, or `dump` with `--log-time`.
