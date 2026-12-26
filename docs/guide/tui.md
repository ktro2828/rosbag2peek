# Browse in the terminal

```bash
rospeek tui <BAG>
```

The TUI shows messages, plots and timelines in the terminal, and also works over SSH.

![TUI of rospeek, which shows a message of /odom that matches a condition, a plot of its position, and the timeline of all topics with gaps in red](../assets/tui.png)

Gaps on the timelines are marked in red. They are the ones reported by [`check`](check.md) without options.

## Keys

Press `?` to see them in the application.

### General

| Key                    | Action                                 |
| ---------------------- | -------------------------------------- |
| `Tab`                  | Switch topics, messages and plots      |
| `↑` `↓`, `j` `k`       | Move the cursor                        |
| `PgUp` `PgDn`, `g` `G` | Scroll, or go to the top or the bottom |
| `Enter`                | Select a topic, open or close          |
| `→` `←`, `l` `h`       | Open, close or go to the outer         |
| `?`, `q`               | Show the help, quit                    |

### Topics and messages

| Key          | Action                                    |
| ------------ | ----------------------------------------- |
| `n` `p`      | Next or previous page of messages         |
| `/`, `Esc`   | Filter topics or search fields, clear it  |
| `v`          | Switch tree, JSON and bytes               |
| `y`          | Copy the value or the message             |
| `e`          | Export messages as JSON or CSV            |
| `w`, `m` `M` | Input a condition, next or previous match |

A condition is such as `status.level >= 1`. See [conditions](../reference/fields-conditions-time.md#conditions).

### Plots

| Key                   | Action                                          |
| --------------------- | ----------------------------------------------- |
| `a`                   | Plot the field at the cursor                    |
| `D`                   | Plot the delay from stamps to the recorded time |
| `+` `-`, `←` `→`, `0` | Zoom, move or fit the plot                      |
| `d`                   | Remove the selected one from the plot           |

### Playback

| Key             | Action                                |
| --------------- | ------------------------------------- |
| `Space`         | Play or pause                         |
| `,` `.` `<` `>` | Seek by 1 or 10 seconds               |
| `[` `]`         | Previous or next message of the topic |
| `s` `S`         | Play faster or slower                 |
| `f`             | Follow the timeline, or show the list |
| `t`             | Show the timeline of all topics       |
