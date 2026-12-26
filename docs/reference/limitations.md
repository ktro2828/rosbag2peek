# Limitations

The following messages cannot be decoded, so that `dump`, `search`, and the contents of messages in the TUI and GUI are not available. `info` still works, and `show` shows the time and size.

| Messages                                     | Reason                                  |
| -------------------------------------------- | --------------------------------------- |
| In `.db3` recorded by ROS 2 Humble or older  | The bag has no definitions of messages  |
| Of empty types, such as `std_msgs/msg/Empty` | Their definitions are recorded as empty |
| Including `wstring` or `wchar`               | Not supported yet                       |
| Recorded with `--compression-mode message`   | Messages are compressed one by one      |

## Decompress a bag

To decode a bag recorded with `--compression-mode message`, decompress it with ROS 2 first. Save the following as `output.yaml`:

```yaml
output_bags:
  - uri: decompressed
    storage_id: mcap
    all_topics: true
```

Then run:

```bash
ros2 bag convert -i <BAG> -o output.yaml
```
