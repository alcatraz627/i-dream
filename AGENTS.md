---
reader: agent
---
# i-dream agent guide

Rust CLI and daemon in `src/`, menu bar app in `tools/widget2/` (its own guide: `tools/widget2/AGENTS.md`). What the product does: `README.md`. Current design docs: `docs/README.md`.

## Layout

The parts and where they live, and where to start for a symptom: the two tables in `README.md`. Facts the file names do not tell:

| Fact | Where |
|---|---|
| Two things speak to a session. Hints, nudges and holds (`[i-dream:id]`) are decided in the hook process, `src/at_action.rs`. Rules from dreams and the start briefing come from the daemon over a socket, `src/hook_server.rs` | `src/hooks.rs` writes the scripts for both |
| The daemon's own cycle makes no model calls | `check_and_run` in `src/daemon.rs` |
| Paid work runs in `reader recon` (daily) and `reader run` (weekly), started by the gcc daily run (`~/.claude/scripts/daily-run/jobs.json`) | `src/reader/mod.rs`, `src/paid_work.rs` |
| The pause is a Switchboard policy, `idream.run` | `src/pause.rs` |
| The headline in the menu, and what counts as waiting on the owner | `tools/widget2/Sources/Dropdown.swift`, `Record.swift` |
| Mistake counts per week on Landing | `src/reflect.rs`, not the page |
| Data | `~/.claude/subconscious/`, `~/.claude/i-dream/` |

## Build and test

```bash
cargo test                                                                  # about 10 s once built
python3 ~/.claude/scripts/suites/suites.py changed                          # what your edits call for (tests/suites.json)
s4s run --for 12m --needs heavy --why "..." -- python3 ~/.claude/scripts/suites/suites.py breaks
```

## Before calling a change done

1. `cargo test` passes. A new promise to the owner gets a row under `breaks` in `tests/suites.json`.
2. A change to `at_action.rs` is run on real calls: every tool call in every session waits for it, and it must print nothing and exit 0 on any fault.
3. `CHANGELOG.md` has a line for anything the owner would notice.
4. Installed with `bash scripts/install.sh`, then `i-dream hooks install` when `hooks.rs` changed, then `i-dream verify`.

## Release

A push to `master` runs CI. Nothing deploys from it; `scripts/install.sh` is the release. Never `cp` over `~/.local/bin/i-dream`: macOS kills a signed program overwritten in place.

## Constraints

- A hook never fails or delays a session. A slow pattern is left out, and all patterns together get two seconds.
- `src/dashboard.rs` and `tools/menubar/` are the old surfaces. They stay until the owner says otherwise.
- A note test runs until 6 January 2027 (`scripts/note-test.py`). Until it is read, leave the wording, triggers and timing of hints and nudges alone, or the two sides stop being alike.
- Never quote the `effect` row of `i-dream verify` without the rate for unfixed mistakes beside it.
- Trigger patterns are written for Python; `from_python` in `src/at_action.rs` translates them.
- Character to keep: the four looks, the night sky, and the drawings that move when pointed at.
