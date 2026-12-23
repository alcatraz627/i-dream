---
reader: the owner, and any agent judging whether i-dream works
---

# 35 — What "i-dream is working" means

<!-- sessions: audit-idrem-3c@2026-10-19 -->

i-dream can report green on every part while producing nothing. This doc defines its health by outcomes instead, one row per stage, each read from data i-dream already writes.

## Why outcomes, not parts

From 2026-10-06 to at least 2026-10-17, the dream cycle found 0 associations and promoted 0 insights on every run. `status` still showed it as productive, because "produced" counted patterns OR associations OR insights.

The cause was a cost change. Commit d8c9b80 switched cost accounting to the real CLI usage, about 63k tokens per call against a 25k phase budget, so the later phases were skipped as "budget exhausted". Every commit that day passed its own acceptance run.

So the rule here is:

- `i-dream verify` evaluates the rows below and exits non-zero when any fails.
- A row is fixed when a real scheduled run turns it green, not when the commit that touched it passes its own test.

## The rows

| Row | Passes when | Read from | Replayable |
|---|---|---|---|
| `cycle-ran` | the newest dream cycle is under 36h old | journal timestamps | yes |
| `extractors-ok` | the newest daily run finished and no module failed in it | extractor spend log, daily run record | no |
| `idle-cycle` | the daemon's own no-model cycle ran in the last 48h | daemon state | no |
| `sws-patterns` | the last 3 cycles that read sessions found a pattern | journal | yes |
| `rem-associations` | the last 3 cycles stored an association | journal | yes |
| `wake-insights` | the last 3 cycles promoted an insight, and one became a rule | journal, dream rules | the insight half |
| `rules-ready` | at least one dream rule is live and one project brief exists | dream rules, project briefs | no |
| `cycle-budget` | the newest cycle spent at most its budget | journal | yes |
| `ingest-queue` | the oldest queued item is under 48h old | journal | yes |
| `nudge-delivery` | a live nudge reached a session in the last 7 days | transcripts | no |
| `hint-delivery` | a live hint reached a session in the last 7 days | transcripts | no |
| `reader-answered` | no reader page has waited over 7 days | reader state | no |
| `weekly-ran` | the weekly review last ran under 8 days ago and did not fail since | reader state, daily run record | no |
| `effect` | fixed mistakes dropped clearly more often than unfixed ones, and stayed down | weekly runs, mistakes and proposals | no |
| `fixes-built` | no accepted fix has waited over 30 days to be built | weekly runs and proposals | no |
| `gate-replay` | each gate still blocks the corrected replies it is known to stop, in a replay newer than the gate | the gate replay summary, hook files | no |
| `class-count` | corrections were counted by kind in the last 35 days | the monthly count | no |
| `note-test` | a note test is still running; once over it fails until `scripts/note-test.py judge` has read it. No row when there is no test | the test's settings and log | no |

### What a failing row means

Each row in `verify --json` carries a `meaning`, set in one list in `src/verify.rs`. Only the first may turn the menu red.

| Meaning | A failing row says | Rows |
|---|---|---|
| `stopped` | a part of i-dream no longer does its job | the cycle, delivery and weekly rows, `rules-ready`, `ingest-queue`, `metacog-calls` |
| `chore` | an agent owes some upkeep | `gate-replay`, `class-count`, `note-test`, `fixes-built`, `cycle-budget`, `delivery-agrees`, `firing-scan` |
| `result` | everything ran and the outcome is weak | `effect`, and `gate-replay` when a gate missed a case |
| `owner` | it waits on you, and the menu already counts it | `reader-answered` |

After 14 days without a measurement, a `stopped` row fails as a `chore`: unknown is not stopped. A new row without a meaning fails its test.

`verify` also reports three supporting rows. `delivery-agrees` checks that the firing ledger and the transcripts agree on what was delivered. `firing-scan` checks that the firing ledger judged at least three quarters of what was shown more than two days ago. `metacog-calls` checks that metacog still runs and never sent an empty call: it fails after three daily reads with no call, not counting reads that found no new session, and is left out when metacog is switched off.

While i-dream is [paused](05-how-to.md#pause) no row fails, and for 36 hours after, a row that only waits on a run reads UNKNOWN.

### Where each row reads from

| Source | Path and field | Rows |
|---|---|---|
| Journal | `subconscious/dreams/journal.jsonl`: timestamps, `patterns_extracted`, `associations_found`, `insights_promoted`, `assay.budget_ratio`, `assay.queue_oldest_hours` | the cycle rows |
| Extractor spend log | `subconscious/logs/extractor-spend.jsonl`, field `failed` | `extractors-ok`, `metacog-calls` |
| Daily run record | `state/daily-run/record.json`, the newest try of `idream-daily` and `idream-weekly` | `extractors-ok`, `weekly-ran` |
| Dream rules | `subconscious/intentions/registry.jsonl` and `expired.jsonl` | `wake-insights`, `rules-ready` |
| Project briefs | `subconscious/dreams/project-briefs/*.md` | `rules-ready` |
| Daemon state | `subconscious/state.json`, field `last_consolidation` | `idle-cycle` |
| Transcripts | `[i-dream:<id>]` tags inside hook attachment records of every `.jsonl` under `~/.claude/projects`, sub-agent transcripts included | the delivery rows |
| Reader state | `i-dream/reader/state.json`, fields `pending_pages`, `last_weekly`, `weekly_failure` | `reader-answered`, `weekly-ran` |
| Weekly runs and mistakes | `i-dream/reader/runs/<week>/run.json` and `~/.claude/atone/events.jsonl` | `effect` |

A reader page is aged from the Monday of the week its slug names. `hint-delivery` only applies when live hints exist.

### How `effect` judges a fix

Mistakes fall back without help, so a fix has to beat the mistakes nobody fixed.

1. Each accepted item on a weekly page is one fix. Declined and noted items are not fixes.
2. A fix counts from the day it was built: the day its proposal was marked done, or the acceptance itself for a hook armed on the spot. A fix whose proposal is still open is listed as not built and is never judged.
3. Its mistake is recorded some number of times in the 14 days before the build, and again in the 14 days after.
4. A fix is judged only once it has been built for 14 days, and only if its mistake was recorded at least twice before. One recording is usually the one that put it on the page.
5. The same before-and-after test is run on every mistake in the fortnights no built fix touched, over the last sixteen weeks. That gives the share that drops with no fix at all.
6. A judged fix did not last when its mistake never dropped, or when the newest 14 days hold as many recordings as the 14 before the build.

| Verdict | When |
|---|---|
| PASS | fixed mistakes dropped more often than unfixed ones, by 15 points or more |
| FAIL | over half the judged fixes did not last, or fixed mistakes dropped less often by 15 points or more |
| UNKNOWN | the two shares are closer than that, or there is nothing to compare |

The menu draws its line at the same 15 points, so its word and this row agree. When over 85% of unfixed mistakes drop anyway, no fix can beat them by 15 points and the row cannot pass. The `class-count` row exists because a count by kind, taken monthly, is the measure that can show a real change.

The count of fixes accepted and not built is the one `fixes-built` judges. Rejected proposals are in neither.

### The three rows about getting a gate in the way

- **`fixes-built`** fails when an accepted fix has sat unbuilt for over 30 days. A rejected or replaced proposal is not owed. One that was put off, or that has gone from the backlog file, still is. An accepted gate change counts the same way until it is built.
- **`gate-replay`** reads `i-dream/gate-replay/summary.json`, written by `scripts/gate-replay/replay_cases.py`. That script runs each real Stop gate over the replies that drew a correction. The set grows only with replies a gate stops, so a pass means nothing was lost, not that every such mistake is caught: in December 2026 the row said 3 of 3 while the halting gate missed 18 of 19 new cases. How much is missed comes from the monthly count, by replaying its cases. The row fails when a gate blocked fewer of its kind than there were, when the replay is over 35 days old, and when one of its gates changed after it ran. A gate's change is the time on its script file, so a change in a file the script loads is not seen. To refresh it after a gate changes, run `scripts/gate-replay/rerun.sh`; it replays the same cases and clean sessions as the first run.
- **`class-count`** reads `i-dream/class-count/latest.json`, written by `scripts/gate-replay/class_count.py` from cases two readers both judged real. A count that found no cases reads as missing. Compare months by `per_100_read`; November 2026 has none, because how many messages were read was not kept.

Nothing runs the replay or the count on a schedule. Both are run by hand, about monthly, so either row failing after 35 days, or `gate-replay` after a gate changes, means that run is due. The menu shows it as a note.

### The brake judges a review on what was built

The nightly run stands down from promoting new candidates when two weekly reviews in a row lead to almost nothing: under 15% of what the review showed. It used to score a review the moment you answered it, and a filed proposal counted as action, so every review read 100% and the brake could never trip.

A review is now judged 14 days after you answer it, on what was built by then or since:

- a proposal marked done
- a hook armed on the spot
- a gate change that was applied

A review younger than 14 days is not judged at all. The score is worked out again on every nightly run from the review's record and the backlog, so building an old accepted fix raises that review's score and can release the brake.

Recounted on 2026-11-23, the five reviews old enough to judge score 57%, 29%, 57%, 100% and 100%, where each read 100% before. None is under the floor, so the brake stays off today.

### How a gate change gets built

A gate is a hook in `~/.claude/scripts/hooks`, and it is yours. i-dream never changes one by itself. The path has four steps, and only the last edits a hook.

| Step | Who | What happens |
|---|---|---|
| 1. Propose | An agent session, or you | The change is written as a patch and stored with its replay numbers |
| 2. Show | The weekly page | A card after the week's findings |
| 3. Rule | You, then the daily job | Your answer marks it accepted or declined. No hook is edited |
| 4. Build | An agent session | The patch is applied, tested and committed |

**Propose** is `i-dream reader gate propose`. It takes the patch, the gate's test script and what a replay showed. It refuses a patch when:

- it touches a file outside the hooks folder
- its replay shows more clean replies stopped
- its replay shows nothing gained

**The card** shows two pairs of numbers, each as today against with the change:

- held-back corrected replies the gate catches
- clean replies it wrongly stops

**Build** is `i-dream reader gate build <id>`. It runs the gate's tests after applying the patch and commits when they pass.

- If a test fails or the commit is refused, the hook goes back as it was. The change stays accepted and the reason is kept.
- It refuses a change you have not accepted.
- It refuses a hook file with edits that are not committed.

`i-dream reader gate list` shows every change and where it stands. The changes are kept in `~/.claude/i-dream/gate-changes/`.

The fixes come from the `landed` rows of each run. The counts come from the atone log, matched by the mistake ids in the fix's cluster. `status --json` carries the same numbers as `reader.fix_effects`.

## Verdicts

A row has three verdicts: PASS, FAIL, or UNKNOWN. UNKNOWN means its data is missing or not yet measurable.

UNKNOWN never counts as passing. It is reported, not hidden.

A row that stays UNKNOWN for more than 14 days turns to FAIL, and its message says how long it has gone unmeasured. Without that, a row nobody can measure would say nothing for ever while the run still exits clean. The day each row first read UNKNOWN is kept in `~/.claude/i-dream/verify-unknown.json`. A row that is measured again starts over.

### When data is missing

- A part with no data on file reads UNKNOWN: no metacog call, no ingest queue, no weekly review, no daily run.
- A part that used to run and stopped reads FAIL, since the runs around it show it should have.
- A job the daily run marks as running reads FAIL only when its process is gone. The time in the record is when the whole pass began, so it cannot say how long the job has run.
- When the transcripts or `interventions.json` cannot be read, the delivery rows are UNKNOWN and the other rows still report.
- Journal lines that fail to parse add a `journal-readable` UNKNOWN row, since the cycle rows may then be judging an older cycle.

### What counts as a delivery

Delivery counts only hook attachment records dated inside the window. A tag quoted in conversation does not count, such as an agent reading `i-dream promotions`.

An old delivery inside a resumed session's file does not count either.

Hints are now delivered by the synchronous prompt hook, and `HINTS_DELIVERED` in src/interventions.rs is true. Before that, `hint-delivery` stayed red because the async prompt hook printed nothing.

## Why these thresholds

- **36h for `cycle-ran`.** Since 2026-10-06 the cycle runs daily at about 23:00 UTC. 36h leaves a few hours of slack for a late or usage-gated run.
- **48h for `idle-cycle`.** The daemon runs its own cycle at least every 24h, with or without an idle machine. That cycle collects outcomes, decays pins, consolidates the outside domains and scans firings, and the nightly run does none of it. In November 2026 it stopped for 14 days while every other row passed.
- **3 cycles for SWS, REM and Wake.** One quiet night is normal, and three in a row is not. Before 2026-10-06 the cycle ran several times a day, and almost every run found 8 to 13 associations.
- **48h for the queue.** This is the ingest-queue lane's own drain cadence (`cadence_hours: 48` in src/modules/registry.rs).
- **7 days for the reader.** The weekly run will not write a new page while the previous one is unanswered, so a page older than a week stalls the review.
- **8 days for the weekly review.** It runs every Tuesday, so eight days allows a run one day late. `status` calls it overdue at the same age.
- **2 days and three quarters for `firing-scan`.** The scan runs with the idle cycle, at least daily, once a session has settled. On the live store in December every pair older than two days had been judged.

## Replaying history

`i-dream verify --history` evaluates the replayable rows at the end of every calendar day, from the first journal entry through today. It prints the rows failing on each day, and `--json` gives a machine-readable list. It exits 1 when today is red.

Against the real journal in October, it showed `cycle-budget` failing from 2026-10-06. REM and Wake failed from 2026-10-08, the first day with three silent cycles.

## Known limits

- `nudge-delivery` passes when any one live nudge arrived. It does not say which nudges have gone quiet.
- REM and Wake count cycles that read no new sessions, so three quiet nights with nothing to read could fail them. This has not been seen in the journal yet.
- The delivery scan matches raw JSON text, which relies on Claude Code writing compact JSON. A change to that format would read as no deliveries.

The adversarial review of this check is kept locally at `.claude/output/20261019-verify-validation/validator.md`.
