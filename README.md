# Atalaya

A native desktop board for all your GitHub repositories at once: open PRs with their CI, issues, bugs, finished work, unreleased commits and what changed since you last looked. Written in Rust with [GPUI Kit](https://crates.io/crates/gpui-kit), with no web view.

*Atalaya* is Spanish for watchtower.

> **Early stage.** It reads a saved snapshot. It does not connect to GitHub yet, and the interface is in Spanish.

## Run it

```bash
cargo run --release -- --demo fixtures/board.json
```

`--demo` plays made-up events so you can see how the board reacts. On macOS, `scripts/bundle.sh [board.json]` builds `dist/Atalaya.app`.

Arrow keys move the selection and Esc goes back to the overview.

## Layout

- `crates/core`: the model and every rule (status, periods, order, lists). No UI and no network.
- `crates/app`: the window.
- `fixtures/board.json`: an invented board, written by `scripts/fixture.py`.

## Test

```bash
cargo test --workspace
```

The render test drives the real window off screen, so nothing opens. Set `CAPTURES=<folder>` to keep a PNG of each state. `cargo bench` reports how long a frame takes to build.

## Credits

Outline icons come from [Lucide](https://lucide.dev) under the ISC license, in `crates/app/LICENSE-LUCIDE`.
