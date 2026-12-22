# i-dream Ingestion Contract

> **Audience:** an agent connecting a *local* system to i-dream. You own a
> system that produces signals (events, observations, feedback) and you want
> i-dream to read them.
>
> This document is the whole contract; you do not need i-dream's source. Fill in
> the [Integration Request](#6-the-integration-request) and either register
> yourself or hand the request to the user.
>
> `i-dream contract` prints this document. `i-dream contract --install` writes it
> to `~/.claude/i-dream/CONTRACT.md`.

---

## 0. What i-dream does with your signals

You are a **domain**: an append-only event file plus a TOML manifest.

| Step | When | What happens |
|---|---|---|
| Your extract script (optional) | On your cadence, from the daemon's upkeep cycle | Refreshes your event file |
| Daily recon (`i-dream reader recon`) | Daily | Reads the last 28 days of every stream and joins them without a model |
| Weekly run (`i-dream reader run`) | Weekly | A model names the strongest clusters with evidence in the last 7 days; they land on a decision page |

Nothing comes back to your system: no insights file, no prompt of yours, no adapter. What the owner accepts on the page is filed to the gcc backlog.

---

## 1. Two patterns

| | **Native-emitted** | **Synthesized** |
|---|---|---|
| Your system | already writes discrete events | has artifacts (files, logs) but no event log |
| You provide | an `events.jsonl` you append to | a script that derives events from the artifacts |
| Example | atone (mistakes), claude-audit (hook feedback) | checkpoints, sessions |

---

## 2. The event stream

One JSON object per line.

| Field | Required | Contract |
|---|---|---|
| `id` | yes | String or number, unique in your stream and stable across reads. Name set by `[event_stream].id_field`. |
| `ts` | yes | RFC-3339 string, or epoch seconds or milliseconds. Name set by `ts_field`. |
| `slug` | for clusters | Kebab-case category key. i-dream joins on it. |
| `session_id` | no | The Claude Code session the event came from. |
| `title`, `text` or `note` | one of these, or `slug` | A line a person can read. The first one present is used. |

These are the only fields read from a new domain. A row without `id`, without a readable `ts`, or with none of `slug`, `title`, `text` and `note` is dropped, and so is a line that is not JSON. None of these raise an error, so check the count in section 4.

Keep the file append-only. A correction is a new event.

### How your events cluster

| Cluster | A new domain can |
|---|---|
| Repeat | Make one: 3 events sharing a `slug`, or a `slug` that another domain also reports with a different provenance |
| File hotspot, session, drift | Not take part |

Events from a new domain count as `human` provenance. Do not emit copies of another stream's events: they would read as a second witness.

---

## 3. The manifest

Put one TOML file at `~/.claude/i-dream/domains/<name>.toml`. A `.i-dream-domain.toml` inside your own root is found only for roots built into i-dream.

```toml
[domain]
name        = "your-system"           # [a-z0-9-]+, unique
version     = "1.0"
description = "What this system tracks"
root        = "~/.claude/your-system"

[event_stream]
path     = "{root}/events.jsonl"
format   = "jsonl"
id_field = "id"
ts_field = "ts"

[consolidation]                       # required, even without a script
type    = "external_script"
cadence = "daily"                     # hourly | daily | weekly | every-N-days | every-N-hours
script  = "{root}/extract-events.sh"  # synthesized pattern only
timeout = "60s"
```

`{root}` expands to `[domain].root`, `~/` to `$HOME`. The script runs with no arguments, so it needs a shebang and the executable bit. A non-zero exit or a timeout logs a warning.

`[dream]` and `[hinter]` sections are accepted and not acted on.

`i-dream domain disable <name>` stops your script, hides the domain from `domain list`, and stops the reader reading its stream. `i-dream domain enable <name>` undoes it.

---

## 4. Acceptance check

```bash
i-dream reader recon --dry-run
```

It writes no recon and calls no model. Pass when:

- [ ] your domain is listed with the number of events you expect from the last 28 days
- [ ] no `Skipping malformed manifest` warning names your file
- [ ] event ids are the same on two runs of your extract script

After the next daily recon, `i-dream domain list` shows your domain under `READ 28D` and `LAST READ`.

---

## 5. Self-register or report to the user

| Case | Do |
|---|---|
| First integration of a system | Hand the request to the user, who routes it to i-dream's owner agent |
| A change to a domain that already reads cleanly | Edit your own manifest and events, then run the acceptance check |

---

## 6. The Integration Request

```markdown
## i-dream Integration Request: <your-system>

1. SYSTEM: <one line: what it tracks, why i-dream should read it>
2. PATTERN: native-emitted | synthesized
3. EVENT STREAM:
   - path: <where events.jsonl lives, or where the script writes>
   - id_field / ts_field: <names>
   - sample event (1-2 real lines):
     {"id":"...","ts":"...","slug":"...","title":"..."}
4. SLUGS: <what a slug means for you; examples>
5. SCRIPT AND CADENCE: <script path and how often, or "none">
6. OPEN QUESTIONS: <what the user or i-dream's owner must decide>
```

---

## 7. Examples

| Domain | Read |
|---|---|
| checkpoints (synthesized) | `scripts/domains/checkpoints-domain/` in the i-dream repo |
| claude-audit (native-emitted) | `~/.claude/i-dream/domains/claude-audit.toml` |

---

## 8. Pointers

- Step-by-step: `docs/17-plugin-author-guide.md`
- How the reader joins events: `docs/32-reader-spec.md`
