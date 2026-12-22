# Config Reference

Settings live in **`~/.claude/subconscious/config.toml`**. The environment variables i-dream reads for configuration are `ANTHROPIC_API_KEY` (API mode only) and `RUST_LOG` (log filter). See [`.env.example`](../.env.example).

- With no config file, every key takes the default below.
- A file must hold every section and key, apart from `[ingestion]`, `[limits]` and a few newer keys. A file with only the lines you changed fails to load. Start from [`config.toml.example`](../config.toml.example), which holds every key.
- `i-dream config` prints what is in effect. `i-dream config set <key> <value>` changes the few keys a UI may change; a wrong key lists them.

---

## The keys most often changed

| Key | Default | Effect |
|---|---|---|
| `[budget] use_claude_code_cli` | `false` | `true` bills model calls to your Claude subscription through the `claude` CLI. See [`09-cli-vs-api.md`](09-cli-vs-api.md). |
| `[budget] max_tokens_per_cycle` | `70000` | Token budget of one extractor run (`i-dream reader recon`). |
| `[idle] threshold_hours` | `4` | Hours of inactivity before the daemon's free upkeep cycle. |

---

## Section by section

### `[daemon]`

| Key | Default | Notes |
|---|---|---|
| `socket_path` | `~/.claude/subconscious/daemon.sock` | Read by nothing. The socket is always `daemon.sock` in the data dir. |
| `log_level` | `"info"` | Read by nothing. Use `--log-level` or `RUST_LOG`. |

### `[idle]`

When the daemon runs its upkeep cycle. The cycle makes no model calls.

| Key | Default | Notes |
|---|---|---|
| `threshold_hours` | `4` | Inactivity before a cycle is eligible. |
| `check_interval_minutes` | `15` | How often the daemon checks. |
| `activity_signal` | `~/.claude/subconscious/.last-activity` | The file's mtime marks the last activity. |
| `max_gap_hours` | `24` | A cycle also runs this long after the last one, idle or not. `0` turns it off. |

### `[budget]`

| Key | Default | Notes |
|---|---|---|
| `max_tokens_per_cycle` | `70000` | Shared by one run of the dreaming, metacog and introspection extractors. |
| `max_runtime_minutes` | `10` | Wall-clock cap on that run. |
| `model` | `"claude-sonnet-4-6"` | Most model calls, including the weekly naming call. |
| `model_heavy` | `"claude-opus-4-6"` | The REM phase. |
| `use_claude_code_cli` | `false` | `true` runs the local `claude` CLI, `false` calls the API. |
| `claude_code_cli_path` | `"claude"` | Full path when `claude` is not on the job's `PATH`. |

### `[limits]`

A token gate on the daemon's cycle. It applies only when `~/.claude/scripts/cron/usage-gate.sh` is missing; otherwise that script decides.

| Key | Default | Notes |
|---|---|---|
| `output_tokens_5h` | `0` | Output tokens allowed in 5 hours. `0` is off. |
| `output_tokens_7d` | `0` | Output tokens allowed in 7 days. `0` is off. |
| `warn_pct` | `0.80` | The cycle is skipped at this fraction of either limit. |

### `[ingestion]`

| Key | Default | Notes |
|---|---|---|
| `projects_dir` | `~/.claude/projects` | Where Claude Code stores session transcripts. |
| `max_sessions_per_scan` | `50` | Most sessions one scan reads. |

### `[hooks]`

Which hooks `i-dream hooks install` registers.

| Key | Default | Hook |
|---|---|---|
| `session_start` | `true` | Project brief and active intentions at session start. |
| `post_tool_use` | `true` | Activity signal and metacog sampling. |
| `stop` | `true` | Session end. |
| `user_prompt_submit` | `true` | Records corrections and sentiment per prompt. |
| `user_prompt_hint` | `true` | Delivers rules and hints that match the prompt. |
| `pre_tool_use` | `true` | Delivers nudges before a matching tool call. |

### `[modules.dreaming]`

| Key | Default | Notes |
|---|---|---|
| `enabled` | `true` | Master switch. |
| `sws_enabled` | `true` | Pattern extraction. |
| `rem_enabled` | `true` | Associations between patterns (`model_heavy`). |
| `wake_enabled` | `true` | Promotes associations to insights and intentions. |
| `min_sessions_since_last` | `1` | New sessions needed before dreaming runs. |
| `journal_max_entries` | `500` | Read by nothing. |
| `wake_promotion_threshold` | `0.5` | Lowest confidence that is promoted. |
| `auto_prune_weekly` | `false` | Weekly `prune-patterns` run by the daemon. |
| `auto_intentions_after_cycle` | `false` | Run `auto-intentions` after each daemon cycle. |
| `auto_intention_threshold` | `0.85` | Confidence that run requires. |
| `drift_warnings` | `false` | Log categories whose confidence fell week over week. |
| `auto_snapshot_each_cycle` | `true` | Keep a graph snapshot per cycle for `snapshot-diff`. |

### `[modules.metacog]`

| Key | Default | Notes |
|---|---|---|
| `enabled` | `true` | Master switch. |
| `sample_rate` | `0.25` | Share of ordinary execution units sampled. Corrections and repeated tool failures are always sampled. |
| `max_samples_per_session` | `50` | Cap per session. |

### `[modules.intuition]`

| Key | Default | Notes |
|---|---|---|
| `enabled` | `true` | Master switch. |
| `min_occurrences` | `3` | Occurrences before a feeling can surface. |
| `decay_halflife_days` | `30.0` | Half-life of a feeling. |
| `priming_decay_hours` | `4.0` | Hours before a rule, hint or nudge shown in one session can appear in another. `0` turns this off. Hook scripts carry the value, so run `i-dream hooks install` after changing it. |
| `max_valence_entries` | `1000` | Cap on the valence memory. |

### `[modules.introspection]`

| Key | Default | Notes |
|---|---|---|
| `enabled` | `true` | Master switch. |
| `sample_rate` | `0.25` | Only printed by `i-dream inspect introspection`. |
| `report_interval_days` | `7` | Days between reports. |
| `min_chains_for_report` | `10` | Chains needed before a report. |

### `[modules.prospective]`

Condition-action intentions.

| Key | Default | Notes |
|---|---|---|
| `enabled` | `true` | Master switch. |
| `max_active_intentions` | `50` | Over this, the lowest priority and oldest move to the archive. |
| `default_expiry_days` | `30` | Lifetime of a new intention. |
| `match_threshold` | `0.7` | Score from 0 to 1 a prompt must reach to bring a rule. Rewards shared rare words, discounts long prompts, needs two shared words. Compares word forms, not meaning. |

---

## Source

[`src/config.rs`](../src/config.rs) holds every struct and default.
