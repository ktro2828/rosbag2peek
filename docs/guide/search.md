# Search for a text

`search` finds a text in the string fields of all topics:

```console
$ rospeek search robot_demo motor --limit 2
1767258000134944980 /diagnostics status[0].name: motor_driver
1767258001001747075 /diagnostics status[0].name: motor_driver
```

Each line is the recorded time in nanoseconds, the topic, and the field with its value, in the order of recording.

Matches are shown as soon as they are found. Limit the topics or the [time](../reference/fields-conditions-time.md#time) to narrow them:

```bash
rospeek search <BAG> "timed out" -t /rosout -t /diagnostics
rospeek search <BAG> motor --since 1767258020000000000 --until 1767258030000000000
```

## What matches

- A part of the value is enough, and the case of ASCII letters is ignored
- Numbers are not searched. Use [`dump --where`](export.md#choose-messages) for them
- Long values are cut around the text

Topics that cannot be decoded are reported as warnings. If they are specified with `-t`, the exit code is 1.

## Look into a match

Pass the time, the topic and the field to `dump` to see the message:

```bash
rospeek dump robot_demo -t /diagnostics --since 1767258000134944980 --until 1767258000134944980
```
