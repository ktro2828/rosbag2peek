# Contributing to rospeek

Thank you for your interest in rospeek! Bug reports, ideas and pull requests are all welcome.

## 🐛 Reporting bugs

[Open an issue](https://github.com/ktro2828/rosbag2peek/issues/new) with:

- The command you ran, and its full output
- The version (such as from `cargo install --list`) and your OS
- The format of the bag (`.mcap` or `.db3`), and the ROS 2 distribution that recorded it
- The type of the message, if decoding fails

> [!WARNING]
> Issues are public. Do not attach bags with confidential or personal data, such as camera images and locations. A small bag that reproduces the problem with dummy data is the most helpful.

## 💡 Suggesting features

Open an issue before you start on a large change, so that we can agree on the direction first. Current plans are in [#54](https://github.com/ktro2828/rosbag2peek/issues/54) and [#53](https://github.com/ktro2828/rosbag2peek/issues/53). Small fixes can go straight to a pull request.

## 🛠️ Development

You need the latest stable [Rust](https://rustup.rs) and a C compiler. ROS 2 is not required.

```bash
git clone https://github.com/ktro2828/rosbag2peek.git
cd rosbag2peek

# Run the application
cargo run -p rospeek -- info <BAG>

# Run all tests
cargo test
```

Install [pre-commit](https://pre-commit.com) as well, which checks the format, lints and links on every commit:

```bash
pre-commit install

# Check all files manually
pre-commit run --all-files
```

### Structure

| Crate                                   | Role                                               |
| --------------------------------------- | -------------------------------------------------- |
| [`rospeek`](./crates/rospeek)           | Command-line interface                             |
| [`rospeek-tui`](./crates/rospeek-tui)   | TUI                                                |
| [`rospeek-gui`](./crates/rospeek-gui)   | GUI                                                |
| [`rospeek-app`](./crates/rospeek-app)   | State and logic shared by the interfaces           |
| [`rospeek-core`](./crates/rospeek-core) | Message decoder, export, and the `BagReader` trait |
| [`rospeek-mcap`](./crates/rospeek-mcap) | Reader of `.mcap`                                  |
| [`rospeek-db3`](./crates/rospeek-db3)   | Reader of `.db3`                                   |

- Put logic that both the TUI and GUI need into `rospeek-app`, instead of writing it twice
- See [CDR](./docs/reference/cdr.md) for how messages are encoded

### Tests

- Add a test that fails without your change, for both bug fixes and features
- Create bags in the test with dummy data, instead of committing recorded ones
- Attach a screenshot if you change how the TUI or GUI looks

### Documentation

The [documentation](https://ktro2828.github.io/rosbag2peek/) is made from [docs](./docs) by [Zensical](https://zensical.org). Preview it at <http://localhost:8000> with [uv](https://docs.astral.sh/uv/):

```bash
uvx zensical@0.1.8 serve
```

Keep the README short, and put details into `docs`. Broken links between pages fail the checks.

## 🚀 Pull requests

1. Create a branch from `main`
2. Keep each pull request to one topic, and update the [documentation](#documentation) if the usage changes
3. Describe what changes and why, and how you tested it
4. Make sure that the checks pass

Titles of commits and pull requests follow [Conventional Commits](https://www.conventionalcommits.org), because pull requests are squashed into one commit:

```txt
feat(cli): print friendlier errors
fix(gui): confirm to close the window during an export
```

- **Types**: `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `ci`, `build` and `style`
- **Scopes** (optional): `cli`, `app`, `tui`, `gui`, `core`, `mcap` and `db3`
- Add `!` before the colon for breaking changes, such as `feat(cli)!: rename the app command to gui`

Pull requests are labeled by the types of their titles and the crates they change, which is automatic except for forks, and the draft of the next release lists the titles of `feat`, `fix`, `perf`, `docs` and breaking changes. Add the `skip-changelog` label to leave one out.

> [!NOTE]
> Pull requests are tested on Linux and Windows, and macOS is tested after merging. If your change may affect macOS, please say so.

## 📄 License

By contributing, you agree that your contributions are licensed under the [Apache License 2.0](./LICENSE).
