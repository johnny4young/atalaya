<div align="center">
  <img src="assets/icon.svg" width="112" alt="">
  <h1>Atalaya</h1>
  <p><strong>All your GitHub repositories on one board, and at a glance the one that needs you.</strong></p>
  <p>
    <a href="https://github.com/johnny4young/atalaya/actions/workflows/ci.yml"><img src="https://github.com/johnny4young/atalaya/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
    <a href="https://github.com/johnny4young/atalaya/releases"><img src="https://img.shields.io/github/v/release/johnny4young/atalaya?include_prereleases&label=release" alt="Latest release"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
  </p>
</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/dark.png">
  <img src="docs/images/board.png" alt="The board: nine projects with their status, PRs, issues, bugs, commits and unreleased work, and below, the PRs that fail">
</picture>

## Why

GitHub shows one repository at a time. With ten of them, knowing where you stand means opening ten pages, and what matters hides in between: a PR that has been red since yesterday, two PRs that change the same file, forty commits nobody released, a security alert in the project you do not look at.

Atalaya, Spanish for *watchtower*, puts them all in one window. You open it, look for red and amber, and know where to go next.

## What it answers

| You ask | Where it is |
|---|---|
| What is broken right now? | **Status** puts first what fails, then what needs a look, and says why |
| Which PRs can I merge, and in what order? | Each PR with its CI and conflicts, and a suggested order for those that share files |
| What happened while I was away? | Everything since your last visit, today, this week, this month or the ones before |
| Is it time for a release? | The commits waiting since the last one. Amber means there are features or fixes to release, once the usual time of that project went by, if it is known |
| Who else is working with me? | PRs and issues from others in your repositories, and yours in public repositories of others |

In the table, every column title, count and state icon explains itself when you rest the pointer on it.

![The PRs column explained: what it counts, over which period, and what each icon means](docs/images/explained.png)

PRs and issues open right there, with their text, screenshots, comments, diffs and the error of the check that failed. One click copies the content as Markdown, ready for an issue, a chat or an agent.

![A PR open in the app: its text and tables on one side, screenshots, the failed check and the diff on the other](docs/images/reading.png)

## Yours, and light

- **It only reads.** Nothing changes on GitHub.
- **It never sees your key.** Every question goes through [GitHub CLI](https://cli.github.com), with the session you already have. Pictures are downloaded from GitHub without it.
- **What it reads stays on your computer.** There is no server and no telemetry.
- **It is native.** Written in Rust and drawn by the graphics card with [GPUI Kit](https://crates.io/crates/gpui-kit), with no browser inside.
- **It speaks English and Spanish**, in light and dark.

## Install

Download it from [Releases](https://github.com/johnny4young/atalaya/releases):

| System | File |
|---|---|
| macOS 12 or later, Apple Silicon or Intel | `Atalaya-<version>-macos.dmg` |
| Windows 10 or 11 | `Atalaya-<version>-windows-x86_64-setup.exe`, or the `.zip` to run it without installing |
| Debian 12 or later, Ubuntu 22.04 or later | `atalaya_<version>_amd64.deb` or `arm64` |
| Other Linux with glibc 2.35 or later | `atalaya-<version>-linux-<processor>.tar.gz` |

On Ubuntu 22.04 and Debian 12 the window stays black without a graphics card, as in a virtual machine.

On macOS, and on Windows with the installer, Atalaya finds new versions, checks that they are signed by its author and offers to install them. It sends nothing about you or your repositories. In the other packages, the header shows the new version and a click copies the command that installs the `.deb` or downloads the others.

You also need [GitHub CLI](https://cli.github.com) 2.48 or later. The one Debian and Ubuntu ship is older, so install it from its own page. If it is missing, is too old or has no session, the window guides you.

The macOS package is notarized. The Windows ones are not signed yet, so Windows asks before opening them the first time: choose *More info* and then *Run anyway*. `SHA256SUMS` lets you check what you downloaded.

To try it with an invented board, without a connection or an account:

```bash
git clone https://github.com/johnny4young/atalaya && cd atalaya
cargo run --release -- --demo fixtures/board.json
```

## Use it

The first time it takes your repositories with recent work and opens the list so you can change them. The number of repos in the header opens it again.

| Key | On the board | Reading | In a screenshot |
|---|---|---|---|
| Arrows | Move the selection | Scroll | Previous and next |
| Enter | Open the first item | | |
| `j` `k` | | Next and previous | |
| `c` `l` | | Copy the content, copy the link | |
| `f` | Expand the panel | Expand the panel | |
| `+` `-` `0` | | | Zoom and fit |
| Esc | Back to the overview | Back to the list | Close |

Global shortcuts (`⌘` on macOS, `Ctrl` on Windows and Linux):

| Shortcut | Action |
|---|---|
| `⌘K` | Open commands (jump to any repo, space, tab, period, or action) |
| `⌘1`–`⌘7` | Switch period (last visit, today, 24 h, this/last week, this/last month) |
| `⌘O` | Choose repositories |
| `⌘R` | Refresh now |
| `⌘E` | Expand or shrink the panel |
| `⌘⇧C` | Copy current list as Markdown |
| `⌘⇧T` / `⌘⇧L` | Switch theme / switch language |

Drag the border between the board and the panel to share the window between them; a double click resets it.

<details>
<summary><strong>How often it asks GitHub, and where it keeps things</strong></summary>

It refreshes every minute while the window is in front, every five when it is not, and when you click the time in the header. One question for every ten repos, or fewer with many open PRs, tells which changed, and only those are read. With few requests left it waits for the limit to reset.

What it knows lives in the folder your system gives to apps (`~/Library/Application Support/Atalaya` on macOS), or in `ATALAYA_HOME`, and on macOS and Linux only you can read it. Each `gh` account has its own board, repos, texts and pictures in `accounts/<name>`; theme, language and height are shared. A repo you take off the board takes its texts and pictures with it at the next refresh. `atalaya.log` keeps the errors, and the times the window stopped answering.

Only one copy of Atalaya can be open with the same folder. A board given as a file is only read, so it can always be opened.

</details>

## Build it

```bash
cargo run --release
```

On Debian and Ubuntu, `scripts/linux-libraries.sh` installs what it needs first. On macOS, `scripts/bundle.sh` builds `dist/Atalaya.app`.

- `crates/core`: the model and every rule (status, periods, order, lists). No UI and no network.
- `crates/github`: reads GitHub through `gh` and keeps what it read on disk.
- `crates/app`: the window.
- `fixtures/`: an invented board with its texts and pictures, written by `scripts/fixture.py`.

```bash
cargo test --workspace
```

The window tests drive the real one off screen, so nothing opens, over an invented board and an invented GitHub. Set `CAPTURES=<folder>` to keep a PNG of each state. `cargo bench` reports how long a frame takes to build.

To publish a version, change it in `Cargo.toml`, run `cargo build` so `Cargo.lock` follows, merge both, and push the tag `v<version>`: the packages are built, tried and published from there.

`scripts/update-key.sh` makes the key that signs them, once, on a Mac: its private half stays in the Keychain and in the `UPDATE_KEY` secret, and `packaging/update-key.txt` has the other one. Without both, no version is published. `scripts/try-update.sh` and `scripts/try-update.ps1` check that an installed app replaces itself.

`scripts/signing-secrets.sh` keeps in the repository the Developer ID of that Mac and the key that notarizes, and without them no version is published either. To try both without publishing, run the workflow by hand: `gh workflow run release.yml`.

## Contributing & Security

See [CONTRIBUTING.md](CONTRIBUTING.md) for development setup and guidelines, and [SECURITY.md](SECURITY.md) to report vulnerabilities privately.

## Credits

Outline icons come from [Lucide](https://lucide.dev) under the ISC license, in `crates/app/LICENSE-LUCIDE`.

## License

[MIT](LICENSE)
