//! The `verify` verb: is i-dream producing what it exists to produce?
//!
//! `status` reports whether each part is alive. This reports whether the
//! pipeline's OUTCOMES are happening (patterns, associations, insights,
//! delivery into sessions, the weekly review being answered), one row per
//! stage, as defined in docs/35-outcome-contract.md. It reads only files
//! i-dream and Claude Code already write, and changes nothing.
//!
//! The journal-backed rows are pure functions of the journal and a point in
//! time, so `--history` can replay them across every day the journal covers.
//! That replay is how the check itself was proven: it must fail from
//! 2026-10-06, the day REM and Wake stopped running.

use anyhow::Result;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::io::BufRead;
use std::path::Path;

use crate::interventions::Intervention;
use crate::modules::dreaming::DreamEntry;
use crate::modules::prospective::Intention;
use crate::reader::ReaderState;
use crate::status::DailyJob;

const CYCLE_MAX_AGE_HOURS: i64 = 36;
const PHASE_WINDOW_CYCLES: usize = 3;
const QUEUE_MAX_HOURS: f64 = 48.0;
const DELIVERY_WINDOW_DAYS: i64 = 7;
const READER_MAX_WAIT_DAYS: i64 = 7;
/// A weekly run a day late is still on time.
const WEEKLY_MAX_AGE_DAYS: i64 = 8;
const METACOG_RECENT_CALLS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Pass,
    Fail,
    Unknown,
}

/// What a failing row means for the owner, which decides how loudly it is shown.
/// Only `Stopped` may turn the menu red: an overdue chore shown as "broken"
/// teaches them to ignore the one that is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Meaning {
    /// A part of i-dream no longer does its job.
    Stopped,
    /// Upkeep an agent owes, such as a test to run again.
    Chore,
    /// Everything ran, and what came out is weak.
    Result,
    /// It waits on the owner, and the menu already counts it as theirs.
    Owner,
}

/// Every row's meaning. A new row must be added here, or its test fails.
fn meaning(row: &str) -> Option<Meaning> {
    Some(match row {
        "cycle-ran" | "extractors-ok" | "idle-cycle" | "weekly-ran" | "sws-patterns" | "rem-associations"
        | "wake-insights" | "ingest-queue" | "metacog-calls" | "nudge-delivery" | "hint-delivery" | "rules-ready" => {
            Meaning::Stopped
        }
        "gate-replay" | "class-count" | "note-test" | "firing-scan" | "delivery-agrees" | "cycle-budget"
        | "fixes-built" | "journal-readable" => Meaning::Chore,
        "effect" => Meaning::Result,
        "reader-answered" => Meaning::Owner,
        _ => return None,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub row: &'static str,
    pub verdict: Verdict,
    pub meaning: Meaning,
    /// What was measured, in words a person can act on.
    pub detail: String,
    /// The issue in a few words, where the row's own name for it is too general.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Check {
    fn new(row: &'static str, verdict: Verdict, detail: impl Into<String>) -> Self {
        Check { row, verdict, meaning: meaning(row).unwrap_or(Meaning::Chore), detail: detail.into(), title: None }
    }
}

#[derive(Serialize)]
pub struct Report {
    pub as_of: DateTime<Utc>,
    /// Present while the owner has i-dream paused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<crate::pause::Pause>,
    pub checks: Vec<Check>,
}

impl Report {
    /// True when no row failed. UNKNOWN rows do not fail the report, but they
    /// are never shown as passing either.
    pub fn ok(&self) -> bool {
        self.checks.iter().all(|c| c.verdict != Verdict::Fail)
    }
}

/// The rows that depend only on the dream journal, evaluated as of `as_of`:
/// entries after that moment are ignored, so the same function serves both
/// today's check and the historical replay.
pub fn journal_checks(entries: &[DreamEntry], as_of: DateTime<Utc>) -> Vec<Check> {
    let mut seen: Vec<&DreamEntry> = entries.iter().filter(|e| e.timestamp <= as_of).collect();
    seen.sort_by_key(|e| e.timestamp);
    let Some(newest) = seen.last().copied() else {
        return ["cycle-ran", "sws-patterns", "rem-associations", "wake-insights", "cycle-budget", "ingest-queue"]
            .into_iter()
            .map(|r| Check::new(r, Verdict::Unknown, "no dream cycle recorded yet"))
            .collect();
    };
    let mut out = Vec::new();

    let age = as_of - newest.timestamp;
    out.push(Check::new(
        "cycle-ran",
        if age <= Duration::hours(CYCLE_MAX_AGE_HOURS) { Verdict::Pass } else { Verdict::Fail },
        format!("newest cycle {}h ago (limit {CYCLE_MAX_AGE_HOURS}h)", age.num_hours()),
    ));

    // Same three-cycle window as REM and Wake, counted over cycles that had
    // sessions to read: one quiet night is normal, three are not.
    let analyzing: Vec<&DreamEntry> = seen
        .iter()
        .rev()
        .filter(|e| e.sessions_analyzed > 0)
        .take(PHASE_WINDOW_CYCLES)
        .copied()
        .collect();
    let patterns: u64 = analyzing.iter().map(|e| e.patterns_extracted).sum();
    out.push(Check::new(
        "sws-patterns",
        if patterns > 0 {
            Verdict::Pass
        } else if analyzing.len() == PHASE_WINDOW_CYCLES {
            Verdict::Fail
        } else {
            Verdict::Unknown
        },
        format!("{patterns} pattern(s) over the last {} cycle(s) that read sessions", analyzing.len()),
    ));

    let window: Vec<&DreamEntry> = seen.iter().rev().take(PHASE_WINDOW_CYCLES).copied().collect();
    let full_window = window.len() == PHASE_WINDOW_CYCLES;
    let phase_row = |row: &'static str, what: &str, total: u64| {
        let verdict = if total > 0 {
            Verdict::Pass
        } else if full_window {
            Verdict::Fail
        } else {
            Verdict::Unknown
        };
        Check::new(row, verdict, format!("{total} {what} over the last {} cycle(s)", window.len()))
    };
    out.push(phase_row(
        "rem-associations",
        "association(s)",
        window.iter().map(|e| e.associations_found).sum(),
    ));
    out.push(phase_row(
        "wake-insights",
        "insight(s) promoted",
        window.iter().map(|e| e.insights_promoted).sum(),
    ));

    out.push(match &newest.assay {
        Some(a) => Check::new(
            "cycle-budget",
            if a.budget_ratio <= 1.0 { Verdict::Pass } else { Verdict::Fail },
            format!(
                "newest cycle spent {:.2}x its budget ({} tokens); over 1.0 starves the later phases",
                a.budget_ratio, newest.tokens_used
            ),
        ),
        None => Check::new("cycle-budget", Verdict::Unknown, "newest cycle has no assay panel"),
    });

    out.push(match &newest.assay {
        Some(a) => Check::new(
            "ingest-queue",
            if a.queue_oldest_hours < QUEUE_MAX_HOURS { Verdict::Pass } else { Verdict::Fail },
            format!(
                "{} item(s) queued, oldest {:.0}h (limit {QUEUE_MAX_HOURS:.0}h)",
                a.queue_depth, a.queue_oldest_hours
            ),
        ),
        None => Check::new("ingest-queue", Verdict::Unknown, "newest cycle has no assay panel"),
    });

    out
}

/// The budget row, from the newest extractor run: dreaming, metacog and
/// introspection together. `None` when no run has been logged, so the
/// journal's dreaming-only row stands in.
pub fn extractor_budget_check(ledger: &str) -> Option<Check> {
    let newest = ledger
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .last()?;
    let tokens = newest.get("tokens")?.as_u64()?;
    let budget = newest.get("budget")?.as_u64()?.max(1);
    let ratio = tokens as f64 / budget as f64;
    Some(Check::new(
        "cycle-budget",
        if ratio <= 1.0 { Verdict::Pass } else { Verdict::Fail },
        format!("newest extractor run spent {ratio:.2}x its budget ({tokens} of {budget} tokens, all modules)"),
    ))
}

/// The cycle-ran row from the extractor ledger. The daily run logs a row even
/// when dreaming skips a quiet day, so a run inside the limit is a cycle that
/// ran. `None` when no run has been logged.
pub fn extractor_ran_check(ledger: &str, as_of: DateTime<Utc>) -> Option<Check> {
    let newest: DateTime<Utc> = ledger
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| v.get("ts")?.as_str()?.parse().ok())
        .max()?;
    let age = as_of - newest;
    Some(Check::new(
        "cycle-ran",
        if age <= Duration::hours(CYCLE_MAX_AGE_HOURS) { Verdict::Pass } else { Verdict::Fail },
        format!("newest daily run {}h ago (limit {CYCLE_MAX_AGE_HOURS}h)", age.num_hours()),
    ))
}

/// Why the daily run's newest try of one of i-dream's jobs counts as broken:
/// it failed, was stopped at its time limit, or is marked running with its
/// process gone.
///
/// `last_good` is when the job last finished its work by i-dream's own
/// records. A run by hand after the broken try clears it.
fn broken_try(job: Option<&DailyJob>, last_good: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Option<String> {
    let job = job?;
    let ended = job.started.map(|s| s + Duration::seconds(job.seconds as i64) + Duration::minutes(1));
    if last_good.zip(ended).is_some_and(|(good, ended)| good > ended) {
        return None;
    }
    let started = job.started.map_or_else(String::new, |s| format!(" (in the run that began {}h ago)", (now - s).num_hours()));
    match job.state.as_str() {
        "failed" if job.reason.is_empty() => Some(format!("no reason recorded{started}")),
        "failed" => Some(format!("{}{started}", job.reason)),
        "running" if job.pid.is_some_and(|p| !crate::daemon::is_process_alive(p)) => {
            Some(format!("cut off halfway{started}"))
        }
        _ => None,
    }
}

/// Did the newest daily run do its work? A run whose modules failed still logs
/// a row, and a run that was stopped logs none, so this reads both the ledger
/// and `job`, the daily run's own record of its newest try.
pub fn extractor_outcome_check(ledger: &str, job: Option<&DailyJob>, now: DateTime<Utc>) -> Check {
    let newest = ledger
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| Some((v.get("ts")?.as_str()?.parse::<DateTime<Utc>>().ok()?, v)))
        .last();
    if let Some(why) = broken_try(job, newest.as_ref().map(|(t, _)| *t), now) {
        return Check::new("extractors-ok", Verdict::Fail, format!("newest daily run did not finish: {why}"));
    }
    let Some((_, newest)) = newest else {
        return Check::new("extractors-ok", Verdict::Unknown, "no daily run logged yet");
    };
    let failed: Vec<&str> = newest
        .get("failed")
        .and_then(|f| f.as_array())
        .map(|names| names.iter().filter_map(|n| n.as_str()).collect())
        .unwrap_or_default();
    if failed.is_empty() {
        Check::new("extractors-ok", Verdict::Pass, "newest daily run: no module failed")
    } else {
        Check::new(
            "extractors-ok",
            Verdict::Fail,
            format!("newest daily run failed: {}", failed.join(", ")),
        )
    }
}

/// Did the weekly review run? It is the only thing that puts findings in front
/// of the owner, and with no page waiting nothing else shows that it stopped.
pub fn weekly_ran_check(state: Option<&ReaderState>, job: Option<&DailyJob>, now: DateTime<Utc>) -> Check {
    let row = |verdict, detail: String| Check::new("weekly-ran", verdict, detail);
    let last = state.and_then(|s| s.last_weekly);
    if let Some(f) = state.and_then(|s| s.weekly_failure.as_ref()) {
        return row(Verdict::Fail, format!("the weekly review failed: {}", f.error));
    }
    if let Some(why) = broken_try(job, last, now) {
        return row(Verdict::Fail, format!("the weekly review did not finish: {why}"));
    }
    let Some(last) = last else {
        return row(Verdict::Unknown, "no weekly review recorded".into());
    };
    let days = (now - last).num_days();
    row(
        if now - last <= Duration::days(WEEKLY_MAX_AGE_DAYS) { Verdict::Pass } else { Verdict::Fail },
        format!("last weekly review {days} day(s) ago (limit {WEEKLY_MAX_AGE_DAYS})"),
    )
}

/// Is there anything for a session to be given: live dream rules, and project
/// briefs? Dreaming can report insights while both shelves are bare.
/// `cycles` says whether i-dream has run enough to have made any.
pub fn rules_ready_check(rules: usize, briefs: usize, cycles: usize) -> Check {
    let detail = format!("{rules} live dream rule(s) and {briefs} project brief(s) ready for sessions");
    let verdict = if rules > 0 && briefs > 0 {
        Verdict::Pass
    } else if cycles >= PHASE_WINDOW_CYCLES {
        Verdict::Fail
    } else {
        Verdict::Unknown
    };
    Check::new("rules-ready", verdict, detail)
}

/// An insight reaches a session only as a rule, so a passing `wake-insights`
/// row also needs one of its cycles' insights to have become one. `made` holds
/// when each dream rule was created, spent and expired ones included.
fn require_rules_from_insights(row: &mut Check, journal: &[DreamEntry], made: &[DateTime<Utc>]) {
    if row.verdict != Verdict::Pass {
        return;
    }
    let mut cycles: Vec<DateTime<Utc>> = journal.iter().map(|e| e.timestamp).collect();
    cycles.sort();
    // A rule is written just before its cycle's journal entry, so the window
    // opens at the entry before the three being judged.
    let since = cycles.iter().rev().nth(PHASE_WINDOW_CYCLES);
    let rules = made.iter().filter(|t| since.is_none_or(|s| *t > s)).count();
    row.detail.push_str(&format!("; {rules} became rule(s)"));
    if rules == 0 {
        row.verdict = Verdict::Fail;
    }
}

/// Cycles that only dreamed again what a rule already says are working, not
/// stuck: Wake judged each one and renewed its rule. `repeats` holds when each
/// association found to be covered was last dreamed. True when that settled it.
fn count_repeats_as_working(row: &mut Check, journal: &[DreamEntry], repeats: &[DateTime<Utc>]) -> bool {
    if row.verdict != Verdict::Fail {
        return false;
    }
    let mut cycles: Vec<DateTime<Utc>> = journal.iter().map(|e| e.timestamp).collect();
    cycles.sort();
    let since = cycles.iter().rev().nth(PHASE_WINDOW_CYCLES);
    let n = repeats.iter().filter(|t| since.is_none_or(|s| *t > s)).count();
    if n > 0 {
        row.verdict = Verdict::Pass;
        row.detail.push_str(&format!("; {n} repeated a rule already in place"));
    }
    n > 0
}

/// The ingest-queue row from the queue folder as it is now.
pub fn queue_check(depth: usize, oldest_hours: Option<f64>) -> Check {
    let oldest = oldest_hours.unwrap_or(0.0);
    Check::new(
        "ingest-queue",
        if oldest < QUEUE_MAX_HOURS { Verdict::Pass } else { Verdict::Fail },
        format!("{depth} item(s) queued, oldest {oldest:.0}h (limit {QUEUE_MAX_HOURS:.0}h)"),
    )
}

/// Share of the items the hooks matched that also show up as delivered in
/// session transcripts, below which the two sides are called out of step.
const DELIVERY_AGREE_MIN_SHARE: f64 = 0.5;

/// Do the hooks' ledger and the session transcripts tell the same story?
///
/// The two sides count different things: the ledger counts (item, session)
/// matches, the transcripts show which items arrived at all. So the row
/// compares items with items: of the distinct live items the ledger matched in
/// the window (`fired_ids`, from `fired_pairs` matches), how many appear as
/// delivered (`delivered_ids`). Both sides empty is UNKNOWN, since nothing was
/// there to compare, and one side empty beside a busy other side is a FAIL.
/// Ids are compared by their 8-hex prefix.
pub fn delivery_agrees_check(
    fired_pairs: usize,
    fired_ids: &HashSet<String>,
    delivered_ids: &HashSet<String>,
) -> Check {
    let prefix = |s: &String| s.chars().take(8).collect::<String>();
    let fired: HashSet<String> = fired_ids.iter().map(prefix).collect();
    let delivered: HashSet<String> = delivered_ids.iter().map(prefix).collect();
    let detail = |reached: usize| {
        format!(
            "ledger matched {} item(s) in {fired_pairs} item-session match(es); transcripts show {} item(s) delivered; {reached} item(s) on both sides",
            fired.len(),
            delivered.len()
        )
    };
    if fired.is_empty() && delivered.is_empty() {
        return Check::new("delivery-agrees", Verdict::Unknown, "no item matched and none delivered in the window");
    }
    let reached = fired.intersection(&delivered).count();
    let share = if fired.is_empty() { 0.0 } else { reached as f64 / fired.len() as f64 };
    let verdict = if share >= DELIVERY_AGREE_MIN_SHARE { Verdict::Pass } else { Verdict::Fail };
    Check::new("delivery-agrees", verdict, detail(reached))
}

/// How a note test is going: `settings` and `log` are its two files. Once it is
/// over the row is red until its result is read, or nobody would come back to it.
pub fn note_test_check(settings: &str, log: &str, now: DateTime<Utc>) -> Option<Check> {
    let s: serde_json::Value = serde_json::from_str(settings).ok()?;
    let at = |key: &str| DateTime::from_timestamp(s[key].as_i64()?, 0);
    let (from, until) = (at("from")?, at("until")?);
    if s["read"].is_string() {
        return None;
    }
    let said: Vec<bool> = log
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()?["shown"].as_bool())
        .collect();
    let shown = said.iter().filter(|s| **s).count();
    let counts = format!("{shown} notes shown, {} kept back", said.len() - shown);
    Some(if now < until {
        let day = |t: DateTime<Utc>| (t - from).num_days();
        Check::new("note-test", Verdict::Pass, format!("day {} of {}: {counts}", day(now) + 1, day(until)))
    } else {
        Check::new("note-test", Verdict::Fail, format!("over, result not read: {counts}. Run scripts/note-test.py judge"))
    })
}

/// The live (item, session) pairs the hooks ledgered after `from` and up to
/// `to`. Mirrors the status counter's reading of `would-fire.jsonl`.
fn live_pairs(ledger: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> HashSet<(String, String)> {
    let mut pairs = HashSet::new();
    for v in ledger.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()) {
        if v.get("state").and_then(|s| s.as_str()) != Some("live") || v.get("kept").is_some() {
            continue;
        }
        let at = match v.get("ts").and_then(|t| t.as_i64()) {
            Some(secs) => DateTime::from_timestamp(secs, 0),
            None => v
                .get("ts")
                .and_then(|t| t.as_str())
                .and_then(|t| t.parse::<DateTime<Utc>>().ok()),
        };
        if !at.is_some_and(|t| t > from && t <= to) {
            continue;
        }
        let Some(id) = v.get("id").and_then(|i| i.as_str()) else { continue };
        let sid = v.get("sid").and_then(|s| s.as_str()).unwrap_or("");
        pairs.insert((id.to_string(), sid.to_string()));
    }
    pairs
}

/// The distinct live items (by id) and the (item, session) pair count the
/// hooks ledgered since `cutoff`, so the row can compare items.
pub fn fired_items_since(ledger: &str, cutoff: DateTime<Utc>) -> (usize, HashSet<String>) {
    let pairs = live_pairs(ledger, cutoff, DateTime::<Utc>::MAX_UTC);
    let ids = pairs.iter().map(|(i, _)| i.clone()).collect();
    (pairs.len(), ids)
}

/// The daily reads that gave metacog something to do. `quiet` is when metacog
/// looked and found no new session; the read it belongs to is logged within the
/// hour after.
pub fn reads_with_work(reads: &[DateTime<Utc>], quiet: &[DateTime<Utc>]) -> Vec<DateTime<Utc>> {
    let was_quiet = |r: &DateTime<Utc>| quiet.iter().any(|q| q <= r && *r - *q <= Duration::hours(1));
    reads.iter().filter(|r| !was_quiet(r)).copied().collect()
}

/// The metacog calls are healthy now: they are still being made, and none of
/// the latest few sent an empty request. `audits` is (timestamp, units
/// analyzed) per audit file and `reads` when each daily read that spent tokens
/// was logged, both in any order.
///
/// Only the latest [`METACOG_RECENT_CALLS`] calls inside the last week count,
/// so a fixed bug stops alarming after a few good calls. The same number of
/// daily reads with no call after them means metacog has stopped.
pub fn metacog_calls_check(audits: &[(&str, u64)], reads: &[DateTime<Utc>], as_of: DateTime<Utc>) -> Check {
    let mut calls: Vec<(DateTime<Utc>, u64)> =
        audits.iter().filter_map(|(ts, n)| Some((ts.parse::<DateTime<Utc>>().ok()?, *n))).collect();
    calls.sort_by_key(|(t, _)| *t);
    // A read is logged minutes after the call it made, so allow it an hour.
    let since = calls.last().map(|(t, _)| *t + Duration::hours(1));
    let missed = reads.iter().filter(|r| since.is_none_or(|s| **r > s)).count();
    if missed >= METACOG_RECENT_CALLS {
        return Check::new("metacog-calls", Verdict::Fail, format!("no metacog call in the last {missed} daily read(s)"));
    }
    calls.retain(|(t, _)| as_of - *t <= Duration::days(DELIVERY_WINDOW_DAYS));
    let latest = &calls[calls.len().saturating_sub(METACOG_RECENT_CALLS)..];
    if latest.is_empty() {
        return Check::new(
            "metacog-calls",
            Verdict::Unknown,
            format!("no metacog call in the last {DELIVERY_WINDOW_DAYS} days"),
        );
    }
    let empty = latest.iter().filter(|(_, n)| *n == 0).count();
    Check::new(
        "metacog-calls",
        if empty == 0 { Verdict::Pass } else { Verdict::Fail },
        format!("{empty} of the latest {} metacog call(s) sent no units", latest.len()),
    )
}

/// How old the daemon's last idle cycle may be. The daemon runs one at least
/// every 24h, so two days means it has stopped.
const IDLE_CYCLE_LIMIT_HOURS: i64 = 48;

/// Has the daemon's own no-model cycle run recently? It collects outcomes,
/// decays pins, consolidates the outside domains and scans firings, and the
/// nightly run does none of that, so the nightly rows cannot stand in for it.
pub fn idle_cycle_check(last: Option<DateTime<Utc>>, as_of: DateTime<Utc>) -> Check {
    let Some(last) = last else {
        return Check::new("idle-cycle", Verdict::Unknown, "no idle cycle recorded in state.json");
    };
    let hours = (as_of - last).num_hours();
    Check::new(
        "idle-cycle",
        if hours < IDLE_CYCLE_LIMIT_HOURS { Verdict::Pass } else { Verdict::Fail },
        format!("last idle cycle {hours}h ago (limit {IDLE_CYCLE_LIMIT_HOURS}h)"),
    )
}

/// How long the daemon gets to judge what a session was shown: its idle cycle
/// runs at least daily, and waits for a session to settle first.
const FIRING_GRACE_DAYS: i64 = 2;
/// How far back the scan reaches, so also how far back this row looks.
const FIRING_WINDOW_DAYS: i64 = 14;
/// A healthy scan has judged every settled pair; the slack is for sessions
/// whose transcript never appears.
const FIRING_MIN_SHARE: f64 = 0.75;

/// Is the firing scan judging what sessions were shown? `shown` counts the
/// item-session pairs old enough to have been judged, `judged` how many of
/// those same pairs the firing ledger holds.
pub fn firing_scan_check(shown: usize, judged: usize) -> Check {
    if shown == 0 {
        return Check::new("firing-scan", Verdict::Unknown, "no live item was shown in the window");
    }
    Check::new(
        "firing-scan",
        if judged as f64 >= shown as f64 * FIRING_MIN_SHARE { Verdict::Pass } else { Verdict::Fail },
        format!("firing ledger judged {judged} of {shown} hint/nudge-session pair(s) shown over {FIRING_GRACE_DAYS} days ago"),
    )
}

/// Delivery rows: did live nudges and hints actually reach a session?
/// `delivered` holds the 8-hex id prefixes found in hook attachment records;
/// `None` means there was nothing to look in: the transcripts could not be read,
/// or no session ran in the window. That is UNKNOWN, not FAIL.
pub fn delivery_checks(items: &[Intervention], delivered: Option<&HashSet<String>>) -> Vec<Check> {
    let Some(delivered) = delivered else {
        return ["nudge-delivery", "hint-delivery"]
            .into_iter()
            .map(|r| Check::new(r, Verdict::Unknown, "no session transcript to read in the window"))
            .collect();
    };
    let row = |name: &'static str, form: &str| {
        let live: Vec<String> = items
            .iter()
            .filter(|i| i.form == form && i.state == "live")
            .map(|i| i.id.chars().take(8).collect())
            .collect();
        if live.is_empty() {
            return Check::new(name, Verdict::Unknown, format!("no live {form}s to deliver"));
        }
        let reached = live.iter().filter(|id| delivered.contains(*id)).count();
        Check::new(
            name,
            if reached > 0 { Verdict::Pass } else { Verdict::Fail },
            format!(
                "{reached} of {} live {form}s reached a session in the last {DELIVERY_WINDOW_DAYS} days",
                live.len()
            ),
        )
    };
    vec![row("nudge-delivery", "nudge"), row("hint-delivery", "hint")]
}

/// The weekly review only moves when its page is answered: the next run
/// refuses to write a new page over an unanswered one.
pub fn reader_check(state: Option<&ReaderState>, now: DateTime<Utc>) -> Check {
    let Some(s) = state else {
        return Check::new("reader-answered", Verdict::Unknown, "reader state not found");
    };
    if s.pending_pages.is_empty() {
        return Check::new("reader-answered", Verdict::Pass, "no page waiting on the owner");
    }
    // A later weekly run moves last_weekly without answering older pages, so
    // the age comes from the oldest page's own week; last_weekly is only the
    // fallback for a slug that does not name a week.
    let oldest = s.pending_pages.iter().filter_map(|p| page_week_start(p)).min().or(s.last_weekly);
    let Some(since) = oldest else {
        return Check::new("reader-answered", Verdict::Unknown, "pages pending but no date for them");
    };
    let days = (now - since).num_days();
    Check::new(
        "reader-answered",
        if days <= READER_MAX_WAIT_DAYS { Verdict::Pass } else { Verdict::Fail },
        format!(
            "{} waiting {days} day(s) on the owner (limit {READER_MAX_WAIT_DAYS})",
            s.pending_pages.iter().map(|p| crate::status::page_link(p)).collect::<Vec<_>>().join(" , ")
        ),
    )
}

/// The earliest moment a page for `idream-reader-<year>w<week>` can exist:
/// the Monday of that ISO week. The weekly run lands mid-week, so this errs
/// toward calling a page old a day or two early, never late.
fn page_week_start(slug: &str) -> Option<DateTime<Utc>> {
    let (year, week) = slug.rsplit_once('-')?.1.split_once('w')?;
    let d = NaiveDate::from_isoywd_opt(year.parse().ok()?, week.parse().ok()?, chrono::Weekday::Mon)?;
    Some(d.and_hms_opt(0, 0, 0)?.and_utc())
}

/// Whether the fixes the owner accepted made their mistakes rarer.
///
/// Mistakes fall back without help, so the row passes only when fixed ones
/// dropped clearly more often than unfixed ones, by the menu bar app's own
/// margin. It fails when they dropped clearly less often, or when most judged
/// fixes did not last: the mistake never dropped, or is back at its old rate.
/// In between nothing can be told, which is UNKNOWN. `unbuilt` is how many
/// accepted fixes are still owed, the count `fixes-built` judges.
pub fn effect_check(
    effects: &[crate::reader::effect::FixEffect],
    unfixed: &crate::reader::effect::Unfixed,
    unbuilt: usize,
    now: DateTime<Utc>,
) -> Check {
    use crate::reader::effect::{CLEAR_GAIN, MIN_BEFORE, WINDOW_DAYS, gain};
    let judged: Vec<_> = effects.iter().filter(|f| f.judgeable()).collect();
    if judged.is_empty() {
        let next = effects
            .iter()
            .filter(|f| f.after.is_none())
            .filter_map(|f| f.built)
            .map(|built| built + Duration::days(WINDOW_DAYS))
            .min()
            .filter(|t| *t > now);
        let when = next.map_or_else(String::new, |t| format!("; the first can be judged on {}", t.format("%F")));
        return Check::new(
            "effect",
            Verdict::Unknown,
            format!(
                "not measured: {unbuilt} accepted fix(es) not built, none both built {WINDOW_DAYS} days ago and recorded {MIN_BEFORE}+ times before{when}"
            ),
        );
    }
    let dropped = judged.iter().filter(|f| f.moved() == Some(true)).count();
    let lost: Vec<String> = judged
        .iter()
        .filter(|f| !f.held())
        .map(|f| {
            let (after, lately) = (f.after.unwrap_or(0), f.lately.unwrap_or(0));
            if f.moved() == Some(true) {
                format!("\"{}\" {}→{after}, now back at {lately}", f.title, f.before)
            } else {
                format!("\"{}\" {}→{after}", f.title, f.before)
            }
        })
        .collect();
    let gain = gain(effects, unfixed);
    let (verdict, word) = if lost.len() * 2 > judged.len() {
        (Verdict::Fail, "most fixes did not last")
    } else {
        match gain {
            Some(g) if g >= CLEAR_GAIN => (Verdict::Pass, "fixes are working"),
            Some(g) if g <= -CLEAR_GAIN => (Verdict::Fail, "fixed mistakes dropped less often than unfixed ones"),
            Some(_) => (Verdict::Unknown, "no clear effect: fixed mistakes dropped about as often as unfixed ones"),
            None => (Verdict::Unknown, "no unfixed mistake to compare with"),
        }
    };
    let mut msg = format!(
        "{word}; fixed {dropped} of {}, unfixed {} of {} recorded less after {WINDOW_DAYS} days ({unbuilt} accepted and not built)",
        judged.len(),
        unfixed.dropped,
        unfixed.judged
    );
    if !lost.is_empty() {
        msg.push_str(&format!("; did not last: {}", lost.join(", ")));
    }
    Check::new("effect", verdict, msg)
}

/// Proposal states that settle an accepted fix: it was built, or the owner
/// dropped or replaced it.
const SETTLED: [&str; 4] = ["done", "rejected", "obsolete", "superseded"];

/// The acceptance date of every accepted fix that is still owed, once per
/// proposal. A fix is owed until its proposal is settled, so one that was
/// put off, or whose proposal has gone from the file, still counts.
fn open_accepted(runs: &[crate::reader::WeeklyRun], proposals: &str) -> Vec<DateTime<Utc>> {
    let mut status: std::collections::HashMap<String, String> = Default::default();
    for v in proposals.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()) {
        if let Some(id) = v.get("id").and_then(|x| x.as_str()) {
            status.insert(id.to_string(), v.get("status").and_then(|s| s.as_str()).unwrap_or("open").to_string());
        }
    }
    let mut first: std::collections::BTreeMap<&str, DateTime<Utc>> = Default::default();
    for l in runs.iter().flat_map(|r| r.landed.iter()) {
        if !matches!(l.outcome.as_str(), "filed" | "already-filed") {
            continue;
        }
        // A landing that recorded no proposal id is tracked by its problem.
        let id = l.detail.as_deref().unwrap_or(&l.cluster);
        if !status.get(id).is_some_and(|s| SETTLED.contains(&s.as_str())) {
            let e = first.entry(id).or_insert(l.ts);
            *e = (*e).min(l.ts);
        }
    }
    first.into_values().collect()
}

/// How long an accepted fix may wait to be built before the row fails.
const UNBUILT_LIMIT_DAYS: i64 = 30;
/// How old the gate replay and the monthly count may be.
const REPLAY_LIMIT_DAYS: i64 = 35;

/// Are the fixes the owner accepted getting built? Accepting a fix files a
/// proposal, and a proposal left open changes nothing. `open_since` holds the
/// acceptance date of each accepted fix whose proposal is still open.
pub fn fixes_built_check(open_since: &[DateTime<Utc>], now: DateTime<Utc>) -> Check {
    let Some(oldest) = open_since.iter().min() else {
        return Check::new("fixes-built", Verdict::Pass, "no accepted fix is waiting to be built");
    };
    let days = (now - *oldest).num_days();
    let late = open_since.iter().filter(|t| (now - **t).num_days() > UNBUILT_LIMIT_DAYS).count();
    Check::new(
        "fixes-built",
        if late == 0 { Verdict::Pass } else { Verdict::Fail },
        format!(
            "{late} of {} accepted fix(es) unbuilt past {UNBUILT_LIMIT_DAYS} days; the oldest has waited {days} days",
            open_since.len()
        ),
    )
}

/// Do the gates still stop the corrected replies they are known to stop? Read from
/// the summary the gate replay writes: per kind of mistake, how many its gate blocked.
/// A pass means nothing was lost, not that every such mistake is caught: replies a
/// gate has never stopped are not in the set. No replay, or an empty one, is unknown.
///
/// A replay speaks only for the gates it ran. `changed` gives when a gate's
/// script last changed, and one changed since makes the replay out of date.
pub fn gate_replay_check(
    summary: Option<&serde_json::Value>,
    changed: impl Fn(&str) -> Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Check {
    let parsed = summary.and_then(|s| {
        let ts = s.get("ts")?.as_str()?.parse::<DateTime<Utc>>().ok()?;
        let rows: Vec<(String, u64, u64)> = s
            .get("classes")?
            .as_array()?
            .iter()
            .filter_map(|c| Some((c.get("class")?.as_str()?.to_string(), c.get("caught")?.as_u64()?, c.get("cases")?.as_u64()?)))
            .collect();
        Some((ts, rows))
    });
    let Some((ts, rows)) = parsed.filter(|(_, rows)| !rows.is_empty()) else {
        return Check::new("gate-replay", Verdict::Unknown, "no gate replay with judged cases on file");
    };
    let age = (now - ts).num_days();
    let missed: Vec<String> = rows.iter().filter(|(_, caught, cases)| caught < cases).map(|(c, caught, cases)| format!("{c} {caught} of {cases}")).collect();
    if age > REPLAY_LIMIT_DAYS {
        return Check::new("gate-replay", Verdict::Fail, format!("the last gate replay is {age} days old (limit {REPLAY_LIMIT_DAYS})"));
    }
    let names = summary.and_then(|s| s.get("classes")?.as_array()).into_iter().flatten().filter_map(|c| c.get("gate")?.as_str());
    let mut newer: Vec<&str> = names.flat_map(|g| g.split(", ")).filter(|g| changed(g).is_some_and(|t| t > ts)).collect();
    newer.dedup();
    if !newer.is_empty() {
        return Check::new(
            "gate-replay",
            Verdict::Fail,
            format!("changed since the replay of {}: {}; run scripts/gate-replay/rerun.sh", ts.format("%F"), newer.join(", ")),
        );
    }
    if missed.is_empty() {
        return Check::new("gate-replay", Verdict::Pass, format!("the gates still stop the {} replies they are known to stop (replay {age}d old)", rows.iter().map(|r| r.2).sum::<u64>()));
    }
    let (class, caught, cases) = rows.iter().find(|(_, caught, cases)| caught < cases).expect("a missed kind");
    let check = match class.as_str() {
        "halted-or-waited" => "Halt check",
        "unverified-done" => "Done check",
        _ => "Reply check",
    };
    Check {
        meaning: Meaning::Result,
        title: Some(format!("{check} missed {} of {cases}", cases - caught)),
        ..Check::new("gate-replay", Verdict::Fail, format!("gates missed corrected replies: {}", missed.join(", ")))
    }
}

/// Is there a recent count of the owner's corrections by kind? It is the only
/// measure with enough numbers to show a kind of mistake getting rarer.
pub fn class_count_check(latest: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Check {
    let Some(ts) = latest else {
        return Check::new("class-count", Verdict::Unknown, "no count of corrections by kind on file");
    };
    let age = (now - ts).num_days();
    Check::new(
        "class-count",
        if age <= REPLAY_LIMIT_DAYS { Verdict::Pass } else { Verdict::Fail },
        format!("corrections by kind last counted {age} days ago (limit {REPLAY_LIMIT_DAYS})"),
    )
}

/// Scan session transcripts modified within the window for `[i-dream:<id>]`
/// tags inside hook attachment records. Text quoted in conversation is not a
/// delivery, so only lines whose record type is `attachment` count.
/// Sub-agent transcripts (`<session>/subagents/*.jsonl`) are included: sub-agents
/// receive nudges too. Returns `None` when the projects folder cannot be read.
pub fn scan_delivered(projects: &Path, now: DateTime<Utc>) -> Option<HashSet<String>> {
    let since = now - Duration::days(DELIVERY_WINDOW_DAYS);
    let mut fresh_files = vec![];
    let mut stack = vec![std::fs::read_dir(projects).ok()?];
    while let Some(entries) = stack.pop() {
        for f in entries.flatten() {
            let p = f.path();
            let Ok(meta) = f.metadata() else { continue };
            if meta.is_dir() {
                if let Ok(sub) = std::fs::read_dir(&p) {
                    stack.push(sub);
                }
                continue;
            }
            if p.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            // The file time only skips files untouched in the window; each
            // record is then judged by its own timestamp, because a resumed old
            // session carries old deliveries in a freshly modified file.
            let fresh = meta.modified().map(|t| t >= std::time::SystemTime::from(since)).unwrap_or(false);
            if fresh {
                fresh_files.push((meta.len(), p));
            }
        }
    }
    // A week away from the Mac is not a delivery that failed.
    if fresh_files.is_empty() {
        return None;
    }
    // A week of transcripts runs to gigabytes and the menu waits on this, so a
    // few threads share it, largest file first.
    fresh_files.sort_by(|a, b| b.0.cmp(&a.0));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).min(4);
    let found = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut found = HashSet::new();
                    while let Some((_, p)) = fresh_files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        if let Ok(file) = std::fs::File::open(p) {
                            tags_in(std::io::BufReader::with_capacity(1 << 20, file), since, &mut found);
                        }
                    }
                    found
                })
            })
            .collect();
        workers.into_iter().filter_map(|w| w.join().ok()).flatten().collect()
    });
    Some(found)
}

/// Read a transcript line by line into one reused buffer. Its longest line sets
/// the memory used, not its size.
fn tags_in(mut file: impl BufRead, since: DateTime<Utc>, found: &mut HashSet<String>) {
    let mut line = Vec::new();
    while matches!(file.read_until(b'\n', &mut line), Ok(n) if n > 0) {
        collect_tags(&line, since, found);
        line.clear();
    }
}

fn collect_tags(line: &[u8], since: DateTime<Utc>, found: &mut HashSet<String>) {
    const TAG: &[u8] = b"[i-dream:";
    if !contains(line, TAG) || !contains(line, b"\"type\":\"attachment\"") {
        return;
    }
    if record_time(line).is_none_or(|t| t < since) {
        return;
    }
    let mut rest = line;
    while let Some(at) = find(rest, TAG) {
        let id = &rest[at + TAG.len()..];
        if id.len() > 8 && id[8] == b']' && id[..8].iter().all(|b| b.is_ascii_hexdigit()) {
            found.insert(String::from_utf8_lossy(&id[..8]).into_owned());
        }
        rest = &rest[at + TAG.len()..];
    }
}

/// The record's own top-level `"timestamp":"…"` value.
fn record_time(line: &[u8]) -> Option<DateTime<Utc>> {
    const KEY: &[u8] = b"\"timestamp\":\"";
    let start = find(line, KEY)? + KEY.len();
    let len = line[start..].iter().position(|b| *b == b'"')?;
    std::str::from_utf8(&line[start..start + len]).ok()?.parse().ok()
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    memchr::memmem::find(hay, needle)
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    find(hay, needle).is_some()
}

/// The parsed journal plus how many lines would not parse. Dropped lines are
/// reported, because a schema drift that stops the newest row parsing would
/// otherwise leave the rows judging an older, healthier cycle.
fn load_journal(home: &Path) -> (Vec<DreamEntry>, usize) {
    let body = std::fs::read_to_string(home.join(".claude/subconscious/dreams/journal.jsonl")).unwrap_or_default();
    let mut dropped = 0;
    let entries = body
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).map_err(|_| dropped += 1).ok())
        .collect();
    (entries, dropped)
}

pub fn gather(home: &Path, now: DateTime<Utc>) -> Result<Report> {
    let (journal, dropped) = load_journal(home);
    let mut checks = journal_checks(&journal, now);
    let spend = std::fs::read_to_string(home.join(".claude/subconscious").join(crate::daemon::EXTRACTOR_SPEND_LOG))
        .unwrap_or_default();
    // The journal rows are replayable history; today's run, budget and queue
    // are read from where they live now.
    let queue_dir = home.join(".claude/subconscious/dreams/ingest-queue");
    let depth = std::fs::read_dir(&queue_dir).ok().map(|d| {
        d.flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with(['_', '.']))
            .count()
    });
    let oldest = crate::modules::registry::oldest_child_age(&queue_dir).map(|d| d.as_secs_f64() / 3600.0);
    let live = [extractor_ran_check(&spend, now), extractor_budget_check(&spend), depth.map(|d| queue_check(d, oldest))];
    for row in live.into_iter().flatten() {
        let journal_row = checks.iter_mut().find(|c| c.row == row.row);
        match journal_row {
            Some(c) if row.row != "cycle-ran" || row.verdict == Verdict::Pass => *c = row,
            _ => {}
        }
    }
    let daily_run = crate::status::gather_daily_run(home);
    let job = |name: &str| daily_run.as_ref().and_then(|d| d.ours.iter().find(|j| j.name == name));
    checks.push(extractor_outcome_check(&spend, job("idream-daily"), now));
    let intentions = |file: &str| -> Vec<Intention> {
        std::fs::read_to_string(home.join(".claude/subconscious/intentions").join(file))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Intention>(l).ok())
            .filter(|i| i.action.source.starts_with("dream-wake:"))
            .collect()
    };
    let rules = intentions("registry.jsonl");
    let made: Vec<DateTime<Utc>> = rules.iter().chain(&intentions("expired.jsonl")).map(|i| i.created).collect();
    if let Some(row) = checks.iter_mut().find(|c| c.row == "wake-insights") {
        let repeats: Vec<DateTime<Utc>> =
            std::fs::read_to_string(home.join(".claude/subconscious/dreams/associations.json"))
                .ok()
                .and_then(|s| serde_json::from_str::<Vec<crate::modules::dreaming::Association>>(&s).ok())
                .unwrap_or_default()
                .iter()
                .filter(|a| a.covered_by.is_some())
                .filter_map(|a| a.last_seen)
                .collect();
        if !count_repeats_as_working(row, &journal, &repeats) {
            require_rules_from_insights(row, &journal, &made);
        }
    }
    let live_rules = rules.iter().filter(|i| i.expires > now && i.fire_count < i.max_fires).count();
    let briefs = std::fs::read_dir(home.join(".claude/subconscious/dreams/project-briefs"))
        .map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "md")).count())
        .unwrap_or(0);
    checks.push(rules_ready_check(live_rules, briefs, journal.len()));
    let last_idle = std::fs::read_to_string(home.join(".claude/subconscious/state.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("last_consolidation")?.as_str()?.parse::<DateTime<Utc>>().ok());
    checks.push(idle_cycle_check(last_idle, now));
    if dropped > 0 {
        checks.push(Check::new(
            "journal-readable",
            Verdict::Unknown,
            format!("{dropped} journal line(s) did not parse; the cycle rows may be judging an older cycle"),
        ));
    }
    let read = |rel: &str| std::fs::read_to_string(home.join(rel)).unwrap_or_default();
    checks.extend(note_test_check(&read(crate::at_action::NOTE_TEST), &read(crate::at_action::NOTE_TEST_LOG), now));
    // A broken interventions file must not hide every other row.
    match crate::interventions::load_interventions(&home.join(".claude/i-dream/interventions.json")) {
        Ok(items) => {
            let delivered = scan_delivered(&home.join(".claude/projects"), now);
            checks.extend(delivery_checks(&items, delivered.as_ref()));
            let would_fire = std::fs::read_to_string(home.join(".claude/i-dream/would-fire.jsonl")).unwrap_or_default();
            if let Some(d) = &delivered {
                let live_delivered: HashSet<String> = items
                    .iter()
                    .filter(|i| i.state == "live")
                    .map(|i| i.id.chars().take(8).collect::<String>())
                    .filter(|id| d.contains(id))
                    .collect();
                let (pairs, fired_ids) = fired_items_since(&would_fire, now - Duration::days(DELIVERY_WINDOW_DAYS));
                checks.push(delivery_agrees_check(pairs, &fired_ids, &live_delivered));
            }
            let mut shown = live_pairs(
                &would_fire,
                now - Duration::days(FIRING_WINDOW_DAYS),
                now - Duration::days(FIRING_GRACE_DAYS),
            );
            // The scan skips a row with no session: there is nothing to look in.
            shown.retain(|(_, sid)| !sid.is_empty());
            let judged: HashSet<(String, String)> =
                std::fs::read_to_string(home.join(".claude/subconscious").join(crate::firings::FIRINGS_LEDGER))
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                    // Hints and nudges only; lessons and rules have their own ids.
                    .filter_map(|v| {
                        let id = v.get("id")?.as_str()?.strip_prefix("N:")?.to_string();
                        Some((id, v.get("sid")?.as_str()?.to_string()))
                    })
                    .collect();
            checks.push(firing_scan_check(shown.len(), shown.intersection(&judged).count()));
        }
        Err(e) => checks.extend(["nudge-delivery", "hint-delivery"].into_iter().map(|r| {
            Check::new(r, Verdict::Unknown, format!("interventions.json unreadable: {e:#}"))
        })),
    }
    let reader: Option<ReaderState> = std::fs::read_to_string(home.join(".claude/i-dream/reader/state.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    checks.push(reader_check(reader.as_ref(), now));
    checks.push(weekly_ran_check(reader.as_ref(), job("idream-weekly"), now));
    let audits: Vec<(String, u64)> = std::fs::read_dir(home.join(".claude/subconscious/metacog/audits"))
        .map(|d| {
            d.flatten()
                .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                .filter_map(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .filter_map(|v| Some((v.get("timestamp")?.as_str()?.to_string(), v.get("units_analyzed")?.as_u64()?)))
                .collect()
        })
        .unwrap_or_default();
    let audit_refs: Vec<(&str, u64)> = audits.iter().map(|(t, n)| (t.as_str(), *n)).collect();
    let reads: Vec<DateTime<Utc>> = spend
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v.get("tokens").and_then(|t| t.as_u64()).unwrap_or(0) > 0)
        .filter_map(|v| v.get("ts")?.as_str()?.parse().ok())
        .collect();
    // A module switched off on purpose has nothing to answer for.
    let config = crate::config::Config::load(&home.join(".claude/subconscious/config.toml")).unwrap_or_default();
    if config.modules.metacog.enabled {
        let quiet: Vec<DateTime<Utc>> =
            std::fs::read_to_string(home.join(".claude/subconscious").join(crate::modules::metacog::QUIET_LEDGER))
                .unwrap_or_default()
                .lines()
                .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                .filter_map(|v| v.get("ts")?.as_str()?.parse().ok())
                .collect();
        checks.push(metacog_calls_check(&audit_refs, &reads_with_work(&reads, &quiet), now));
    }
    let atone_log = std::fs::read_to_string(home.join(".claude/atone/events.jsonl")).unwrap_or_default();
    let proposals = std::fs::read_to_string(home.join(".claude/proposals.jsonl")).unwrap_or_default();
    let runs = crate::reader::all_runs();
    let effects = crate::reader::effect::fix_effects(&runs, &atone_log, &proposals, now);
    let unfixed = crate::reader::effect::unfixed(&effects, &atone_log, now);
    // An accepted gate change is owed the same way as an accepted fix.
    let mut owed = open_accepted(&runs, &proposals);
    owed.extend(crate::reader::gate::owed(&home.join(".claude/i-dream/gate-changes")));
    checks.push(effect_check(&effects, &unfixed, owed.len(), now));
    checks.push(if runs.is_empty() {
        Check::new("fixes-built", Verdict::Unknown, "no weekly review on file")
    } else {
        fixes_built_check(&owed, now)
    });
    let read_json = |rel: &str| {
        std::fs::read_to_string(home.join(rel)).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
    };
    let gate_changed = |gate: &str| {
        let meta = std::fs::metadata(home.join(".claude/scripts/hooks").join(gate)).ok()?;
        Some(DateTime::<Utc>::from(meta.modified().ok()?))
    };
    checks.push(gate_replay_check(read_json(".claude/i-dream/gate-replay/summary.json").as_ref(), gate_changed, now));
    // A count that found nothing to count is not a count.
    let counted = read_json(".claude/i-dream/class-count/latest.json")
        .filter(|v| v.get("cases_both_readers").and_then(|n| n.as_u64()).unwrap_or(0) > 0)
        .and_then(|v| v.get("ts")?.as_str()?.parse::<DateTime<Utc>>().ok());
    checks.push(class_count_check(counted, now));
    let since_path = home.join(UNKNOWN_SINCE_PATH);
    let mut since: BTreeMap<String, DateTime<Utc>> = std::fs::read_to_string(&since_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let before = since.clone();
    let paused = crate::pause::current(home);
    if paused.is_some() {
        crate::pause::note_seen(home, now);
        since.clear();
    } else {
        age_unknowns(&mut checks, &mut since, now);
    }
    excuse_pause(&mut checks, paused.is_some(), crate::pause::last_seen(home), now);
    // Losing this file only restarts the clocks, so a failed write is not an error.
    if since != before && let Ok(body) = serde_json::to_string_pretty(&since) {
        let _ = std::fs::write(&since_path, body);
    }
    Ok(Report { as_of: now, paused, checks })
}

/// The rows that go red just because i-dream has not run lately.
const RUN_ROWS: [&str; 11] = [
    "cycle-ran", "sws-patterns", "rem-associations", "wake-insights", "ingest-queue", "extractors-ok",
    "idle-cycle", "weekly-ran", "firing-scan", "nudge-delivery", "hint-delivery",
];
/// How long after a pause the first runs have to catch up.
const RESUME_GRACE_HOURS: i64 = 36;

/// A part the owner stopped is not a broken part. While paused no row fails;
/// for a day and a half after, the rows that wait on a run do not either.
pub fn excuse_pause(checks: &mut [Check], paused: bool, last_paused: Option<DateTime<Utc>>, now: DateTime<Utc>) {
    let catching_up = last_paused.is_some_and(|t| (now - t).num_hours() < RESUME_GRACE_HOURS);
    let word = if paused { "paused" } else { "catching up after a pause" };
    for c in checks.iter_mut().filter(|c| c.verdict == Verdict::Fail) {
        if paused || (catching_up && RUN_ROWS.contains(&c.row)) {
            c.verdict = Verdict::Unknown;
            c.detail = format!("{word}; {}", c.detail);
        }
    }
}

/// How long a row may go unmeasured before that fails the run.
const UNKNOWN_LIMIT_DAYS: i64 = 14;
/// Where the day each row first read as unmeasured is kept, under home.
const UNKNOWN_SINCE_PATH: &str = ".claude/i-dream/verify-unknown.json";

/// Fail a row that has been unmeasurable for too long. A row nobody can
/// measure says nothing, and left alone it says nothing for ever while the
/// run still exits clean. `since` holds when each row first read as
/// unmeasured; a row that is measured again leaves it.
pub fn age_unknowns(checks: &mut [Check], since: &mut BTreeMap<String, DateTime<Utc>>, now: DateTime<Utc>) {
    since.retain(|row, _| checks.iter().any(|c| c.row == row && c.verdict == Verdict::Unknown));
    for c in checks.iter_mut().filter(|c| c.verdict == Verdict::Unknown) {
        let first = *since.entry(c.row.to_string()).or_insert(now);
        let days = (now - first).num_days();
        if days > UNKNOWN_LIMIT_DAYS {
            c.verdict = Verdict::Fail;
            c.detail = format!("{}; not measurable for {days} days (limit {UNKNOWN_LIMIT_DAYS})", c.detail);
            // Nobody knows that it stopped, only that nothing can tell. Finding out is an agent's job.
            if c.meaning == Meaning::Stopped {
                c.meaning = Meaning::Chore;
                c.title = Some(format!("Not measurable: {}", c.row.replace('-', " ")));
            }
        }
    }
}

/// One line per calendar day from the first journal entry through `today`,
/// including days with no cycle (so a gap shows as `cycle-ran`): which
/// replayable rows failed at that day's end.
pub fn history(home: &Path, now: DateTime<Utc>) -> Vec<(NaiveDate, Vec<&'static str>)> {
    history_of(&load_journal(home).0, now)
}

/// Today is judged as of `now`, not its end, so a cycle still due tonight
/// does not read as missed.
fn history_of(entries: &[DreamEntry], now: DateTime<Utc>) -> Vec<(NaiveDate, Vec<&'static str>)> {
    let last = now.date_naive();
    let Some(first) = entries.iter().map(|e| e.timestamp.date_naive()).min() else {
        return vec![];
    };
    first
        .iter_days()
        .take_while(|d| *d <= last)
        .map(|d| {
            let end = d.and_hms_opt(23, 59, 59).unwrap().and_utc().min(now);
            let failed = journal_checks(entries, end)
                .into_iter()
                .filter(|c| c.verdict == Verdict::Fail)
                .map(|c| c.row)
                .collect();
            (d, failed)
        })
        .collect()
}

pub fn render_text(r: &Report) -> String {
    let mut s = String::new();
    if r.paused.is_some() {
        s.push_str("PAUSED in Switchboard\n\n");
    }
    for c in &r.checks {
        let mark = match c.verdict {
            Verdict::Pass => "PASS   ",
            Verdict::Fail => "FAIL   ",
            Verdict::Unknown => "UNKNOWN",
        };
        s.push_str(&format!("{mark}  {:<17} {}\n", c.row, c.detail));
    }
    let failed = r.checks.iter().filter(|c| c.verdict == Verdict::Fail).count();
    let unknown = r.checks.iter().filter(|c| c.verdict == Verdict::Unknown).count();
    s.push_str(&format!(
        "\n{} of {} rows failing, {unknown} not measurable (contract: docs/35-outcome-contract.md)\n",
        failed,
        r.checks.len()
    ));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(title: &str, before: usize, after: Option<usize>) -> crate::reader::effect::FixEffect {
        crate::reader::effect::FixEffect {
            title: title.into(),
            slugs: vec!["s".into()],
            accepted: "2026-10-21T00:00:00Z".parse().unwrap(),
            built: Some("2026-10-21T00:00:00Z".parse().unwrap()),
            before,
            after,
            lately: after,
        }
    }

    fn unfixed(judged: usize, dropped: usize) -> crate::reader::effect::Unfixed {
        crate::reader::effect::Unfixed { judged, dropped }
    }

    #[test]
    fn an_accepted_fix_left_unbuilt_a_month_fails() {
        let now: DateTime<Utc> = "2026-11-23T00:00:00Z".parse().unwrap();
        assert_eq!(fixes_built_check(&[], now).verdict, Verdict::Pass);
        assert_eq!(fixes_built_check(&[now - Duration::days(29)], now).verdict, Verdict::Pass);
        let c = fixes_built_check(&[now - Duration::days(10), now - Duration::days(47)], now);
        assert_eq!(c.verdict, Verdict::Fail);
        assert!(c.detail.contains("1 of 2") && c.detail.contains("47 days"), "{}", c.detail);
        // The limit itself is still in time; the day after is late.
        assert_eq!(fixes_built_check(&[now - Duration::days(UNBUILT_LIMIT_DAYS)], now).verdict, Verdict::Pass);
        assert_eq!(fixes_built_check(&[now - Duration::days(UNBUILT_LIMIT_DAYS + 1)], now).verdict, Verdict::Fail);
    }

    #[test]
    fn an_accepted_fix_is_owed_until_its_proposal_is_settled() {
        let day = |n: i64| "2026-10-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap() + Duration::days(n);
        let landed = |outcome: &str, id: Option<&str>, n: i64| crate::reader::land::Landed {
            cluster: format!("c-{n}"),
            title: "t".into(),
            outcome: outcome.into(),
            detail: id.map(str::to_string),
            ts: day(n),
            accepted: None,
            proposal_status: None,
        };
        let run = |rows: Vec<crate::reader::land::Landed>| crate::reader::WeeklyRun { landed: rows, ..Default::default() };
        let runs = [
            run(vec![
                landed("filed", Some("p-open"), 1),
                landed("filed", Some("p-done"), 2),
                landed("filed", Some("p-rejected"), 3),
                landed("filed", Some("p-deferred"), 4),
                landed("filed", Some("p-gone"), 5),
                landed("filed", None, 6),
                landed("declined", Some("p-open"), 7),
                landed("noted", None, 8),
            ]),
            // The same fix accepted again later counts once, from the first time.
            run(vec![landed("already-filed", Some("p-open"), 20), landed("filed", Some("p-obsolete"), 21)]),
        ];
        let proposals = ["open", "done", "rejected", "deferred", "obsolete"]
            .map(|s| format!(r#"{{"id":"p-{s}","status":"{s}"}}"#))
            .join("\n");
        let mut owed = open_accepted(&runs, &proposals);
        owed.sort();
        // Owed: still open, put off, gone from the file, and filed with no id.
        assert_eq!(owed, vec![day(1), day(4), day(5), day(6)]);
    }

    #[test]
    fn a_gate_that_misses_a_corrected_reply_of_its_kind_fails() {
        let now: DateTime<Utc> = "2026-11-23T00:00:00Z".parse().unwrap();
        let summary = |caught: u64, ts: &str| {
            serde_json::json!({"ts": ts, "classes": [
                {"class": "halted-or-waited", "gate": "named-next-work-stop.sh", "cases": 3, "caught": caught}]})
        };
        assert_eq!(gate_replay_check(None, |_| None, now).verdict, Verdict::Unknown, "no replay is not a pass");
        assert_eq!(gate_replay_check(Some(&summary(3, "2026-11-20T00:00:00Z")), |_| None, now).verdict, Verdict::Pass);
        let miss = gate_replay_check(Some(&summary(1, "2026-11-20T00:00:00Z")), |_| None, now);
        assert_eq!(miss.verdict, Verdict::Fail);
        assert!(miss.detail.contains("1 of 3"), "{}", miss.detail);
        assert_eq!(miss.title.as_deref(), Some("Halt check missed 2 of 3"));
        assert_eq!(gate_replay_check(Some(&summary(3, "2026-09-01T00:00:00Z")), |_| None, now).verdict, Verdict::Fail, "a stale replay fails");
        let empty = serde_json::json!({"ts": "2026-11-20T00:00:00Z", "classes": []});
        assert_eq!(gate_replay_check(Some(&empty), |_| None, now).verdict, Verdict::Unknown, "a replay that judged nothing is not a pass");
    }

    #[test]
    fn a_gate_changed_since_its_replay_fails_the_row() {
        let now: DateTime<Utc> = "2026-11-23T00:00:00Z".parse().unwrap();
        let summary = serde_json::json!({"ts": "2026-11-20T00:00:00Z", "classes": [
            {"class": "unverified-done", "gate": "a-stop.sh, b-stop.py", "cases": 1, "caught": 1}]});
        let b_changed = |on: &str| {
            let on: DateTime<Utc> = on.parse().unwrap();
            gate_replay_check(Some(&summary), move |g| (g == "b-stop.py").then_some(on), now)
        };
        assert_eq!(b_changed("2026-11-19T00:00:00Z").verdict, Verdict::Pass);
        let c = b_changed("2026-11-21T00:00:00Z");
        assert_eq!(c.verdict, Verdict::Fail);
        assert!(c.detail.contains("b-stop.py") && !c.detail.contains("a-stop.sh"), "{}", c.detail);
    }

    #[test]
    fn the_monthly_count_must_exist_and_be_recent() {
        let now: DateTime<Utc> = "2026-11-23T00:00:00Z".parse().unwrap();
        assert_eq!(class_count_check(None, now).verdict, Verdict::Unknown);
        assert_eq!(class_count_check(Some(now - Duration::days(20)), now).verdict, Verdict::Pass);
        assert_eq!(class_count_check(Some(now - Duration::days(36)), now).verdict, Verdict::Fail);
    }

    #[test]
    fn effect_is_unknown_until_a_fix_is_old_enough() {
        let now: DateTime<Utc> = "2026-10-25T00:00:00Z".parse().unwrap();
        let c = effect_check(&[fix("a", 3, None)], &unfixed(4, 2), 0, now);
        assert_eq!(c.verdict, Verdict::Unknown);
        assert!(c.detail.contains("2026-11-04"), "{}", c.detail);
    }

    #[test]
    fn effect_passes_only_when_fixed_mistakes_drop_more_often_than_unfixed_ones() {
        let now: DateTime<Utc> = "2026-11-10T00:00:00Z".parse().unwrap();
        let fixes = [fix("a", 3, Some(1)), fix("b", 2, Some(2)), fix("one-off", 1, Some(0))];
        let c = effect_check(&fixes, &unfixed(10, 2), 4, now);
        assert_eq!(c.verdict, Verdict::Pass);
        assert!(c.detail.contains("fixed 1 of 2, unfixed 2 of 10") && c.detail.contains("\"b\" 2→2"), "{}", c.detail);
        assert!(c.detail.contains("4 accepted and not built"), "{}", c.detail);
        assert_eq!(effect_check(&fixes, &unfixed(10, 5), 4, now).verdict, Verdict::Unknown, "the same share proves nothing");
        assert_eq!(effect_check(&fixes, &unfixed(10, 9), 4, now).verdict, Verdict::Fail, "worse than no fix at all");
        assert_eq!(effect_check(&fixes, &unfixed(0, 0), 4, now).verdict, Verdict::Unknown, "nothing to compare with");
    }

    #[test]
    fn effect_fails_when_the_fixed_mistakes_come_back() {
        let now: DateTime<Utc> = "2026-11-10T00:00:00Z".parse().unwrap();
        let mut back = fix("a", 3, Some(0));
        back.lately = Some(3);
        let c = effect_check(&[back], &unfixed(10, 2), 0, now);
        assert_eq!(c.verdict, Verdict::Fail);
        assert!(c.detail.contains("\"a\" 3→0, now back at 3"), "{}", c.detail);
    }

    #[test]
    fn effect_fails_when_most_fixes_changed_nothing() {
        let now: DateTime<Utc> = "2026-11-10T00:00:00Z".parse().unwrap();
        let c = effect_check(&[fix("a", 3, Some(1)), fix("b", 2, Some(2)), fix("c", 2, Some(4))], &unfixed(10, 2), 0, now);
        assert_eq!(c.verdict, Verdict::Fail);
    }
    use crate::consolidation::assay::AssayPanel;

    fn ids(prefix: &str, n: usize) -> HashSet<String> {
        (0..n).map(|i| format!("{i:04x}{prefix}0000aaaa")).collect()
    }

    #[test]
    fn delivery_counters_must_agree_across_surfaces() {
        let none = HashSet::new();
        assert_eq!(delivery_agrees_check(0, &none, &ids("d", 15)).verdict, Verdict::Fail, "ledger empty, transcripts show items");
        assert_eq!(delivery_agrees_check(12, &ids("d", 12), &ids("d", 15)).verdict, Verdict::Pass);
        assert_eq!(delivery_agrees_check(0, &none, &none).verdict, Verdict::Unknown, "nothing to compare");
    }

    #[test]
    fn real_379_fired_against_31_delivered_is_not_a_pass() {
        // 379 item-session matches over 100 items, 31 delivered, only 10 on both sides.
        let fired = ids("f", 100);
        let mut delivered = ids("x", 21);
        delivered.extend(fired.iter().take(10).cloned());
        let c = delivery_agrees_check(379, &fired, &delivered);
        assert_eq!(c.verdict, Verdict::Fail);
        assert!(c.detail.contains("379 item-session"), "detail names the unit: {}", c.detail);
    }

    #[test]
    fn fired_items_counts_pairs_and_ids_in_window_only() {
        let now: DateTime<Utc> = "2026-11-02T00:00:00Z".parse().unwrap();
        let t = now.timestamp();
        let ledger = format!(
            "{{\"id\":\"aaaaaaaa11\",\"sid\":\"s1\",\"state\":\"live\",\"ts\":{t}}}\n\
             {{\"id\":\"aaaaaaaa11\",\"sid\":\"s2\",\"state\":\"live\",\"ts\":{t}}}\n\
             {{\"id\":\"bbbbbbbb22\",\"sid\":\"s1\",\"state\":\"shadow\",\"ts\":{t}}}\n\
             {{\"id\":\"cccccccc33\",\"sid\":\"s1\",\"state\":\"live\",\"ts\":1}}\n"
        );
        let (pairs, ids) = fired_items_since(&ledger, now - Duration::days(7));
        assert_eq!(pairs, 2);
        assert_eq!(ids.len(), 1);
    }

    #[test]
    fn a_metacog_call_that_sent_nothing_fails() {
        let now: DateTime<Utc> = "2026-10-26T12:00:00Z".parse().unwrap();
        let ok = [("2026-10-25T23:00:00Z", 12u64)];
        assert_eq!(metacog_calls_check(&ok, &[], now).verdict, Verdict::Pass);
        let bad = [("2026-10-24T23:00:00Z", 0u64), ("2026-10-25T23:00:00Z", 12)];
        assert_eq!(metacog_calls_check(&bad, &[], now).verdict, Verdict::Fail);
        let old_bad = [("2026-10-10T23:00:00Z", 0u64)];
        assert_eq!(metacog_calls_check(&old_bad, &[], now).verdict, Verdict::Unknown, "outside the window");
    }

    #[test]
    fn metacog_that_stopped_calling_fails_once_three_daily_reads_pass_without_it() {
        let now: DateTime<Utc> = "2026-10-26T12:00:00Z".parse().unwrap();
        // The read that made the last call is logged a few minutes after it.
        let read = |d: i64| now - Duration::days(d) + Duration::minutes(5);
        let last_call = (now - Duration::days(3)).to_rfc3339();
        let audits = [(last_call.as_str(), 5u64)];
        assert_eq!(metacog_calls_check(&audits, &[read(3), read(2), read(1)], now).verdict, Verdict::Pass);
        let c = metacog_calls_check(&audits, &[read(3), read(2), read(1), read(0)], now);
        assert_eq!(c.verdict, Verdict::Fail);
        assert!(c.detail.contains("last 3 daily read"), "{}", c.detail);
        assert_eq!(metacog_calls_check(&[], &[read(2), read(1), read(0)], now).verdict, Verdict::Fail);
        assert_eq!(metacog_calls_check(&[], &[], now).verdict, Verdict::Unknown, "no call on file is not a pass");
    }

    #[test]
    fn every_row_says_what_its_failure_means_and_only_a_stop_is_red() {
        let source = include_str!("verify.rs").split("mod tests {").next().unwrap();
        let named: Vec<&str> = source
            .split("Check::new(")
            .skip(1)
            .filter_map(|rest| rest.trim_start().strip_prefix('"')?.split('"').next())
            .collect();
        assert!(named.len() > 15, "the scan found only {} rows", named.len());
        for row in named.into_iter().chain(["nudge-delivery", "hint-delivery", "weekly-ran", "cycle-ran", "wake-insights"]) {
            assert!(meaning(row).is_some(), "{row} has no meaning");
        }
        for chore in ["gate-replay", "class-count", "note-test", "effect"] {
            assert_ne!(meaning(chore), Some(Meaning::Stopped), "{chore}");
        }
        // A row nobody can measure has not been seen to stop.
        let now: DateTime<Utc> = "2026-12-23T00:00:00Z".parse().unwrap();
        let mut checks = vec![Check::new("cycle-ran", Verdict::Unknown, "no data")];
        let mut since = BTreeMap::from([("cycle-ran".to_string(), now - Duration::days(30))]);
        age_unknowns(&mut checks, &mut since, now);
        assert_eq!((checks[0].verdict, checks[0].meaning), (Verdict::Fail, Meaning::Chore));
    }

    #[test]
    fn a_pause_and_the_day_after_it_do_not_read_as_broken() {
        let now: DateTime<Utc> = "2026-12-22T12:00:00Z".parse().unwrap();
        let verdicts = |paused: bool, last: Option<i64>| {
            let mut checks =
                vec![Check::new("cycle-ran", Verdict::Fail, "80h ago"), Check::new("gate-replay", Verdict::Fail, "missed")];
            excuse_pause(&mut checks, paused, last.map(|h| now - Duration::hours(h)), now);
            (checks[0].verdict, checks[1].verdict)
        };
        assert_eq!(verdicts(true, Some(0)), (Verdict::Unknown, Verdict::Unknown));
        assert_eq!(verdicts(false, Some(5)), (Verdict::Unknown, Verdict::Fail), "only a late run is excused");
        assert_eq!(verdicts(false, Some(40)), (Verdict::Fail, Verdict::Fail));
        assert_eq!(verdicts(false, None), (Verdict::Fail, Verdict::Fail));
    }

    #[test]
    fn a_quiet_night_is_not_a_metacog_that_stopped() {
        let now: DateTime<Utc> = "2026-10-26T12:00:00Z".parse().unwrap();
        let day = |d: i64| now - Duration::days(d);
        let reads: Vec<DateTime<Utc>> = [3, 2, 1, 0].map(|d| day(d) + Duration::minutes(5)).to_vec();
        let last_call = day(3).to_rfc3339();
        let audits = [(last_call.as_str(), 5u64)];
        let verdict = |quiet: &[DateTime<Utc>]| metacog_calls_check(&audits, &reads_with_work(&reads, quiet), now).verdict;
        assert_eq!(verdict(&[day(2), day(1), day(0)]), Verdict::Pass);
        assert_eq!(verdict(&[]), Verdict::Fail);
        // A quiet record excuses its own night only.
        assert_eq!(verdict(&[day(3), day(5)]), Verdict::Fail);
    }

    #[test]
    fn a_fixed_metacog_bug_stops_alarming_once_good_calls_follow() {
        // The daily metacog call sent nothing on 10-23 and 10-24; the fix landed
        // and the three calls since sent units. Inside the 7-day window still.
        let now: DateTime<Utc> = "2026-10-27T08:00:00Z".parse().unwrap();
        let healed = [
            ("2026-10-23T23:02:00Z", 0u64),
            ("2026-10-24T23:01:00Z", 0),
            ("2026-10-25T23:00:00Z", 3),
            ("2026-10-26T20:28:00Z", 9),
            ("2026-10-27T06:39:00Z", 6),
        ];
        assert_eq!(metacog_calls_check(&healed, &[], now).verdict, Verdict::Pass);
        // Order of the audit files on disk must not matter.
        let shuffled = [healed[3], healed[0], healed[4], healed[2], healed[1]];
        assert_eq!(metacog_calls_check(&shuffled, &[], now).verdict, Verdict::Pass);
        // One empty call among the latest three still fails.
        let relapse = [("2026-10-25T23:00:00Z", 3u64), ("2026-10-26T20:28:00Z", 0), ("2026-10-27T06:39:00Z", 6)];
        assert_eq!(metacog_calls_check(&relapse, &[], now).verdict, Verdict::Fail);
        let just_now = [("2026-10-26T20:28:00Z", 9u64), ("2026-10-27T06:39:00Z", 0)];
        assert_eq!(metacog_calls_check(&just_now, &[], now).verdict, Verdict::Fail);
    }

    #[test]
    fn idle_cycle_fails_once_the_daemon_has_gone_two_days_without_one() {
        let now: DateTime<Utc> = "2026-11-23T06:00:00Z".parse().unwrap();
        assert_eq!(idle_cycle_check(Some(now - Duration::hours(20)), now).verdict, Verdict::Pass);
        assert_eq!(idle_cycle_check(Some(now - Duration::hours(47)), now).verdict, Verdict::Pass);
        assert_eq!(idle_cycle_check(Some(now - Duration::hours(48)), now).verdict, Verdict::Fail);
        assert_eq!(idle_cycle_check(Some(now - Duration::days(14)), now).verdict, Verdict::Fail);
        assert_eq!(idle_cycle_check(None, now).verdict, Verdict::Unknown, "never recorded is not a pass");
    }

    #[test]
    fn a_note_test_counts_its_days_and_turns_red_until_its_result_is_read() {
        let day = |n: i64| DateTime::from_timestamp(1_798_000_000 + n * 86_400, 0).unwrap();
        let set = |read: &str| format!(r#"{{"seed":"s","from":{},"until":{}{read}}}"#, day(0).timestamp(), day(14).timestamp());
        let log = "{\"shown\":true}\n{\"shown\":false}\n{\"shown\":true}\n";
        let c = note_test_check(&set(""), log, day(2)).unwrap();
        assert_eq!((c.verdict, c.detail.as_str()), (Verdict::Pass, "day 3 of 14: 2 notes shown, 1 kept back"));
        assert_eq!(note_test_check(&set(""), log, day(14)).unwrap().verdict, Verdict::Fail);
        assert!(note_test_check(&set(r#","read":"2027-01-06""#), log, day(15)).is_none());
        assert!(note_test_check("", "", day(0)).is_none(), "no test");
        let kept = format!(r#"{{"id":"a","sid":"s","state":"live","ts":{},"kept":true}}"#, day(1).timestamp());
        assert!(live_pairs(&kept, day(0), day(2)).is_empty(), "a note kept back was not delivered");
    }

    #[test]
    fn firing_scan_must_record_something_when_items_were_shown() {
        assert_eq!(firing_scan_check(40, 0).verdict, Verdict::Fail);
        assert_eq!(firing_scan_check(600, 1).verdict, Verdict::Fail, "one judged row is not a working scan");
        assert_eq!(firing_scan_check(40, 31).verdict, Verdict::Pass);
        assert_eq!(firing_scan_check(0, 0).verdict, Verdict::Unknown);
    }

    #[test]
    fn a_run_whose_modules_failed_fails_the_outcome_row() {
        let good = "{\"ts\":\"2026-11-06T23:00:00Z\",\"tokens\":47000,\"budget\":70000}\n";
        assert_eq!(extractor_outcome_check(good, None, at(1)).verdict, Verdict::Pass);
        let bad = format!("{good}{{\"ts\":\"2026-11-08T04:00:00Z\",\"tokens\":0,\"budget\":70000,\"failed\":[\"dreaming\",\"metacog\"]}}\n");
        let c = extractor_outcome_check(&bad, None, at(1));
        assert_eq!(c.verdict, Verdict::Fail);
        assert!(c.detail.contains("dreaming, metacog"), "{}", c.detail);
        assert_eq!(extractor_outcome_check("", None, at(1)).verdict, Verdict::Unknown);
    }

    fn try_of(state: &str, started: DateTime<Utc>, seconds: u64, reason: &str) -> DailyJob {
        DailyJob { name: "idream-daily".into(), state: state.into(), started: Some(started), seconds, reason: reason.into(), pid: None }
    }

    #[test]
    fn a_daily_run_stopped_at_its_limit_fails_until_a_later_run_is_logged() {
        let now: DateTime<Utc> = "2026-12-19T16:00:00Z".parse().unwrap();
        let started = now - Duration::hours(3);
        let yesterday = r#"{"ts":"2026-12-18T05:32:00Z","tokens":60709,"budget":70000}"#;
        let killed = try_of("failed", started, 3600, "stopped after its 60 min limit");
        let c = extractor_outcome_check(yesterday, Some(&killed), now);
        assert_eq!(c.verdict, Verdict::Fail);
        assert!(c.detail.contains("stopped after its 60 min limit (in the run that began 3h ago)"), "{}", c.detail);
        let by_hand = format!("{yesterday}\n{{\"ts\":\"2026-12-19T15:00:00Z\",\"tokens\":50000,\"budget\":70000}}");
        assert_eq!(extractor_outcome_check(&by_hand, Some(&killed), now).verdict, Verdict::Pass);
        let verdict_of = |job: DailyJob| extractor_outcome_check(yesterday, Some(&job), now).verdict;
        assert_eq!(verdict_of(try_of("done", started, 82, "")), Verdict::Pass);
        let running = |pid: u32| DailyJob { pid: i32::try_from(pid).ok(), ..try_of("running", started, 0, "") };
        assert_eq!(verdict_of(running(std::process::id())), Verdict::Pass, "still going, however long the pass");
        let mut gone = std::process::Command::new("true").spawn().unwrap();
        gone.wait().unwrap();
        assert_eq!(verdict_of(running(gone.id())), Verdict::Fail, "its process is gone");
    }

    #[test]
    fn a_weekly_review_that_stopped_running_fails() {
        let ran = |t| ReaderState { last_weekly: Some(t), ..Default::default() };
        assert_eq!(weekly_ran_check(Some(&ran(at(12))), None, at(20)).verdict, Verdict::Pass);
        assert_eq!(weekly_ran_check(Some(&ran(at(11))), None, at(20)).verdict, Verdict::Fail);
        let killed = try_of("failed", at(19), 5400, "stopped after its 90 min limit");
        assert_eq!(weekly_ran_check(Some(&ran(at(12))), Some(&killed), at(20)).verdict, Verdict::Fail);
        assert_eq!(weekly_ran_check(Some(&ran(at(20))), Some(&killed), at(20)).verdict, Verdict::Pass, "run again since");
        let mut failed = ran(at(19));
        failed.weekly_failure = Some(crate::reader::WeeklyFailure { at: at(20), error: "no answer".into() });
        assert_eq!(weekly_ran_check(Some(&failed), None, at(20)).verdict, Verdict::Fail);
        assert_eq!(weekly_ran_check(None, None, at(20)).verdict, Verdict::Unknown);
    }

    #[test]
    fn bare_shelves_fail_once_dreaming_has_run() {
        assert_eq!(rules_ready_check(45, 51, 300).verdict, Verdict::Pass);
        assert_eq!(rules_ready_check(0, 51, 300).verdict, Verdict::Fail);
        assert_eq!(rules_ready_check(45, 0, 300).verdict, Verdict::Fail);
        assert_eq!(rules_ready_check(0, 0, 0).verdict, Verdict::Unknown, "a new install has made none yet");
    }

    #[test]
    fn an_insight_that_made_no_rule_does_not_pass() {
        let journal: Vec<DreamEntry> = (2..=5).map(|d| entry(d, 5, 10, 9, 1, 0.5, 1.0)).collect();
        let row = |made: &[DateTime<Utc>]| {
            let mut c = Check::new("wake-insights", Verdict::Pass, "3 insight(s) promoted");
            require_rules_from_insights(&mut c, &journal, made);
            c
        };
        let in_window = journal[1].timestamp - Duration::seconds(1);
        assert_eq!(row(&[in_window]).verdict, Verdict::Pass);
        assert_eq!(row(&[journal[0].timestamp]).verdict, Verdict::Fail, "a rule from an older cycle");
        assert!(row(&[]).detail.contains("0 became rule"));
    }

    #[test]
    fn cycles_that_only_repeat_live_rules_are_not_stuck() {
        let journal: Vec<DreamEntry> = (2..=5).map(|d| entry(d, 5, 10, 9, 0, 0.5, 1.0)).collect();
        let row = |repeats: &[DateTime<Utc>]| {
            let mut c = Check::new("wake-insights", Verdict::Fail, "0 insight(s) promoted");
            count_repeats_as_working(&mut c, &journal, repeats);
            c.verdict
        };
        assert_eq!(row(&[]), Verdict::Fail);
        assert_eq!(row(&[journal[3].timestamp]), Verdict::Pass);
        assert_eq!(row(&[journal[0].timestamp]), Verdict::Fail, "a repeat from an older cycle");
    }

    #[test]
    fn a_quiet_day_whose_daily_run_happened_is_not_a_missed_cycle() {
        let now: DateTime<Utc> = "2026-10-26T12:00:00Z".parse().unwrap();
        let ledger = "{\"ts\":\"2026-10-25T23:00:00Z\",\"tokens\":0,\"budget\":10000}\n";
        let c = extractor_ran_check(ledger, now).unwrap();
        assert_eq!((c.row, c.verdict), ("cycle-ran", Verdict::Pass));
        let stale = "{\"ts\":\"2026-10-23T23:00:00Z\",\"tokens\":0,\"budget\":10000}\n";
        assert_eq!(extractor_ran_check(stale, now).unwrap().verdict, Verdict::Fail);
    }

    #[test]
    fn queue_row_reads_the_live_backlog() {
        let c = queue_check(9, Some(67.0));
        assert_eq!((c.row, c.verdict), ("ingest-queue", Verdict::Fail));
        assert!(c.detail.contains("9 item(s)"));
        assert_eq!(queue_check(0, None).verdict, Verdict::Pass);
    }

    #[test]
    fn budget_row_judges_the_newest_extractor_run_across_all_modules() {
        let ledger = "{\"ts\":\"2026-10-24T23:00:00Z\",\"tokens\":9000,\"budget\":10000}\n\
                      {\"ts\":\"2026-10-25T23:00:00Z\",\"tokens\":12000,\"budget\":10000}\n";
        let c = extractor_budget_check(ledger).unwrap();
        assert_eq!(c.row, "cycle-budget");
        assert_eq!(c.verdict, Verdict::Fail, "newest run spent 1.2x");
        assert!(c.detail.contains("12000"));
        assert!(extractor_budget_check("").is_none(), "no ledger falls back to the journal row");
    }

    fn entry(day: u32, sessions: u64, patterns: u64, assoc: u64, insights: u64, ratio: f64, queue_h: f64) -> DreamEntry {
        DreamEntry {
            id: format!("e{day}"),
            timestamp: format!("2026-10-{day:02}T23:00:00Z").parse().unwrap(),
            phase: "all".into(),
            sessions_analyzed: sessions,
            patterns_extracted: patterns,
            associations_found: assoc,
            insights_promoted: insights,
            tokens_used: (ratio * 25_000.0) as u64,
            cycle_id: String::new(),
            assay: Some(AssayPanel {
                dup_rate: 0.1,
                provenance_complete: 1.0,
                budget_ratio: ratio,
                queue_depth: 3,
                queue_oldest_hours: queue_h,
                reactivated_patterns: 0,
                patterns_total: 100,
            }),
        }
    }

    fn at(day: u32) -> DateTime<Utc> {
        format!("2026-10-{day:02}T23:59:59Z").parse().unwrap()
    }

    fn verdict(checks: &[Check], row: &str) -> Verdict {
        checks.iter().find(|c| c.row == row).unwrap().verdict
    }

    /// The real shape of the regression: patterns kept flowing (so a
    /// "produced anything" check stayed green) while REM and Wake stopped.
    fn regression_journal() -> Vec<DreamEntry> {
        vec![
            entry(3, 5, 10, 11, 8, 0.6, 2.0),
            entry(4, 5, 10, 9, 9, 0.5, 2.0),
            entry(5, 5, 10, 12, 7, 0.4, 2.0),
            entry(6, 6, 12, 0, 0, 2.5, 30.0),
            entry(7, 6, 12, 0, 0, 2.5, 60.0),
            entry(8, 6, 12, 0, 0, 2.5, 82.0),
        ]
    }

    #[test]
    fn healthy_cycles_pass_every_journal_row() {
        let c = journal_checks(&regression_journal(), at(5));
        assert!(c.iter().all(|c| c.verdict == Verdict::Pass), "{c:?}");
    }

    #[test]
    fn budget_overrun_fails_on_the_first_bad_day() {
        let c = journal_checks(&regression_journal(), at(6));
        assert_eq!(verdict(&c, "cycle-budget"), Verdict::Fail);
        // One quiet cycle inside a productive window is not yet a failure.
        assert_eq!(verdict(&c, "rem-associations"), Verdict::Pass);
        assert_eq!(verdict(&c, "sws-patterns"), Verdict::Pass);
    }

    #[test]
    fn three_silent_cycles_fail_rem_and_wake_while_sws_stays_green() {
        let c = journal_checks(&regression_journal(), at(8));
        assert_eq!(verdict(&c, "rem-associations"), Verdict::Fail);
        assert_eq!(verdict(&c, "wake-insights"), Verdict::Fail);
        assert_eq!(verdict(&c, "ingest-queue"), Verdict::Fail);
        assert_eq!(verdict(&c, "sws-patterns"), Verdict::Pass);
    }

    #[test]
    fn a_stale_journal_fails_cycle_ran() {
        let c = journal_checks(&regression_journal(), at(12));
        assert_eq!(verdict(&c, "cycle-ran"), Verdict::Fail);
    }

    #[test]
    fn entries_after_as_of_are_ignored() {
        // At day 5 the bad cycles have not happened yet.
        let c = journal_checks(&regression_journal(), at(5));
        assert_eq!(verdict(&c, "cycle-budget"), Verdict::Pass);
    }

    #[test]
    fn one_quiet_sws_night_is_not_a_failure_but_three_are() {
        let mut j = regression_journal();
        j.push(entry(9, 4, 0, 0, 0, 0.5, 1.0));
        assert_eq!(verdict(&journal_checks(&j, at(9)), "sws-patterns"), Verdict::Pass);
        j.push(entry(10, 4, 0, 0, 0, 0.5, 1.0));
        j.push(entry(11, 4, 0, 0, 0, 0.5, 1.0));
        assert_eq!(verdict(&journal_checks(&j, at(11)), "sws-patterns"), Verdict::Fail);
    }

    #[test]
    fn history_covers_gap_days_and_reds_from_the_regression() {
        let mut j = regression_journal();
        j.retain(|e| e.timestamp.format("%d").to_string() != "04");
        j.push(entry(12, 6, 12, 0, 0, 2.5, 90.0));
        let h = history_of(&j, at(14));
        let on = |d: u32| &h.iter().find(|(day, _)| day.format("%d").to_string() == format!("{d:02}")).unwrap().1;
        assert!(on(4).is_empty(), "a one-day gap is inside the 36h limit");
        assert!(on(5).is_empty());
        assert!(on(6).contains(&"cycle-budget"));
        assert!(on(8).contains(&"rem-associations"));
        assert!(on(10).contains(&"cycle-ran"), "two empty days fail cycle-ran");
        assert!(on(14).contains(&"cycle-ran"), "days after the last cycle are replayed too");
        assert_eq!(h.len(), 12, "every calendar day from the 3rd through today, the 14th");
    }

    /// The widget decodes this document: row, lowercase verdict and detail
    /// on every check, plus as_of.
    #[test]
    fn json_report_carries_the_fields_the_widget_reads() {
        let r = Report { as_of: at(5), paused: None, checks: vec![Check::new("hint-delivery", Verdict::Fail, "0 of 17")] };
        let v = serde_json::to_value(&r).unwrap();
        assert!(v["as_of"].is_string());
        assert_eq!(v["checks"][0]["row"], "hint-delivery");
        assert_eq!(v["checks"][0]["verdict"], "fail");
        assert_eq!(v["checks"][0]["detail"], "0 of 17");
    }

    #[test]
    fn a_failing_row_fails_the_report_and_unknown_does_not() {
        let row = |v| Check::new("x", v, "");
        let report = |vs: Vec<Verdict>| Report { as_of: at(5), paused: None, checks: vs.into_iter().map(row).collect() };
        assert!(report(vec![Verdict::Pass, Verdict::Unknown]).ok());
        assert!(!report(vec![Verdict::Pass, Verdict::Fail]).ok());
        assert!(!report(vec![Verdict::Unknown, Verdict::Fail]).ok());
    }

    #[test]
    fn a_row_unmeasured_for_too_long_fails() {
        let day = |n: i64| "2026-11-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap() + Duration::days(n);
        let rows = || vec![Check::new("effect", Verdict::Unknown, "no fix to judge"), Check::new("cycle-ran", Verdict::Pass, "ok")];
        let mut since = BTreeMap::new();

        let mut c = rows();
        age_unknowns(&mut c, &mut since, day(0));
        assert_eq!(c[0].verdict, Verdict::Unknown, "the first unmeasured day starts the clock");
        assert_eq!(since.get("effect"), Some(&day(0)));

        let mut c = rows();
        age_unknowns(&mut c, &mut since, day(UNKNOWN_LIMIT_DAYS));
        assert_eq!(c[0].verdict, Verdict::Unknown, "at the limit it is still only unmeasured");

        let mut c = rows();
        age_unknowns(&mut c, &mut since, day(UNKNOWN_LIMIT_DAYS + 1));
        assert_eq!(c[0].verdict, Verdict::Fail);
        assert!(c[0].detail.contains("no fix to judge; not measurable for 15 days"), "{}", c[0].detail);
        assert_eq!(c[1].verdict, Verdict::Pass);

        // Measured once, the clock starts over.
        let mut measured = vec![Check::new("effect", Verdict::Pass, "ok")];
        age_unknowns(&mut measured, &mut since, day(20));
        assert!(since.is_empty());
        let mut c = rows();
        age_unknowns(&mut c, &mut since, day(21));
        assert_eq!(c[0].verdict, Verdict::Unknown);
    }

    #[test]
    fn empty_or_short_journal_is_unknown_not_pass() {
        let c = journal_checks(&[], at(5));
        assert!(c.iter().all(|c| c.verdict == Verdict::Unknown));
        let one = vec![entry(5, 1, 1, 0, 0, 0.5, 1.0)];
        let c = journal_checks(&one, at(5));
        assert_eq!(verdict(&c, "rem-associations"), Verdict::Unknown);
    }

    #[test]
    fn missing_assay_is_unknown() {
        let mut e = entry(5, 1, 1, 1, 1, 0.5, 1.0);
        e.assay = None;
        let c = journal_checks(&[e], at(5));
        assert_eq!(verdict(&c, "cycle-budget"), Verdict::Unknown);
        assert_eq!(verdict(&c, "ingest-queue"), Verdict::Unknown);
    }

    fn item(id: &str, form: &str, state: &str) -> Intervention {
        serde_json::from_value(serde_json::json!({
            "id": id, "form": form, "state": state, "slug": "s", "body": "b",
            "source": "atone-precheck", "trigger": {}, "created": "2026-10-01T00:00:00Z"
        }))
        .unwrap()
    }

    #[test]
    fn delivery_fails_when_no_live_hint_reached_a_session() {
        let items = vec![item("aaaaaaaa11", "nudge", "live"), item("bbbbbbbb22", "hint", "live")];
        let delivered: HashSet<String> = ["aaaaaaaa".to_string()].into();
        let c = delivery_checks(&items, Some(&delivered));
        assert_eq!(verdict(&c, "nudge-delivery"), Verdict::Pass);
        assert_eq!(verdict(&c, "hint-delivery"), Verdict::Fail);
        let c = delivery_checks(&items, None);
        assert_eq!(verdict(&c, "hint-delivery"), Verdict::Unknown, "unreadable transcripts are not a failure");
    }

    #[test]
    fn delivery_ignores_non_live_items() {
        let items = vec![item("cccccccc33", "hint", "shadow")];
        let delivered: HashSet<String> = ["cccccccc".to_string()].into();
        let c = delivery_checks(&items, Some(&delivered));
        assert_eq!(verdict(&c, "hint-delivery"), Verdict::Unknown);
    }

    const NEW: &str = r#""timestamp":"2026-10-08T10:00:00Z""#;

    #[test]
    fn only_attachment_records_count_as_delivery() {
        let since = at(1);
        let mut found = HashSet::new();
        let line = |body: &str| format!(r#"{{{NEW},{body}}}"#).into_bytes();
        collect_tags(&line(r#""type":"assistant","text":"see [i-dream:deadbeef] here""#), since, &mut found);
        assert!(found.is_empty(), "a quoted tag is not a delivery");
        collect_tags(&line(r#""type":"attachment","x":"[i-dream:deadbeef] b [i-dream:0123abcd] b""#), since, &mut found);
        assert_eq!(found.len(), 2);
        collect_tags(&line(r#""type":"attachment","x":"[i-dream:nothex!!] [i-dream:abc]""#), since, &mut found);
        assert_eq!(found.len(), 2, "malformed tags are skipped");
    }

    #[test]
    fn an_old_record_in_a_fresh_file_is_not_a_recent_delivery() {
        let mut found = HashSet::new();
        let old = br#"{"timestamp":"2026-09-01T10:00:00Z","type":"attachment","x":"[i-dream:deadbeef]"}"#;
        collect_tags(old, at(1), &mut found);
        assert!(found.is_empty());
        let undated = br#"{"type":"attachment","x":"[i-dream:deadbeef]"}"#;
        collect_tags(undated, at(1), &mut found);
        assert!(found.is_empty(), "a record with no time cannot prove a recent delivery");
    }

    #[test]
    fn scan_reads_subagent_transcripts_and_reports_a_missing_folder() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("proj/sess/subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let rec = format!(r#"{{"timestamp":"{}","type":"attachment","x":"[i-dream:feedf00d]"}}"#, Utc::now().to_rfc3339());
        std::fs::write(sub.join("agent-1.jsonl"), rec).unwrap();
        let found = scan_delivered(dir.path(), Utc::now()).unwrap();
        assert!(found.contains("feedf00d"), "{found:?}");
        assert!(scan_delivered(&dir.path().join("absent"), Utc::now()).is_none());
        let away = tempfile::tempdir().unwrap();
        assert!(scan_delivered(away.path(), Utc::now()).is_none(), "a week with no session is not a failed delivery");
    }

    /// A home whose daemon state is the daemon's own `DaemonState`, written the
    /// way the daemon writes it, so a renamed field breaks these tests.
    fn home_with_last_cycle(last: Option<DateTime<Utc>>) -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        let d = home.path().join(".claude/subconscious");
        std::fs::create_dir_all(&d).unwrap();
        let state = crate::daemon::DaemonState { last_consolidation: last, total_cycles: 1902, ..Default::default() };
        std::fs::write(d.join("state.json"), serde_json::to_string_pretty(&state).unwrap()).unwrap();
        home
    }

    #[test]
    fn the_idle_cycle_row_reads_the_age_from_the_daemons_state_file() {
        let now = at(20);
        let fresh = home_with_last_cycle(Some(now - Duration::hours(5)));
        let r = gather(fresh.path(), now).unwrap();
        assert_eq!(verdict(&r.checks, "idle-cycle"), Verdict::Pass);
        let detail = &r.checks.iter().find(|c| c.row == "idle-cycle").unwrap().detail;
        assert!(detail.contains("5h ago"), "{detail}");

        // The 14-day stall: the daemon was alive and every other row green.
        let stale = home_with_last_cycle(Some(now - Duration::days(14)));
        let r = gather(stale.path(), now).unwrap();
        assert_eq!(verdict(&r.checks, "idle-cycle"), Verdict::Fail);
        assert!(!r.ok(), "a stale idle cycle must fail the whole report");
        let detail = &r.checks.iter().find(|c| c.row == "idle-cycle").unwrap().detail;
        assert!(detail.contains("336h ago"), "{detail}");
    }

    #[test]
    fn an_unrecorded_idle_cycle_is_unknown_not_a_pass() {
        let now = at(20);
        let never = home_with_last_cycle(None);
        assert_eq!(verdict(&gather(never.path(), now).unwrap().checks, "idle-cycle"), Verdict::Unknown);
        let no_file = tempfile::tempdir().unwrap();
        assert_eq!(verdict(&gather(no_file.path(), now).unwrap().checks, "idle-cycle"), Verdict::Unknown);
    }

    #[test]
    fn a_broken_interventions_file_leaves_the_other_rows_standing() {
        let home = tempfile::tempdir().unwrap();
        let d = home.path().join(".claude/i-dream");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("interventions.json"), "{broken").unwrap();
        let r = gather(home.path(), at(5)).unwrap();
        assert_eq!(verdict(&r.checks, "hint-delivery"), Verdict::Unknown);
        assert!(r.checks.iter().any(|c| c.row == "cycle-ran"), "journal rows still reported");
    }

    #[test]
    fn reader_page_waiting_too_long_fails() {
        let mut s = ReaderState::default();
        assert_eq!(reader_check(Some(&s), at(20)).verdict, Verdict::Pass);
        // 2026w42 starts Monday 2026-10-12.
        s.pending_pages = vec!["idream-reader-2026w42".into()];
        s.last_weekly = Some(at(13));
        assert_eq!(reader_check(Some(&s), at(19)).verdict, Verdict::Pass);
        assert_eq!(reader_check(Some(&s), at(21)).verdict, Verdict::Fail);
        assert_eq!(reader_check(None, at(21)).verdict, Verdict::Unknown);
    }

    #[test]
    fn a_later_weekly_run_does_not_make_an_old_page_young() {
        let s = ReaderState {
            pending_pages: vec!["idream-reader-2026w41".into(), "idream-reader-2026w43".into()],
            last_weekly: Some(at(20)),
            ..Default::default()
        };
        assert_eq!(reader_check(Some(&s), at(21)).verdict, Verdict::Fail, "w41 began 2026-10-05");
    }
}
