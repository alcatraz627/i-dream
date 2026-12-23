<p align="center">
  <img src=".github/readme/banner.svg" alt="i-dream" width="100%">
</p>

# i-dream

**i-dream finds the mistakes Claude Code keeps making with you, and helps turn them into fixes.**

It runs on your Mac. Every day it reads what your Claude Code sessions left behind: recorded mistakes, pinned notes, backlog proposals, checkpoints. Once a week it puts the strongest repeats on one page, at most seven. You agree or disagree, and the ones you agree with go to your backlog.

```
 your sessions ─► daily read ─► weekly page ─► your answers ─► backlog ─► did it drop?
 mistakes, pins,  joins repeats  names up to    agree, or       fixes to    counts per
 proposals, ...   across sources 7 problems     say why not     build       mistake
```

## The parts

| Part | What it does | Where |
|---|---|---|
| Command line | Everything below is a command: `i-dream -h` | `src/main.rs`, `src/cli.rs`; the help pages are `src/help.rs` |
| Background service | Reads finished sessions and keeps the stores tidy | `src/daemon.rs` |
| Its answers to a session | The briefing at the start, the rules for a prompt, and your corrections as votes | `src/hook_server.rs` |
| Reader | The daily read and the weekly page | `src/reader/` |
| Learning modules | Pull patterns out of sessions. These call a model, so they cost tokens | `src/modules/`, `src/consolidation/` |
| Notes and holds | Decide which hint, nudge or hold fits a prompt or a tool call. Every call waits for this | `src/at_action.rs` |
| Hooks | Connect the two above to Claude Code | `src/hooks.rs` |
| Paid work | Whether work that costs tokens may start now | `src/paid_work.rs` |
| Menu bar app | Shows whether it is alive, what moved and what waits on you | `tools/widget2/` |

`tools/menubar/` is the old menu bar app. It is kept for reference and refuses to build.

## Use it

```bash
i-dream status               # is it alive, one screen
i-dream reader               # the latest findings
i-dream verify               # is each stage really producing output
i-dream reader run --dry-run # name this week's problems without making a page (calls a model)
i-dream widget status        # the menu bar app
```

Setting it up on a new machine: [docs/setup.md](docs/setup.md). What the menu bar app shows: [docs/36-reading-the-widget.md](docs/36-reading-the-widget.md).

## Change it

```bash
cargo test                   # the tests
bash scripts/install.sh      # build, install and restart the service
```

Never copy a build over `~/.local/bin/i-dream` by hand. macOS kills a signed program that was overwritten in place, and the install script avoids that. The rest is in [CONTRIBUTING.md](CONTRIBUTING.md).

Where to start when something looks wrong:

| What looks wrong | Start at |
|---|---|
| A rule from a dream fits the prompt badly, or a correction counts against the wrong rule | `rules_for_prompt` and `vote_on_surfaced_intentions` in `src/hook_server.rs` |
| A hint, nudge or hold (`[i-dream:…]`) fires at the wrong time | its pattern, in `i-dream promotions`; then `src/at_action.rs` |
| Upkeep did not run while you were away | `should_consolidate` in `src/daemon.rs` |
| The nightly paid parts did not run, or ran while paused | `src/paid_work.rs`, `src/pause.rs` |
| A night spent more than its budget | `run_extractors` in `src/daemon.rs`. The daily read starts it; the background service does not |
| The weekly page shows one mistake twice, or one you declined | the clusters, `still_declined` and `forward` in `src/reader/join.rs`; your answers are read in `src/reader/land.rs` |
| A fix is said to have helped, or not, and that looks wrong | `src/reader/effect.rs` |
| A lesson that is no longer true is still shown | `src/consolidation/forgetting.rs` |
| New sessions get nothing from i-dream | `i-dream verify`, then `src/hooks.rs` |
| The menu counts items for you wrongly | `awaitingItems` in `tools/widget2/Sources/Record.swift`; `Dropdown.swift` words it |
| Weekly counts of a mistake are off | `slug_trends` in `src/reflect.rs` |
| The text of a record is cut short | `clip` in `src/reader/evidence.rs` |
| The same pattern is stored twice | `normalize_pattern` in `src/modules/dreaming.rs` |
| A health row is red but all is well | `src/verify.rs` |

## What is in this folder

| Folder | Holds |
|---|---|
| `src/` | The Rust program |
| `tests/` | Command line and data contract tests |
| `tools/` | The menu bar app, and the old one |
| `scripts/` | Install, undo, gate replay, and the readers for four event sources |
| `static/` | Two graph libraries the old HTML dashboard uses (`src/dashboard.rs`). The current one is `tools/widget2/web/` |
| `docs/` | Current docs. [docs/README.md](docs/README.md) lists them |
| `docs/history/` | Old designs and plans, kept for the record |

Its data lives outside this folder, in `~/.claude/subconscious/` and `~/.claude/i-dream/`.

## License

[MIT](LICENSE.md)
