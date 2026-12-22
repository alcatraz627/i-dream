# Plugin author guide: domain plugins

> **Audience:** anyone adding a new event source to i-dream.
> **Contract:** [`20-ingestion-contract.md`](20-ingestion-contract.md) (or `i-dream contract`) states every field and rule. This page is the walk-through.

A domain plugin is an event file, a TOML manifest and, optionally, a script that writes the events. The reader joins your events with every other stream. Nothing is sent back to the plugin.

---

## 1. Layout

```
~/.claude/mydomain/
├── events.jsonl          append-only event log
└── extract-events.sh     optional: derives events from your artifacts
~/.claude/i-dream/domains/mydomain.toml      the manifest
```

---

## 2. Minimum plugin

### a. Event stream

```bash
mkdir -p ~/.claude/mydomain ~/.claude/i-dream/domains
touch ~/.claude/mydomain/events.jsonl
```

```jsonl
{"id":"e-001","ts":"2026-05-16T10:00:00Z","slug":"slow-build","title":"Build took 9 minutes"}
{"id":"e-002","ts":"2026-05-16T11:00:00Z","slug":"slow-build","title":"Build took 11 minutes"}
```

Three events with one `slug` make a repeat cluster.

### b. Manifest

`~/.claude/i-dream/domains/mydomain.toml`:

```toml
[domain]
name        = "mydomain"
version     = "1.0"
description = "What this domain tracks"
root        = "~/.claude/mydomain"

[event_stream]
path     = "{root}/events.jsonl"
format   = "jsonl"
id_field = "id"
ts_field = "ts"

[consolidation]
type    = "external_script"
cadence = "daily"
# script  = "{root}/extract-events.sh"
# timeout = "60s"
```

### c. Check it

```bash
i-dream reader recon --dry-run
```

Your domain is listed with the number of events in the last 28 days. The command writes no recon and calls no model. A broken manifest prints `Skipping malformed manifest` with the parse error.

After the next daily recon:

```bash
i-dream domain list
```

---

## 3. A script for synthesized events

Uncomment `script`, then:

```bash
chmod +x ~/.claude/mydomain/extract-events.sh
```

| Rule | Detail |
|---|---|
| Invocation | No arguments; needs a shebang |
| When | The daemon's upkeep cycle, once `cadence` has passed |
| Failure | Non-zero exit or timeout logs a warning; the next cycle tries again |
| Idempotence | Same input gives the same ids; never append a duplicate |

The daemon logs to `~/.claude/subconscious/logs/i-dream.log.YYYY-MM-DD`.

---

## 4. Common problems

| Symptom | Cause | Fix |
|---|---|---|
| Domain missing from `recon --dry-run` | Manifest does not parse, or `[consolidation]` is absent | Read the warning under the output |
| Count is 0 | Rows lack `id` or `ts`, are older than 28 days, or carry no `slug`, `title`, `text` or `note` | Fix the rows |
| Count is lower than the file | Lines that are not JSON are skipped without a warning | Validate with `jq -c . events.jsonl` |
| Events read, never on the weekly page | No repeated `slug`, or no evidence in the last 7 days | Give recurrences one `slug` |
| Disabled domain still counted | `domain disable` does not stop the reader | Remove the manifest |
| Script never runs | Not executable, or the daemon is stopped | `chmod +x`, `i-dream status` |

---

## 5. Examples

| Domain | Where |
|---|---|
| checkpoints, skill-usage, sessions, memory | `scripts/domains/` in this repo: manifest and `extract-events.py` |
| claude-audit, codex-sessions, proposals | `~/.claude/i-dream/domains/` |

---

## 6. Pointers

- [`20-ingestion-contract.md`](20-ingestion-contract.md): fields and rules
- [`32-reader-spec.md`](32-reader-spec.md): how events are joined
- `i-dream domain --help`
