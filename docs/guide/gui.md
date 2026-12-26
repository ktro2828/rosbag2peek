# Browse in the desktop application

```bash
# Open a bag from the application, or drop it on the window
rospeek gui

# Open a bag at startup
rospeek gui <BAG>
```

> [!NOTE]
> The GUI is not included if you installed rospeek with `--no-default-features`.

![GUI of rospeek, which shows a message of /odom that matches a condition, a plot of its position, and the timeline of all topics with gaps in red](../assets/gui-light.png#only-light)
![GUI of rospeek, which shows a message of /odom that matches a condition, a plot of its position, and the timeline of all topics with gaps in red](../assets/gui-dark.png#only-dark)

## Features

- **Browse** messages as a tree, search fields, and copy values
- **Plot** numeric fields of any topics over time, or the [delay](check.md#delay) from stamps to the time messages were recorded
- **Jump** to messages that match a [condition](../reference/fields-conditions-time.md#conditions), such as `status.level >= 1`
- **Play** the bag, or seek on the timeline that shows when messages were recorded. Gaps are marked in red, which are the ones reported by [`check`](check.md) without options
- **Export** messages of a topic as JSON or CSV

## Keyboard shortcuts

| Key              | Action                                    |
| ---------------- | ----------------------------------------- |
| `Ctrl+O`         | Open a bag file (`Cmd+O` on macOS)        |
| `Space`          | Play or pause                             |
| `←` `→`          | Previous or next page of messages         |
| `Enter`          | Find messages, after typing the condition |
| `F3`, `Shift+F3` | Next or previous match                    |
