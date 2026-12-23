# Atalaya

A native desktop board for all your GitHub repositories at once: open PRs with their CI, issues, bugs, commits, merged PRs, unreleased work and what changed since your last visit, today, this week, this month or the ones before. It also gathers what others did in your repositories and what you did in theirs. PRs and issues open right there, with their Markdown, comments, screenshots and diffs. Written in Rust with [GPUI Kit](https://crates.io/crates/gpui-kit), with no web view.

*Atalaya* is Spanish for watchtower.

> **Early stage.** It reads GitHub and changes nothing there.

The interface is in English and Spanish. It starts in the language of your system.

## Run it

```bash
cargo run --release
```

It uses the session of [GitHub CLI](https://cli.github.com). Without `gh`, or without a session in it, the window guides you through both. Atalaya never sees nor stores your key: every question to GitHub goes through `gh`.

The first time it takes your repos with recent work and opens the list to change them. The number of repos in the header opens it again, with every repo of yours and of your organizations, and says when you created a new one.

It refreshes every minute while the window is in front, every five when it is not, and when you click the time in the header. One question tells which repos changed, and only those are read. With few requests left it waits for the limit to reset.

What it knows lives in the folder your system gives to apps (`~/Library/Application Support/Atalaya` on macOS), or in `ATALAYA_HOME`, and on macOS and Linux only you can read it. Each `gh` account has its own board, repos, texts and pictures in `accounts/<name>`; theme, language and height are shared. A repo you take off the board takes its texts and pictures with it at the next refresh. `atalaya.log` keeps the errors, and the times the window stopped answering.

Only one copy of Atalaya can be open with the same folder: a second one says so in the terminal and ends. A board given as a file is only read, so it can always be opened.

To look at an invented board without a connection:

```bash
cargo run --release -- --demo fixtures/board.json
```

`--demo` plays made-up events so you can see how the board reacts. On macOS, `scripts/bundle.sh` builds `dist/Atalaya.app`.

| Key | On the board | Reading | In a screenshot |
|---|---|---|---|
| Arrows | Move the selection | Scroll | Previous and next |
| Enter | Open the first item | | |
| `j` `k` | | Next and previous | |
| `c` `l` | | Copy the content, copy the link | |
| `f` | Expand the panel | Expand the panel | |
| `+` `-` `0` | | | Zoom and fit |
| Esc | Back to the overview | Back to the list | Close |

Drag the border between the board and the panel to share the window between them; a double click resets it.

## Layout

- `crates/core`: the model and every rule (status, periods, order, lists). No UI and no network.
- `crates/github`: reads GitHub through `gh` and keeps what it read on disk.
- `crates/app`: the window.
- `fixtures/`: an invented board with its texts and pictures, written by `scripts/fixture.py`.

## Test

```bash
cargo test --workspace
```

The window tests drive the real one off screen, so nothing opens, over an invented board and an invented GitHub. Set `CAPTURES=<folder>` to keep a PNG of each state. `cargo bench` reports how long a frame takes to build.

## Credits

Outline icons come from [Lucide](https://lucide.dev) under the ISC license, in `crates/app/LICENSE-LUCIDE`.

## License

MIT, in `LICENSE`.
