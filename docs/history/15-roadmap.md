# i-dream — roadmap & open todos

> **Status 2026-11-02.** The scheduled dream jobs (dream-pass, daily digest, weekly audit, weekly review, smell panel) were retired on 2026-09-18. Dreaming now runs in the reader's daily recon, once a day and behind the usage gate, and that recon also runs the paid extractors (see docs/29 and docs/32). Behavioural rules now reach Claude with the prompt they are about, not at session start. Sections below that describe the retired jobs as live are historical.

> **Updated:** 2026-05-23
> **Status convention:** each item carries an explicit status block.
> `spec-pending` = needs design conversation with the user before any
> implementation. `spec-complete` = design doc exists; implementation can
> start. `in-progress` = implementation underway. `done` = shipped.
>
> Items here are tracked alongside Claude Code's TaskCreate list and an
> entry in `~/.claude/projects/.../memory/i_dream_roadmap.md`. If any of
> the three drift, **this doc is the source of truth**. Re-sync the others
> from here.

---

## Quick-glance table

| # | Item | Status | Owner of next step | Design doc |
|---|------|--------|--------------------|------------|
| 1 | Dreaming-plugin system | ✅ done | — | [`14-dreaming-plugins.md`](../14-dreaming-plugins.md) |
| 2 | Three-layer consolidation cadence | ✅ done | — | [`16-consolidation-build.md`](16-consolidation-build.md) |
| 3 | Consolidated info surfaces | ✅ done (folded into #2) | — | [`16-consolidation-build.md`](16-consolidation-build.md) |
| 4 | Session-pinned insights for next dream cycle | ✅ done | — | [`18-pinned-insights-build.md`](../18-pinned-insights-build.md) |
| 5 | Memory + session-log dream-domains (cross-domain input gap) | ✅ done (2026-05-17) | — | — (adapters live in user repo) |
| 6 | External-system ingestion contract + first cross-system handoff | ✅ done (2026-05-22) | claude-audit (build its system) | [`20-ingestion-contract.md`](../20-ingestion-contract.md) |

**All 6 roadmap items shipped.** Items 1–5 by 2026-05-19; item 6 (the ingestion
contract enabling any local system to self-serve a dream integration) on
2026-05-22. See "Current state" below for what's genuinely left (all V2-optional
or owned by another system).

---

## Current state (2026-05-23)

**Done & shipped:** all 6 roadmap items + the V2 batch. The dreaming layer
ingests atone, affirm, memory, sessions, pinned, **claude-audit** (now 12+
registered domains), runs grounded per-domain + cross-domain dream passes,
surfaces via daily digest / SessionStart / widget / **`i-dream board`**, exposes
a formal **ingestion contract** (`i-dream contract`), and self-sustains via
**scheduled crons** (dream-pass 02:45 → digest 03:00 → weekly audit Sun 02:30).

**V2 shipped 2026-05-23:** scheduled dream-pass cron · weekly-audit cron
(`audit run --non-interactive` stages proposals) · `i-dream thread
{add,list,resolve,reopen}` (B Stage 7) · `i-dream board` static 2×2 dashboard
(B Stage 4 half). **claude-audit went live** — its agent built the hook-feedback
system + activated it; validated: grounded insights + the first live
cross-domain severity-weighted join (hook-friction ↔ atone mistake slugs).

**What's left — all optional, none on the critical path:**

| Item | Owner | Notes |
|------|-------|-------|
| Widget graph-view dedup | i-dream | The one deferred piece of the widget rebuild — collapse PatternGraphView + AssociationGraphView (~1100 lines) into a shared base. Untestable without live dashboard interaction; deferred from the 2026-05-31 rebuild. [`docs/22`](22-widget-audit.md). |
| Literal multi-Agent audit dispatch | i-dream | V2 — audit runs today as one richer prompt structured as 7 voices; literal fan-out is the refinement. |
| Union top-N severity weighting | i-dream | Optional — high-severity TLDR lines can be crowded out of the digest top-5 by equal-weight domains. |
| Fully-interactive `board` TUI | i-dream | Optional — current board is a static snapshot; ratatui scroll/nav is the upgrade (deferred: needs interactive testing). |
| claude-audit `heeded` enrichment | claude-audit | Its extractor isn't populating the telemetry join yet (`heeded: null`), so the fire-but-ignored signal is dormant. |

---

## Capability map — what shipping each stage enables

> Categorical view organized by user-facing outcome. Maintained alongside the
> stage tables in each item's section below. Use this when prioritizing.

### A — Plugin substrate (item #1) · ~4h remaining (just A Stage 5)

| Stage | Effort | Status / User capability |
|-------|--------|------------------------------|
| 1 — trait + registry | ✅ done | (internal plumbing) |
| 2 — external manifest loading | ✅ done (2026-05-16) | Drop `.i-dream-domain.toml` at a known sibling, or `*.toml` under `~/.claude/i-dream/domains/`, i-dream registers it. Shown via `i-dream domain list` (native + external together). |
| 3 — `DreamPass` orchestrator | ✅ done (2026-05-16) | `i-dream dream-pass` runs LLM pass over every domain with delta (zero LLM cost when idle); writes per-domain insights.jsonl + cross-domain associations + union TLDR + union triggers. |
| 4 — atone migration | ✅ done (2026-05-16) | Atone now lists as `external · every-2-days`. Manifest + dream/prompt.md live in atone's own git repo (`~/.claude/atone/`). Running `i-dream dream-pass` would do an LLM pass over your mistakes today. |
| 5 — affirm + cross-domain | ⏳ pending (~4h) | Affirm system shipped + dreamed-over (sibling of atone per atone/BUILD §3.11). Cross-domain pass already wired (A Stage 3), so when 2nd domain ships, associations between mistake-slugs ↔ affirmation-slugs surface automatically. |
| 6 — docs + dogfood | ✅ done (2026-05-16) | `docs/17-plugin-author-guide.md` covers manifest, prompt template, adapter pattern, common gotchas. Atone is the canonical worked example. |

### B — Consolidation pipeline (items #2 + #3) · ~26h remaining

| Stage | Effort | User capability when shipped |
|-------|--------|------------------------------|
| 1 — L1 cadence plumbing | ⏳ partial (2026-05-16) | **Shipped:** `i-dream domain list [--json]` CLI + widget submenu + `i-dream domain enable/disable` + `~/.claude/i-dream/_runtime.json`. **Still deferred:** per-domain cadence override (speculative without scheduler; awaits Stage 7). |
| 2 — L2 daily digest (deterministic) | ✅ done (2026-05-16) | `i-dream digest [--day YYYY-MM-DD]` renders `~/.claude/i-dream/daily/<day>.md` with all 7 sections + symlinks `latest.md`. Sources indexes today's files under `~/.claude/{topics,assets/reports,subconscious/dreams}/`. Idempotent. |
| 3 — L2 cross-domain dream pass | ✅ done (2026-05-16) | Digest's "Top signals" + "Cross-domain associations" sections read `tldr.union.txt` + `associations.cross.jsonl` written by `i-dream dream-pass`. Placeholders are actionable ("run `i-dream dream-pass`"). |
| 4 — readers (widget Today + `i-dream board` TUI) | ~4h | Glance at today's digest in menu bar; deep-dive in 4-pane terminal dashboard (Today / Week / Sources / GCC fitness). |
| 5 — L3 weekly audit | ✅ done (2026-05-19) | `i-dream audit run [--dry-run] [--week-days N]` reads last 7 daily digests + per-domain TLDRs + 28-day rejection memory. Single LLM call structured as 7 sub-agent voices (atone-analyst / affirm-analyst / dreams-analyst / gcc-fitness-scorer / graduation-curator / abandoned-threads / challenger). Aggressive dials: confidence floor 0.5, max 6/lens, max 30 total. (Literal multi-Agent dispatch is V2.) |
| 6 — approval flow + apply | ✅ done (2026-05-19) | Interactive `[a]pprove / [r]eject / [s]kip` per proposal. Reject prompts for reason → fingerprint persisted in `_rejections.jsonl` (4-week TTL). Approve → second LLM call renders concrete `{old_text, new_text}` edit → preview → `[y]es / [c]ancel` → atomic write. Per-audit log lands at `~/.claude/i-dream/audits/YYYY-MM-DD.md`. |
| 7 — operational glue | ~3h | Catch-up after laptop closed 3+ days. Threads auto-close on target-file edit or 14d decay. `i-dream thread {list,resolve,reopen}`. |

### C — Session integration (item #4) · ~7h remaining

| Stage | Effort | User capability when shipped |
|-------|--------|------------------------------|
| spec | ✅ done (2026-05-17) | BUILD doc at [`18-pinned-insights-build.md`](../18-pinned-insights-build.md). Locked: skill + CLI invocation (both write through CLI), new `pinned` domain plugin at `~/.claude/pinned/`, auto-decay after 2 dream cycles. |
| 1 — plugin scaffold | ~2h | `pinned` registers as 10th domain. consolidate.sh runs decay daily. |
| 2 — CLI surface | ~3h | `i-dream pin {add,list,show,resolve,archived}` works end-to-end. |
| 3 — skill | ~1h | `/pin-for-dream <text>` auto-captures session context + invokes the CLI. |
| 4 — digest + dream integration | ~1h | Daily digest section 3 populates from active.md. DreamPass over pinned emits insights with confidence floor 0.4. |

### D — Cross-domain input gap · ✅ done 2026-05-17

| Stage | Effort | What shipped |
|-------|--------|------------------------------|
| memory domain | ✅ done | `~/.claude/memory-domain/` plugin with extract-events.sh + manifest + dream prompt. Synthesizes 1 event per memory .md file across all projects. First-run capped at 30 events; only emits when source mtime advances. |
| sessions domain | ✅ done | `~/.claude/sessions-domain/` plugin with extract-events.sh + manifest + dream prompt. Synthesizes 1 event per session jsonl with summary metadata (message counts, first user msg preview, time span). Same 30-event first-run cap. |

Registry now boots **11 domains** (7 native + 4 external: atone, affirm,
memory, sessions). When pinned plugin ships (C build) = 12.

### Implementation order recommendation

1. **B Stage 1** — load all the domains in the widget menu (user's current ask).
2. **A Stage 2** — external manifest loading. Unblocks A Stages 3+.
3. **B Stages 2 + 3** — daily file existing every day, then with LLM enrichment.
4. **A Stages 3 + 4** — DreamPass + atone migration.
5. **B Stage 4** — readers (depends on B Stages 2 + 3 having content).
6. **C spec conversation** — once daily-digest section 3 has a real consumer to drive pin shape.
7. **C build → B Stages 5 + 6 → A Stages 5 + 6 → B Stage 7**.

Total remaining: ~50h across all 4 roadmap items.

---

## 1. Dreaming-plugin system

**Status:** `spec-complete` — design landed `2026-05-15` at
[`docs/14-dreaming-plugins.md`](../14-dreaming-plugins.md). Six-stage
build plan inside. Stage 1 (trait extraction, ~3h) is the natural first
move.

**Why it matters:** today i-dream's subconscious modules are compiled
in. External domain systems (atone, soon affirm, future PR-review /
research-note / API-spend domains) accrete in parallel and re-build
the same scaffolding each time. The plugin contract lets a domain
register against i-dream as a filesystem-described module — its event
stream becomes input to i-dream's dream pass; its consolidation runs
on i-dream's scheduler; its triggers and TLDR contribute to the shared
hinter fan-out. Atone is the canonical first plugin (Stage 4).

**Next step:** confirm scope, then start at Stage 1 task 1.1
(`DreamDomain` trait definition in `src/modules/mod.rs`).

**Dependencies:** none. The trait extraction is non-breaking for
native modules.

**Open seams to revisit during Stage 3:**
- `DreamOutput` schema (§3.6 of design doc) — load-bearing decision,
  hard to migrate once adapters consume v1.
- Whether the cross-domain pass runs as a separate LLM call or is
  folded into per-domain prompts.

---

## 2. Three-layer consolidation cadence

**Status:** `spec-pending` — user-level intent captured `2026-05-15`,
needs design conversation before any implementation.

**User's words (captured):**
> "I want three layers of consolidation runs. One that runs as per the
> cadence set in the widget bar, one that runs every day that
> encompasses them all, one that is for doing a weekly thorough audit
> (with steps and sub-agents) and with my involvement, helps me update
> gcc based on recommendations."

**The three layers, as understood today:**

| Layer | Cadence | Mode | Output | Human in loop? |
|-------|---------|------|--------|----------------|
| L1 — fast | configurable per-domain via widget-bar control | unattended, deterministic + cheap LLM | per-domain `derived/` | no |
| L2 — daily roll-up | once a day | unattended, LLM pass that *re-reads* L1 outputs and synthesizes across them | a single daily digest spanning all domains | no |
| L3 — weekly audit | weekly | **interactive multi-agent session** with the user, sub-agents handle scoped analyses, recommendations are surfaced for explicit user approval | proposed edits to `~/.claude/CLAUDE.md` ("GCC" — global Claude config) and related rules/features files | **yes** |

**What needs spec discussion:**

1. **L1 cadence wiring** — today the widget-bar exposes a "Change
   Frequency" submenu (see `i-dream-bar.swift` line ~6139). Is this
   per-domain or one global knob? If per-domain, the dreaming-plugin
   manifest already declares `[dream].cadence`; this widget control
   would be a per-domain override.
2. **L2 "encompasses them all"** — does this mean:
   - (a) Run each domain's L1 pass over today's accumulated delta and
     produce a per-domain digest, OR
   - (b) A meta-pass: re-read all L1 outputs from the day, find
     cross-cutting themes, produce ONE consolidated daily digest, OR
   - (c) Both — (a) feeds (b)?
3. **L3 weekly audit structure**:
   - What sub-agents? (One per domain? One per `GCC` section? One
     "challenger" that finds counter-evidence?)
   - What's the interaction shape — chat, structured form, slide-by-
     slide approve/reject?
   - What's the input — the week's L1 + L2 outputs, or something
     richer?
   - What's the output — diff-style proposed edits to specific
     `~/.claude/*.md` files? Linear/inline edits? Markdown-formatted
     summary the user reviews?
4. **Failure / skip semantics** — laptop closed for 3 days, L1 catches
   up; L2 runs N times or once-with-bigger-input? L3 skipped or
   queued?
5. **Where the schedulers live** — i-dream daemon? launchd plists?
   Per-layer or unified?

**Connection to other items:**
- Strongly couples with item #3 (consolidated info — L2 daily digest
  IS the consolidated info, partly). Spec these together.
- Builds on the dreaming-plugin contract (item #1) — L1 = per-plugin,
  L2 = cross-plugin, L3 = cross-plugin + meta + user.

**Architecture decisions locked (2026-05-15 spec conversation):**

| Layer | Cadence | Mode | Output |
|-------|---------|------|--------|
| L1 | per-domain via widget submenu (`Widget → Change Frequency → <domain>`); override in `~/.claude/i-dream/_runtime.json`; default from manifest `[dream].cadence`; `_all_` resets | unattended, per-plugin | each domain's `<root>/derived/` (triggers.json, _tldr.txt, insights.jsonl) |
| L2 | daily (single run) | unattended cross-domain dream pass | `~/.claude/i-dream/daily/YYYY-MM-DD.md` — **the** canonical consolidated artifact. Symlinked `latest.md`. 7 fixed sections (see below). Widget Today panel + `i-dream board` TUI read this file. |
| L3 | weekly (single run, interactive) | **coordinator-dispatched** sub-agents; tailored per week (skip silent domains; always run challenger when proposals exist); two-stage hybrid approval | bundled GCC-edit proposals → user approves intent → claude renders final wording at apply-time |

**Daily digest schema (L2 output, fixed 7 sections):**
1. Top signals (cross-cutting)
2. Per-domain summary (subsections per active plugin)
3. Pinned from sessions (feeds from item #4 once built)
4. Cross-domain associations (from L2's dream pass)
5. Open threads (carried over from prior daily files)
6. Sources (links to today's one-off reports)
7. Queued for Sunday audit (counters toward L3)

**L3 sub-agent roster (initial; plugins contribute their own as they ship):**
- `atone-analyst` — fires when atone had week-activity
- `affirm-analyst` — fires when affirm had week-activity
- `dreams-analyst` — fires when cross-domain insights surfaced
- `gcc-fitness-scorer` — always runs
- `graduation-curator` — fires when ≥1 graduation candidate exists
- `abandoned-threads` — fires when ≥1 stale open thread exists
- `challenger` — fires when any sub-agent produced ≥1 proposal

**L3 proposal format (per proposal):**
```
## Proposal N/M  —  <originating sub-agent>
Target: <file>  (between L<x> and L<y> | new section | append)
Intent: <one-line statement of what to add/change/remove>
Rationale: <2-3 sentences>
Draft (for challenger): <unified diff or text snippet>
Challenger note: <counter-argument from challenger sub-agent>

[a]pprove intent  [r]eject  [s]kip  [d]eep-dive
```

**Rejection memory:** rejected proposals are tagged with
`(originating-sub-agent, target-file, intent-fingerprint, reason,
ts)` and stored in `~/.claude/i-dream/audits/_rejections.jsonl`.
Next audit checks new proposals against this log; matching
fingerprints within 4 weeks are skipped silently. After 4 weeks the
fingerprint expires and may re-surface.

**Open operational decisions** (deferred to a follow-up spec session
OR resolved during BUILD-doc drafting):
- **Catch-up semantics**: laptop closed for 3 days — does L1 catch
  up per-domain? Does L2 run 3 times or once-with-bigger-input?
  Does L3 skip a week or queue?
- **Open-threads carry-over**: when does a thread close? Auto-close
  after 14 days? Explicit user mark? When its target file is
  edited?
- **Rejection fingerprint format**: exact hash of (target, intent)?
  Looser semantic match? What constitutes "same proposal"?
- **Apply-time wording**: when claude renders the final diff after
  approval, does it require a second pass to confirm wording? Or
  apply-and-show?

**Next step:** claude drafts `docs/history/16-consolidation-build.md` in the
shape of `~/.claude/assets/reports/.../atone-system-design/BUILD.md`
(structured stages + acceptance criteria). The four operational
decisions above either land as design choices in the build doc or
get pulled out as a second spec session.

---

## 3. Consolidated info surfaces (replace one-off reports)

**Status:** `spec-pending`.

**User's words:**
> "I want to start seeing more useful consolidated info, right now all
> I have is so many one-off reports."

**What's accumulating today (audit needed):**

| Surface | Approx volume | Where |
|---------|---------------|-------|
| `~/.claude/topics/` reports | many | dated per-topic / per-cogitate-session writeups |
| `~/.claude/assets/reports/` | many | dated HTML/markdown reports from various skills |
| `~/.claude/atone/derived/` | a few | atone's own consolidated views |
| i-dream daemon dreams (per-cycle) | many | `~/.claude/subconscious/dreams/...` |
| `_*.claude.md` checkpoint scratch | rotating | per-project, ephemeral by design |
| `docs/rcas/` (this project) | a few | dated RCAs |
| Memory files (`~/.claude/projects/.../memory/`) | many | per-project auto-memory entries |

The user's frustration: each surface is a leaf. Nothing reads across
them. There's no front-page "what should I look at this week."

**What needs spec discussion:**

1. **Scope of "consolidated"** — across-domains (mistake patterns,
   affirmations, dreams), across-time (last 7 days vs all-time), or
   across-sources (cogitate topics + reports + memory)?
2. **Output shape** — a static index page? A daily digest delivered
   how (terminal, html, email-to-self, widget panel)? A queryable
   surface (the user asks "what was important this week" and gets a
   live render)?
3. **What "useful" means** — non-obvious findings (LLM-curated),
   high-frequency repeaters (deterministic), things the user marked
   important (manual flags), or a weighted mix?
4. **Surfacing cadence** — push (delivered every Sunday morning),
   pull (the user opens a TUI), or both?
5. **Decay & graveyard** — when a one-off report has been folded into
   a consolidated view, does the one-off disappear from the index?
   Get archived? Stay as backup-only?

**Connection to other items:**
- This is partially the *output* of item #2's L2 and L3 layers.
- Spec discussion should reference item #2 to avoid solving the same
  problem twice.

**Next step:** spec conversation paired with item #2. First half:
inventory what one-off reports are accumulating today (read the
filesystem audit above). Second half: pick the 1–2 highest-signal
consolidated views to ship first.

**Architecture decisions locked (2026-05-15 spec conversation, joint
with #2):** This item is now subsumed by #2. The L2 daily digest IS
the canonical consolidated surface; widget Today panel and
`i-dream board` TUI are derived views. See item #2 above for the full
architectural decisions. The "too many one-off reports" frustration
is addressed by:

- **Sources section** of the daily digest links to today's one-offs.
  Old reports stay where they are; the digest is the index.
- **Top signals** + **Cross-domain associations** sections elevate
  non-obvious findings from across the one-offs without duplicating
  their content.
- **Weekly audit** (L3) folds 7 days of dailies into proposals — the
  intermediate one-offs decay into "sources for week 22's audit"
  rather than haunting forever.

This item's remaining work overlaps entirely with #2's BUILD doc.
Status will move to `done` when item #2 is done.

---

## 4. Session-pinned insights for next dream cycle

**Status:** `spec-pending`.

**User's words:**
> "From individual claude sessions I want to be able to push specific
> insights for consideration and examination in the next dreaming
> cycle including context and links for where to look (even the raw
> transcript)."

**The shape (as understood today):**

During a Claude Code session, the user (or claude on user's behalf)
encounters something worth dreaming about — a non-obvious bug, a
pattern emerging across files, a tradeoff that should propagate to
future decisions. Today that lives only in the session transcript;
the next dream cycle never sees it.

What's wanted: a way to **pin** a structured insight from a live
session into i-dream's dream queue, with:

- The insight itself (one-liner + context paragraph).
- Pointers to **where to look**: file paths + line ranges, related
  PRs/issues, related memory entries.
- A **transcript reference** — link to the raw session log so the
  next dream pass has full context if it needs it.
- (Optionally) the user's framing: "investigate this further" /
  "monitor for repeats" / "decide whether to graduate to a rule."

**What needs spec discussion:**

1. **Invocation surface** — `/pin-for-dream` skill? A `claude pin`
   CLI? A widget action? All three?
2. **Storage location** — `~/.claude/i-dream/pinned/` as a fourth
   "domain"? Or a sub-stream attached to whichever domain feels most
   relevant (atone for mistakes, affirm for affirmations, a new
   `seeds` domain for ungated thoughts)?
3. **Schema** — what fields are required vs optional? How rich is
   the context block — paths only, paths + snippets, full files?
4. **Transcript linkage** — where do session transcripts live (the
   user has `past-sessions` skill at `~/.claude/skills/past-sessions/`
   — that path may already be canonical)? How do we make the link
   stable across sessions getting compacted / archived?
5. **Consumption** — does the next dream cycle treat a pinned
   insight as a high-priority event (jumps to top of L2 queue), or
   as one input among many? Is there a "user-flagged" weight bump?
6. **Lifecycle** — when has a pinned insight "been dreamed about"?
   Once? Until the user marks it resolved? Decays over time?

**Connection to other items:**
- Maps naturally onto the dreaming-plugin system (item #1) — a
  "pinned-insights" domain plugin with its own event stream,
  cursor, and dream prompt.
- Provides a high-signal input to items #2 and #3's consolidated
  views.

**Next step:** spec conversation. Bring an example: walk through
exactly what command/skill the user invokes mid-session, what JSON it
writes, and what the dream pass sees three days later.

---

## How to update this doc

- **Adding an item:** append a new section, give it a number, update
  the quick-glance table.
- **Status transition:** edit the item's `Status:` line and the
  table. Add a one-line entry under "Recent transitions" below.
- **Spec-complete:** link the design doc, change owner-of-next-step
  to claude.
- **Done:** strike through (`~~`) the row in the quick-glance table,
  leave the section in place for archaeology.

After every status transition, also update:
1. The Claude Code TaskCreate list (`/tasks` or via TaskUpdate).
2. The memory entry at `~/.claude/projects/.../memory/i_dream_roadmap.md`.

---

## Recent transitions

| Date | Change |
|------|--------|
| 2026-05-15 | Created. 4 items captured (1 spec-complete, 3 spec-pending). |
| 2026-05-15 | Items #2 + #3 joint spec conversation, 4 architecture decisions landed: markdown-canonical daily digest + 7-section schema + coordinator-dispatched audit + per-domain widget cadence. Status both → `spec-architecture-locked`. Next: claude drafts BUILD doc at `docs/history/16-consolidation-build.md`. |
| 2026-05-15 | BUILD doc drafted at `docs/history/16-consolidation-build.md`. 4 operational decisions (catch-up / open-threads / rejection fingerprint / apply-time confirm) resolved as design choices in §3.7–3.10. Status #2 + #3 → `spec-complete`. ~26h estimated total across 7 stages. Stage 1 (L1 cadence plumbing, ~3h) ready to start. |
| 2026-05-15 | Item #1 Stage 1 COMPLETE. Subtasks 1.1 (trait+9 types in `src/modules/mod.rs`), 1.2 (NativeAdapter, 2 tests), 1.3 (`src/modules/registry.rs` w/ 5 tests), 1.4 (daemon enumerates registry per cycle, observation-only). 296 tests pass, 0 regressions. Architectural seam noted in docs/14 §3.3: only 5 of 8 native modules implement `Module` trait — decision needed before Stage 2. |
| 2026-05-15 | Architectural-seam audit → resolution: **A-with-carve-out**. `insight_digest` converted to `impl Module` (signatures already matched). `weekly_briefing` got `impl Module` adapter (delegates to `should_run_now`, flattens Option-tuple return). `project_briefs` stays out as per-project-regeneration shape needing a future companion trait. Registry now covers 7 of 8 native modules. 296 tests still pass. |
| 2026-05-16 | B Stage 1 partial shipped: `i-dream domain list [--json]` CLI subcommand + widget bar "Dream Domains (N) →" submenu (`src/cli.rs`, `src/domain.rs` new, `src/main.rs`, `tools/menubar/i-dream-bar.swift`). Widget enumerates registered domains by shelling out to the CLI on menu open — stateless about the domain set; Stage 2 of A picks up automatically. Deferred from B Stage 1: cadence override write-back, FSEvents reload, `_all_` reset. |
| 2026-05-16 | Deferred B Stage 1 parts SKIPPED per atone-refresh `speculative-abstractions-without-a-load-bearing-caller` flag — no `DomainScheduler` exists yet to consume the cadence overrides. Will revisit after A Stage 2 lands. |
| 2026-05-16 | B Stage 2 DONE: deterministic L2 daily digest. New `src/consolidation/{mod,l2_digest}.rs` + `Command::Digest { day }` CLI. Writes `~/.claude/i-dream/daily/YYYY-MM-DD.md` with all 7 fixed sections + `latest.md` symlink. Source scanner walks `~/.claude/{topics,assets/reports,subconscious/dreams}/`. Idempotent (bit-identical re-runs). 8 new tests; 304 total passing. Sections 1+4 carry `awaiting Stage 3` placeholder until the LLM dream pass lands. |
| 2026-05-16 | **Five-stage burst** ([f7bb391 → 45e7564](https://github.com/alcatraz627/i-dream/compare/1f1b9ff...45e7564)): A Stage 2 (external manifest loading + ExternalDomain), A Stage 3 (DreamPass orchestrator with cross-domain join), A Stage 4 (atone migration files in atone's own repo), B Stage 1 deferred enable/disable + `_runtime.json` (idream_runtime.rs new), B Stage 3 (digest reads dream-pass artifacts), A Stage 6 (`docs/17-plugin-author-guide.md`). 314 tests passing (was 296), 0 regressions. 8 domains in registry (7 native + atone external). Remaining: A Stage 5 (affirm system), B Stages 4-7 (readers + audit + apply + cron), C (spec-pending). |
| 2026-05-16 | **Continuation burst**: A Stage 5 (affirm scaffolded: manifest + dream prompt → 9 domains), B Stage 4 widget Today panel (skipped TUI half), B Stage 7 light (daily-digest launchd plist via `i-dream cron`). Clippy/fmt sweep on session's code. 314 tests stable. |
| 2026-05-17 | C spec-complete → BUILD doc at `docs/18-pinned-insights-build.md` (10th domain `pinned`, skill + CLI, auto-decay 2 cycles, weight 1.5). Roadmap item D added: memory + session-log dream-domains (~4h, fixes cross-domain input gap). CHANGELOG entry for v0.4.2. Cargo bumped 0.4.1 → 0.4.2. Confirmed dials for unbuilt B Stage 5: aggressive (confidence floor 0.5, max 6 proposals per sub-agent). Confirmed B Stage 6 UI: terminal prompt loop. |
| ~2026-05-19/21 | v0.4.1 line: D8/D11 widget polish (auto-promoted intentions in HUD), M17 daemon-side auto-snapshot, clippy/fmt sweep, daemon test coverage. See CHANGELOG. |
| 2026-05-21 | **Grounded external dream prompts.** Found the external-domain dream prompt only sent event id+ts — the LLM was asked to find patterns in content it never received (insights plausible but ungrounded). Added manifest `prompt_fields` (atone exposes slug/severity/issue/cause/fix) + per-field truncation. Verified live: a 4-event atone delta produced insights citing real event ids, replacing synthetic-evidence output. Also: severity→confidence calibration (prompt-side weighting + cross-domain severity threading); dropped a deterministic per-domain confidence floor as inert (no consumer reads it). TLDR de-dup investigated → already single-sourced, no change. Pushed. |
| 2026-05-31 | **Widget rebuild SHIPPED** (Tier 0+1+2, merged `fdc527d`). The owner's biggest pain, on a new Mac. Non-blocking `DataStore` (menu-open does zero sync disk reads), menu re-topped with reflect/review **outcome** (not vanity activity), ~560 lines dead code removed + 6 menu items cut + frequency 12→4 presets + insight rows wrapped + fonts unified + plan-ref comments stripped. Added `i-dream reflect --json`. Skeptical-review caught 5 missed sync reads + a trend-drift risk + a pipe-deadlock — all fixed. Graph-view dedup deferred (untestable refactor). Process note: a parallel session sharing the git checkout commingled branches; resolved by merging the combined line (incl. 2 audit/dream-pass fixes) to master. |
| 2026-05-25 | **Widget audit** — 3 parallel grounded passes (UX, fault-tolerance, architecture+perf) on the 9,554-line `i-dream-bar.swift`. Convergent: it shows *activity* not *outcome* (reflect/review unwired, 0 calls); clunk + freeze share one root cause (a blocking subprocess on the main thread, `:5800`); accretion is structural (450-line hard-coded menu + duplicated load); blast radius is contained (safe). Full plan + pickup context in [`docs/22`](22-widget-audit.md): tiered, felt-value-first, **rewire+subtract not rewrite**. Recommended: Tier 0+1+2 (wire reflect/review + non-blocking DataStore + cut ~1500 lines), defer decomposition. **Not started.** Also wrote `~/.claude/i-dream/MIGRATION.md` (bring the dreaming data to a new Mac). |
| 2026-05-24/25 | **Felt-value pivot** (user: "claude keeps adding features without a felt improvement; I have no idea how the dreamt stuff helps"). Reframed around closing the dream→behavior loop, value-first not feature-first. Shipped: (1) sharpened the SessionStart injection — actionable prechecks instead of bare slugs, filtered out i-dream's self-referential rules, 🔴 blind-spot escalation for patterns recurring despite warnings (in `~/.claude/scripts/dream/dream-insights.sh`); (2) `i-dream reflect` — audits whether guidance lands (recurrence trend per pattern); (3) `i-dream review` + Monday-09:00 cron + Calendar event — the weekly review comes TO the user (push, since they never log out). `#1`+`#2` of the felt-value goals now whole. Hook-graduation ("better option") explored + designed in [`docs/21`](21-hook-graduation.md) but **gated, not built** — awaits real-data validation that the soft escalation isn't enough. |
| 2026-05-23 | **V2 batch** (4 features, all reviewed + fixed): scheduled dream-pass cron + weekly-audit cron (cron.rs generalized to a JOBS registry; `audit run --non-interactive` stages proposals); `i-dream thread {add,list,resolve,reopen}` (B Stage 7, digest "Open threads" now live); `i-dream board` static 2×2 dashboard (B Stage 4 half). **claude-audit went live** — its agent built + activated the hook-feedback system since the 05-22 staging; the board surfaced it, validation passed (grounded insights + first live cross-domain severity-weighted join: hook slugs ↔ atone mistake slugs). 350 tests. |
| 2026-05-22 | **Item #6: ingestion contract.** `docs/20-ingestion-contract.md` + `i-dream contract [--install]` (embedded via include_str!, single source → `~/.claude/i-dream/CONTRACT.md`). Generalized severity ranking via manifest `severity_order` so domains own their scale (atone S1/S2/S3 default unchanged) — surfaced by dogfooding the contract. **First cross-system handoff:** claude-audit (hook-usage feedback) filled the integration request; key finding = its data isn't built yet, so staged-not-live per contract §8. Manifest+prompt+ACTIVATION staged. Two focused skeptical-reviews, all findings fixed (incl. a cross-domain prompt legend that stayed atone-specific after the rank generalization). 340 tests. Pushed. |
