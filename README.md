# Atalaya

A native desktop board for all your GitHub repositories at once: open PRs with their CI, issues, bugs, finished work, unreleased commits and what changed since you last looked. PRs and issues open right there, with their Markdown, comments, screenshots and diffs. Written in Rust with [GPUI Kit](https://crates.io/crates/gpui-kit), with no web view.

*Atalaya* is Spanish for watchtower.

> **Early stage.** It reads a saved snapshot and does not connect to GitHub yet.

The interface is in English and Spanish. It starts in the language of your system.

## Run it

```bash
cargo run --release -- --demo fixtures/board.json
```

`--demo` plays made-up events so you can see how the board reacts. On macOS, `scripts/bundle.sh [board.json]` builds `dist/Atalaya.app`.

| Key | On the board | Reading | In a screenshot |
|---|---|---|---|
| Arrows | Move the selection | Scroll | Previous and next |
| Enter | Open the first item | | |
| `j` `k` | | Next and previous | |
| `c` `l` | | Copy the content, copy the link | |
| `f` | Expand the panel | Expand the panel | |
| `+` `-` `0` | | | Zoom and fit |
| Esc | Back to the overview | Back to the list | Close |

## Layout

- `crates/core`: the model and every rule (status, periods, order, lists). No UI and no network.
- `crates/app`: the window.
- `fixtures/`: an invented board with its texts and pictures, written by `scripts/fixture.py`.

## Test

```bash
cargo test --workspace
```

The render test drives the real window off screen, so nothing opens. Set `CAPTURES=<folder>` to keep a PNG of each state. `cargo bench` reports how long a frame takes to build.

## Credits

Outline icons come from [Lucide](https://lucide.dev) under the ISC license, in `crates/app/LICENSE-LUCIDE`.

## License

MIT, in `LICENSE`.
