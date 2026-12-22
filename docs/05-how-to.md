# i-dream: How-To Guide

Common tasks with the command line and the menu bar app. For what i-dream is, read the
[README](../README.md).

---

## Quick Start

```bash
# 0. Build + install the CLI binary (run after every code change you want live:
#    the launchd jobs run the INSTALLED binary, not your working tree)
bash scripts/install.sh

# 1. Build and install the menu bar widget (run once)
i-dream widget install

# 2. Install the hooks and the daemon (run once)
i-dream hooks install
i-dream service install
```

The model work is done by `i-dream reader recon` (daily) and `i-dream reader run` (weekly), which need a scheduler: see [Step 8 of setup](setup.md#step-8-schedule-the-reader).

---

## Menu Bar Widget

The widget lives in your macOS menu bar. Click the icon to open the dropdown.

What the menu shows, row by row, is in [Reading the widget](36-reading-the-widget.md). The dashboard it opens is described in [Dashboard power user](38-dashboard-power-user.md). The widget's source is `tools/widget2/`.

Everything about the widget goes through the CLI:

```bash
i-dream widget install     # build, copy to ~/Applications, start at login
i-dream widget status      # build freshness, install, running, at-login
i-dream widget logs        # tail ~/Library/Logs/i-dream-bar/i-dream-bar.log
```

To restart the daemon: `i-dream service stop`, then `i-dream service start`.

---

## Daemon CLI

```bash
i-dream status                   # daemon state, lanes, queue
i-dream start                    # run in the foreground (debugging)
i-dream start --daemonize        # run in the background with a pid file
i-dream stop                     # stop the daemon
i-dream reader                   # latest findings
i-dream reader recon --dry-run   # read and join the streams: nothing saved, no model calls
i-dream reader recon             # the daily job (spends tokens)
i-dream dream all                # the daemon's free upkeep cycle
i-dream dream sws                # one paid dream phase: sws, rem or wake
i-dream verify                   # outcome checks, exits 1 on a failing row
i-dream dashboard --no-open      # regenerate ~/.claude/subconscious/dashboard.html only
i-dream brief-projects           # per-project SessionStart briefs (spends tokens)
i-dream graph-metrics --snapshot # write dreams/graph-metrics.json + snapshot
i-dream widget start             # launch the installed menu bar widget
i-dream widget logs              # tail ~/Library/Logs/i-dream-bar/i-dream-bar.log
i-dream inspect dreaming         # dreaming data (patterns, associations, insights)
i-dream inspect metacog          # metacog data
i-dream config                   # config in effect
i-dream prune --dry-run          # preview trimming of the large logs
```

---

## Data Location

The daemon's data is under `~/.claude/subconscious/`:

```
~/.claude/subconscious/
├── dreams/
│   ├── patterns.json          behavioral patterns
│   ├── associations.json      links between patterns
│   ├── journal.jsonl          one entry per dream cycle
│   └── insights.md            promoted insights
├── metacog/
│   ├── audits/                calibration records
│   └── calibration.jsonl      calibration timeline
├── logs/
│   ├── i-dream.log.YYYY-MM-DD daily logs
│   └── signals.jsonl          what each prompt signalled
├── hooks/                     the installed hook scripts
├── daemon.sock                hook socket
├── state.json                 cycle counts, token totals, last activity
└── dashboard.html             last generated dashboard
```

The reader's data is under `~/.claude/i-dream/reader/`: `daily/` (one recon per day), `runs/<week>/` (each weekly run) and `state.json`.

---

## Build and Install

### Widget

```bash
i-dream widget build       # compile into tools/widget2/build/ (does not touch the running widget)
i-dream widget install     # rebuild, replace the running widget, register the LaunchAgent
i-dream widget uninstall   # remove the LaunchAgent and the app
i-dream widget logs        # tail ~/Library/Logs/i-dream-bar/i-dream-bar.log
i-dream widget status      # build freshness, install, running, at-login
```

These run `tools/widget2/build.sh` and `tools/widget2/install.sh`. Do not run `tools/menubar/build.sh`; it refuses to run so it cannot kill the live widget.

### Daemon LaunchAgent

```bash
i-dream service install    # register ~/Library/LaunchAgents/dev.i-dream.daemon.plist
i-dream service start      # start via launchctl
i-dream service stop       # stop via launchctl
i-dream service uninstall  # remove LaunchAgent
```

> **Note:** There are two separate LaunchAgents: one for the widget (`dev.i-dream.bar`)
> and one for the daemon (`dev.i-dream.daemon`). They are independent. You can run one
> without the other.

### Pause

Switchboard, Agents, Permissions, the **i-dream** card. The switch and its conditions live there; i-dream only reads them (`src/pause.rs`, policy key `idream.run`).

| To pause | Do |
|---|---|
| For good | Drag the card to Blocked. Drag it back to resume |
| Until a time | Open the card, then its clock |
| While a condition holds | Open the card, New rule, Blocked, then a condition: a usage meter, hours and days, a limit's reset, or the signed-in account |

| While paused | |
|---|---|
| Stops | The daily read, the weekly page, the mistake review, the audit card, the daemon's upkeep, and every hint, nudge, rule and brief in a session |
| Keeps going | Log cleanup, the record of what you say about replies, and runs you start by hand |
| Afterwards | Late jobs run at the next daily run (11:00 or 19:00). `verify` excuses late runs for 36 hours |

`i-dream status --json` carries `paused` while it lasts, and the menu says "paused" with the reason.

### Hints, nudges and gates

| | When | Effect |
|---|---|---|
| Hint | A prompt matches its words | Adds a line beside the prompt. Silent when the prompt says halt, stop, wait or ask me |
| Nudge | A tool call matches its trigger | Adds a line beside the call. Skips commands that only read, and scratch files |
| Gate | A nudge whose mistake came back on a file it was shown for | Denies the first matching call of a session and says why. The same call then passes |

```bash
i-dream promotions                  # every hint and nudge, its state and how often it fired
i-dream promotions --gate <id8>     # make a live nudge hold the call
i-dream promotions --ungate <id8>   # back to a nudge; it stays one until you say otherwise
```

A trigger in `~/.claude/i-dream/interventions.json` can hold more than a tool and a pattern:

| Field | Fires only when |
|---|---|
| `content_pattern` | what is being written matches |
| `done_pattern` | what is being written does not match, so the lesson is not followed yet |
| `on_existing` | the file already exists |
| `reads` | set it for a lesson about a command that changes nothing; others skip those |

---

## Troubleshooting

**The daemon is not running**

`i-dream status` says whether it is. A start that leaves no `~/.claude/subconscious/daemon.pid` failed; check the log:

```bash
tail -100 ~/.claude/subconscious/logs/i-dream.log.$(date +%Y-%m-%d)
```

**No new patterns or insights**

The daemon's cycle writes none. They come from `i-dream reader recon`. Check in this order:

1. The job is scheduled and ran (`~/.claude/subconscious/logs/i-dream.log.*`).
2. The usage gate was open. A closed gate logs `extractors held`.
3. The model is reachable: see [CLI or API](09-cli-vs-api.md).

**Two widget instances**

`i-dream widget install` stops every running instance and retires the older widget's LaunchAgent
before it starts the new one. If you still see two instances, run:

```bash
i-dream widget uninstall
i-dream widget install
```

---

## Architecture Overview

```
Claude Code sessions ── hooks ──▶ daemon.sock ──▶ Daemon
                                                    │ free upkeep cycle
                                                    ▼
Event streams (atone, affirm, …) ──▶ reader ──▶ ~/.claude/subconscious/
                                      │  daily: join + paid extractors
                                      │  weekly: name clusters
                                      ▼
                                 decision page
```

See [the reader spec](32-reader-spec.md).
