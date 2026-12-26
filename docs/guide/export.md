# Export messages

`dump` decodes messages of a topic into JSON or CSV:

```bash
# Write /foo/bar into foo.bar.json
rospeek dump <BAG> -t /foo/bar

# Write into foo.bar.csv
rospeek dump <BAG> -t /foo/bar -f csv
```

The file is saved in the current directory, and named after the topic with its namespaces separated by dots.

## Choose the destination

`-o` writes into another file, which is overwritten if it exists. The format is chosen by its extension unless `-f` is given:

```bash
rospeek dump <BAG> -t /odom -o results/run1.csv
```

`-o -` writes into stdout, so that messages can be passed to other commands such as [jq](https://jqlang.org):

```bash
rospeek dump <BAG> -t /odom -o - | jq '.[0].pose.pose.position'
```

Other output, such as errors, is always written into stderr.

## Choose fields

`--fields` takes [paths to fields](../reference/fields-conditions-time.md#paths) separated by commas. In CSV, columns are in this order:

```console
$ rospeek dump robot_demo -t /odom -f csv --log-time --fields pose.pose.position.x,pose.pose.position.y
$ cat odom.csv
log_time,pose.pose.position.x,pose.pose.position.y
1767258000000537456,0.0009005178054767699,0.0009005177997716214
1767258000023389734,0.03918972031302155,0.03918925008432631
...
```

In JSON, each message becomes an object with the paths as the keys. If an array is shorter than the index, the value is `null` in JSON and empty in CSV.

## Add the recorded time

`--log-time` adds the time when messages were recorded in nanoseconds as `log_time`, which is the first column of CSV. Many messages, such as `geometry_msgs/msg/Twist`, have no time in themselves.

## Choose messages

`--where` keeps only messages that match a [condition](../reference/fields-conditions-time.md#conditions). Repeat it to add more conditions, all of which must match:

```bash
rospeek dump <BAG> -t /diagnostics --where "status.level >= 1" --where "status.name == motor"
```

You can also choose them by the [time](../reference/fields-conditions-time.md#time) or the number:

```bash
# Between two times
rospeek dump <BAG> -t /odom --since 2026-01-01T09:00:20Z --until 2026-01-01T09:00:30Z

# From 20 to 30 seconds after the start of the bag
rospeek dump <BAG> -t /odom --since +20s --until +30s

# Skip 200 messages and write the next 100
rospeek dump <BAG> -t /odom --offset 200 --limit 100
```

With `--where`, `--offset` and `--limit` count only the messages that match.
