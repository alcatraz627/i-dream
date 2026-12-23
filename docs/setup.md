# Usage Guide

Complete setup instructions for running i-dream on a new system.

---

## Prerequisites

| Requirement | Version | Purpose |
|-------------|---------|---------|
| **Rust** | 1.88+ | Compiles the daemon |
| **python3** | any | The session start, prompt signal and stop hooks run it to talk to the daemon |
| **Claude Code CLI** or an Anthropic API key | latest | Claude access for the model calls (see Step 3) |
| **Claude Code** | latest | The CLI tool whose sessions i-dream processes |

### Optional

| Requirement | Purpose |
|-------------|---------|
| **Xcode Command Line Tools** | Required on macOS for compiling the menu-bar widget |
| **jq** | The session-start hook uses it to send the working directory and session id |

---

## Step 1: Install Rust

If you don't have Rust installed:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

Verify:

```bash
rustc --version   # should show 1.88+
cargo --version
```

## Step 2: Check python3

```bash
python3 --version
```

## Step 3: Choose your billing mode

i-dream calls Claude in one of two ways. [`docs/09-cli-vs-api.md`](09-cli-vs-api.md) compares them.

| Mode | Config | Billing |
|------|--------|---------|
| **Local CLI** (recommended) | `use_claude_code_cli = true` | Claude subscription |
| **Direct API** (default) | `use_claude_code_cli = false`, plus an API key | Per-token API credits |

For CLI mode, set the two `[budget]` keys in the config file you create in Step 5. Give the full path: a launchd job does not inherit your shell's `PATH`.

```toml
use_claude_code_cli = true
claude_code_cli_path = "/Users/you/.local/bin/claude"
```

For API mode, add your key to `~/.claude/subconscious/.env` in the format of [`.env.example`](../.env.example). The daemon and the reader both load that file.

## Step 4: Clone and build

```bash
git clone https://github.com/alcatraz627/i-dream.git
cd i-dream
bash scripts/install.sh
```

`scripts/install.sh` builds the release binary, installs it to `~/.local/bin` and `~/.cargo/bin`, copies the sessions, memory, checkpoints and skill-usage extractors under `~/.claude/`, and reloads any i-dream LaunchAgents. Put `~/.local/bin` on your `PATH`.

## Step 5: Create the config file

The daemon keeps its data under `~/.claude/subconscious/`. With no config file it runs on the defaults. To change a value, copy the whole example and edit it:

```bash
mkdir -p ~/.claude/subconscious
cp -n config.toml.example ~/.claude/subconscious/config.toml
i-dream config                  # prints what is in effect
```

The file may hold only the lines you changed; every other key keeps its default. [`docs/12-config-reference.md`](12-config-reference.md) lists each key.

## Step 6: Install Claude Code hooks

i-dream integrates with Claude Code via hooks in `~/.claude/settings.json`:

```bash
i-dream hooks install
```

This registers hooks on five events:

| Event | Purpose |
|------|---------|
| `SessionStart` | Returns the project brief and active intentions to the session |
| `PostToolUse` | Activity signal and metacog sampling |
| `Stop` | Records the session end |
| `UserPromptSubmit` | Records corrections, and delivers rules and hints that match the prompt |
| `PreToolUse` | Delivers nudges before a matching tool call |

Verify:

```bash
i-dream hooks status
```

To remove hooks later:

```bash
i-dream hooks uninstall
```

## Step 7: Start the daemon

```bash
i-dream service install     # macOS: LaunchAgent that keeps the daemon running
i-dream status
```

Without launchd, use `i-dream start -d`.

The daemon:

1. Receives hook events on `~/.claude/subconscious/daemon.sock`
2. Runs a free upkeep cycle when the machine is idle, or after 24 hours without one (valence collection, expiry, domain extractors, retention)
3. Leaves the model calls to the reader (Step 8)

## Step 8: Schedule the reader

The daemon spends no model tokens, so without this step no patterns, associations, insights or pages are written. Two commands do the paid work:

| Command | How often | What it does |
|---------|-----------|--------------|
| `i-dream reader recon` | daily | Reads every stream, then runs the dreaming, metacog and introspection extractors |
| `i-dream reader run` | weekly | Names the strongest clusters and puts them on a decision page |

The weekly page needs `~/.claude/scripts/decision-page/decision-page.sh` and its server on `127.0.0.1:5106`, which are not part of i-dream. Without them `reader run` stops before any model call, so schedule only the daily command.

On a machine where the gcc daily run already starts these (jobs `idream-daily` and `idream-weekly` in `~/.claude/scripts/daily-run/jobs.json`), skip this step.

On macOS, one LaunchAgent for the daily read:

```bash
cat > ~/Library/LaunchAgents/dev.i-dream.reader-daily.plist <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>dev.i-dream.reader-daily</string>
  <key>ProgramArguments</key><array>
    <string>$HOME/.local/bin/i-dream</string><string>reader</string><string>recon</string>
  </array>
  <key>StartCalendarInterval</key><dict><key>Hour</key><integer>11</integer><key>Minute</key><integer>0</integer></dict>
</dict></plist>
PLIST
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/dev.i-dream.reader-daily.plist
```

For the weekly page, make a second file with the label `dev.i-dream.reader-weekly`, the last argument `run`, and `<key>Weekday</key><integer>2</integer>` (Tuesday) inside `StartCalendarInterval`. Elsewhere, run the same two commands from cron.

`i-dream status` lists only jobs in the gcc schedule registry, so it does not show these two.

### Run it by hand

```bash
i-dream reader recon --dry-run   # read and join only: nothing saved, no model calls
i-dream reader recon             # the daily job (spends tokens)
i-dream reader                   # the latest findings
i-dream dream all                # the daemon's free cycle, no model calls
i-dream dream sws                # one paid phase: sws, rem or wake
```

### Inspect module state

```bash
i-dream inspect dreaming       # Patterns, associations, insights
i-dream inspect metacog        # Calibration scores, bias detection
i-dream inspect intuition      # Valence memory, priming cache
i-dream inspect introspection  # Reasoning chain analysis
i-dream inspect prospective    # Active intentions, fire log
```

### Other commands

```bash
i-dream dashboard                    # Open the dashboard
i-dream dashboard --no-open          # Generate the HTML snapshot only

i-dream widget start                 # Launch the installed widget
i-dream widget stop                  # Quit it
i-dream widget logs                  # Tail ~/Library/Logs/i-dream-bar/i-dream-bar.log

i-dream brief-projects --cwd "$PWD"  # Write this project's brief (spends tokens)
i-dream graph-metrics --snapshot     # Graph metrics plus a snapshot
i-dream prune --dry-run              # Preview trimming of the large logs

i-dream domain list                  # Domains and what the reader read from each
i-dream contract                     # How another system feeds i-dream
i-dream contract --install           # Write ~/.claude/i-dream/CONTRACT.md

i-dream thread add "loose end" --target-file path/to/file.rs
i-dream thread list                  # Open threads (they close after 14 days)
i-dream thread resolve <id>          # or: reopen <id>

i-dream pin add --help               # Pin an insight; the reader reads pins
```

`i-dream <command> --help` gives the flags of each command.

## Step 9: macOS menu-bar widget (optional)

A native SwiftUI status-bar app. Click its icon to see whether i-dream is alive,
what moved since you last looked, and what waits on you, then open the dashboard
from any row. Its source is `tools/widget2/`:

```bash
i-dream widget install     # Compile, copy to ~/Applications, start at login
i-dream widget status      # Build freshness, install, running, at-login
i-dream widget logs        # Tail ~/Library/Logs/i-dream-bar/i-dream-bar.log
i-dream widget restart     # Stop, then start
```

`i-dream widget build` compiles without installing. The same steps exist as
scripts: `tools/widget2/build.sh` and `tools/widget2/install.sh`. Do not use the
old `tools/menubar/build.sh`; it refuses to run so it cannot kill the live widget.

## Step 10: Verify everything works

```bash
i-dream status                     # daemon
i-dream hooks status               # five events installed
i-dream domain list                # domains the reader will read
i-dream reader recon --dry-run     # event counts per stream, no model calls
i-dream verify                     # outcome checks; rows fail until the reader has run
cargo test                         # in the repo
```

---

## Stopping and uninstalling

```bash
# Stop and remove the daemon service
i-dream service uninstall      # or `i-dream stop` if you used `start -d`

# Remove the reader's schedule (Step 8)
launchctl bootout gui/$(id -u)/dev.i-dream.reader-daily
trash ~/Library/LaunchAgents/dev.i-dream.reader-daily.plist

# Remove hooks
i-dream hooks uninstall

# Remove menu-bar widget
i-dream widget uninstall

# Remove data (irreversible)
rm -rf ~/.claude/subconscious ~/.claude/i-dream
```

## Troubleshooting

### Daemon won't start

```bash
# Check if already running
i-dream status

# Check for stale PID file
cat ~/.claude/subconscious/daemon.pid
ps aux | grep i-dream

# Remove stale PID and retry
rm ~/.claude/subconscious/daemon.pid
i-dream start -d
```

### No patterns

- Check that the reader has run: `i-dream reader` shows the latest findings (Step 8)
- If using direct API mode, check that the key is in `~/.claude/subconscious/.env`
- If using CLI mode, verify `claude` is reachable: `which claude` (or check `budget.claude_code_cli_path` in config)
- Check daemon logs: `cat ~/.claude/subconscious/logs/i-dream.log.*`
- Ensure Claude Code sessions exist: `ls ~/.claude/projects/`
- Run with debug logging: `i-dream reader recon --log-level debug` (spends tokens)

### Socket connection errors

- Verify python3 is available: `which python3`
- Check socket file exists: `ls ~/.claude/subconscious/daemon.sock`
- If stale, remove it: `rm ~/.claude/subconscious/daemon.sock && i-dream start -d`

### Widget not showing data

- Build may be stale: `i-dream widget status`
- Rebuild and reinstall: `i-dream widget install`
- Check widget logs: `i-dream widget logs`

---

## Data safety

- All data is local: nothing leaves your machine except Claude analysis calls (direct API or local CLI)
- Session transcripts are read-only (i-dream never modifies Claude Code data)
- The daemon respects token budgets and hard timeouts
- Hooks talk to the daemon over a local socket with a short timeout; the prompt-hint and pre-tool hooks run inline, so they add a little time to a turn
