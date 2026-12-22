# Local CLI vs Direct API

i-dream calls Claude through the local `claude` CLI or through the Anthropic API. `[budget] use_claude_code_cli` picks one. The default is `false` (API); the CLI is the better choice with a Pro or Max plan.

| Mode | Setting | Billing | Needs |
|---|---|---|---|
| **Local CLI** | `use_claude_code_cli = true` | Claude subscription | `claude` installed and logged in |
| **Direct API** (default) | `use_claude_code_cli = false` | Per token, on your API key | `ANTHROPIC_API_KEY` |

## What makes model calls

| Caller | When |
|---|---|
| Dreaming, metacog and introspection extractors | `i-dream reader recon`, once a day |
| Weekly naming, source check and project briefs | `i-dream reader run`, once a week |
| Manual phases | `i-dream dream sws`, `rem` or `wake` |

The daemon's own cycle makes none. An extractor run is capped by `max_tokens_per_cycle` (default 70000).

## Which to pick

| Case | Mode |
|---|---|
| You have a Pro or Max plan | CLI: no per-token charge |
| You have only an API key | API |
| CI, containers, headless hosts | API: the CLI login is interactive |

## How to switch

Edit `~/.claude/subconscious/config.toml`. The file must hold every section, so start from [`config.toml.example`](../config.toml.example) if you have none.

```toml
[budget]
use_claude_code_cli = true
claude_code_cli_path = "/Users/you/.local/bin/claude"
```

For API mode, set `use_claude_code_cli = false` and put the key in `~/.claude/subconscious/.env`:

```
ANTHROPIC_API_KEY=sk-ant-...
```

Restart the daemon. Under launchd:

```bash
i-dream service stop
i-dream service start
```

The reader reads the config on every run, so it needs no restart.

## Which mode is in use

```bash
i-dream config          # look at use_claude_code_cli under [budget]
```

In CLI mode the daemon runs `claude --print --safe-mode --tools ""` with the prompt on stdin, from `/tmp`, with `ANTHROPIC_API_KEY` removed from the child's environment.

## When neither works

With `use_claude_code_cli = false` and no key, the daemon still starts, and its cycle fails with:

```
API client unavailable — set ANTHROPIC_API_KEY or enable budget.use_claude_code_cli
```

Logs are in `~/.claude/subconscious/logs/i-dream.log.YYYY-MM-DD`.

## Token accounting

Both modes count tokens. The CLI reports them as JSON; an older CLI without that output gives an estimate from the text length, with a warning in the log. Each extractor run appends one row to `~/.claude/subconscious/logs/extractor-spend.jsonl`.

## Source

- [`src/api.rs`](../src/api.rs): both clients and the CLI arguments
- [`src/config.rs`](../src/config.rs): `BudgetConfig`
- [`src/daemon.rs`](../src/daemon.rs): `run_extractors`
