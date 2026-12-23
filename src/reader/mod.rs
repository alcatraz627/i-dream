//! The reader: what repeats across every local signal, and where it should land.
//!
//! Daily, a deterministic recon reads every stream, joins it, and records the
//! clusters without a model; the daily job then runs the paid extractors.
//! Weekly, the strongest clusters are named by
//! one bounded model call and landed on a decision page the owner answers;
//! accepted items go to the backlog. Design: docs/32.

pub mod check;
pub mod effect;
pub mod evidence;
pub mod gate;
pub mod join;
pub mod land;
pub mod name;
pub mod recheck;
pub mod triage;

use crate::store::Store;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use evidence::{Evidence, StreamRead};
use join::Cluster;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The reader's home: `~/.claude/i-dream/reader/`.
pub fn reader_dir() -> Result<PathBuf> {
    let home = dirs::home_dir().context("cannot resolve home dir")?;
    let dir = home.join(".claude/i-dream/reader");
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    Ok(dir)
}

/// What the reader remembers between runs. Its mtime is the read receipt the
/// external-domain lanes age their consumer by.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReaderState {
    pub last_recon: Option<DateTime<Utc>>,
    pub last_weekly: Option<DateTime<Utc>>,
    /// Set when a weekly run was refused by the usage gate; daily recons retry
    /// it until it lands or 48 hours pass.
    #[serde(default)]
    pub weekly_pending_since: Option<DateTime<Utc>>,
    /// Decision pages handed to the owner and not yet answered.
    #[serde(default)]
    pub pending_pages: Vec<String>,
    /// The last weekly run that failed, kept until a later run succeeds so the
    /// widget can say the review is broken instead of showing nothing.
    #[serde(default)]
    pub weekly_failure: Option<WeeklyFailure>,
    /// A nightly extractor run still owed another try. Absent when the last
    /// run finished, or after it was given up on.
    #[serde(default)]
    pub extractors_retry: Option<ExtractorRetry>,
    /// Per-domain read summary from the last recon.
    #[serde(default)]
    pub streams: Vec<StreamRead>,
}

impl ReaderState {
    pub fn load() -> ReaderState {
        reader_dir()
            .ok()
            .and_then(|d| std::fs::read_to_string(d.join("state.json")).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let path = reader_dir()?.join("state.json");
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }
}

/// A weekly run that ended in an error: when, and the error's text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeeklyFailure {
    pub at: DateTime<Utc>,
    pub error: String,
}

/// A nightly run waiting for another try: since when, why, and how soon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractorRetry {
    pub since: DateTime<Utc>,
    pub not_before: DateTime<Utc>,
    pub failures: u32,
    pub reason: String,
}

/// What the nightly job's extractor step did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractorOutcome {
    Ran(crate::daemon::ExtractorRun),
    Held(String),
}

/// Failed retries allowed before waiting for the next scheduled night.
const EXTRACTOR_MAX_FAILURES: u32 = 3;
/// Wait after a failed run, so a real outage is not retried every few minutes.
const EXTRACTOR_RETRY_BACKOFF_MINUTES: i64 = 60;
/// A retry older than this gives way to the next scheduled night.
const EXTRACTOR_RETRY_WINDOW_HOURS: i64 = 24;

/// The retry record after this run: cleared on success, kept while the run is
/// held, and given up on after repeated failures or a full day.
pub fn next_extractor_retry(
    previous: Option<ExtractorRetry>,
    outcome: &ExtractorOutcome,
    now: DateTime<Utc>,
) -> Option<ExtractorRetry> {
    let previous = previous.filter(|p| now - p.since < chrono::Duration::hours(EXTRACTOR_RETRY_WINDOW_HOURS));
    let since = previous.as_ref().map_or(now, |p| p.since);
    let earlier_failures = previous.as_ref().map_or(0, |p| p.failures);
    match outcome {
        ExtractorOutcome::Ran(run) if run.failed.is_empty() => None,
        ExtractorOutcome::Ran(run) => {
            let failures = earlier_failures + 1;
            (failures < EXTRACTOR_MAX_FAILURES).then(|| ExtractorRetry {
                since,
                not_before: now + chrono::Duration::minutes(EXTRACTOR_RETRY_BACKOFF_MINUTES),
                failures,
                reason: format!("failed: {}", run.failed.join(", ")),
            })
        }
        ExtractorOutcome::Held(reason) => {
            Some(ExtractorRetry { since, not_before: now, failures: earlier_failures, reason: reason.clone() })
        }
    }
}

/// One recon: the evidence read and the clusters it joined to.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recon {
    pub at: DateTime<Utc>,
    pub since: DateTime<Utc>,
    pub streams: Vec<StreamRead>,
    pub evidence_count: usize,
    pub clusters: Vec<Cluster>,
}

/// Read every stream since `since` and join it. Pure apart from the reads.
pub fn recon_at(store: &Store, now: DateTime<Utc>, since: DateTime<Utc>) -> (Recon, Vec<Evidence>) {
    let (rows, streams) = evidence::load_all(store, since);
    let clusters = join::join(&rows, now);
    (
        Recon {
            at: now,
            since,
            streams,
            evidence_count: rows.len(),
            clusters,
        },
        rows,
    )
}

/// Write a recon to `reader/daily/<date>.json` and its evidence beside it, and
/// record the read in the state file.
pub fn persist_recon(recon: &Recon, rows: &[Evidence]) -> Result<PathBuf> {
    let dir = reader_dir()?.join("daily");
    std::fs::create_dir_all(&dir)?;
    let day = recon.at.format("%Y-%m-%d").to_string();
    let path = dir.join(format!("{day}.json"));
    std::fs::write(&path, serde_json::to_string_pretty(recon)?)?;
    let ev_path = dir.join(format!("{day}.evidence.jsonl"));
    let body: String = rows
        .iter()
        .filter_map(|e| serde_json::to_string(e).ok())
        .map(|l| l + "\n")
        .collect();
    std::fs::write(&ev_path, body)?;
    let mut state = ReaderState::load();
    state.last_recon = Some(recon.at);
    state.streams = recon.streams.clone();
    state.save()?;
    Ok(path)
}

/// The newest persisted recon, if any.
pub fn latest_recon() -> Option<Recon> {
    let dir = reader_dir().ok()?.join("daily");
    let mut days: Vec<PathBuf> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().and_then(|x| x.to_str()) == Some("json")
                && !p.to_string_lossy().ends_with(".evidence.json")
        })
        .collect();
    days.sort();
    let body = std::fs::read_to_string(days.last()?).ok()?;
    serde_json::from_str(&body).ok()
}

/// What one weekly run produced, persisted under `reader/runs/<week>/`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WeeklyRun {
    pub week: String,
    pub at: Option<DateTime<Utc>>,
    /// The clusters sent to the model, strongest first.
    pub forwarded: Vec<Cluster>,
    pub named: name::Validated,
    /// What landed on the page (at most seven, noise excluded).
    pub items: Vec<name::Named>,
    /// The gate changes shown on the page after the findings, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gates: Vec<String>,
    #[serde(default)]
    pub page_slug: Option<String>,
    #[serde(default)]
    pub page_url: Option<String>,
    #[serde(default)]
    pub tokens: u64,
    /// The usage gate's reason when the run stood down.
    #[serde(default)]
    pub held_by_gate: Option<String>,
    /// Why the run did nothing because this week already has a page.
    #[serde(default)]
    pub skipped: Option<String>,
    /// What applying the owner's answers did, once they answered.
    #[serde(default)]
    pub landed: Vec<land::Landed>,
    /// The start of the window the run read.
    #[serde(default)]
    pub since: Option<DateTime<Utc>>,
    /// Recorded mistakes in the window, all problems included.
    #[serde(default)]
    pub atone_total: usize,
    /// What each hook did in the 14 days before the run, as sent to the model.
    #[serde(default)]
    pub hook_actions: Vec<(String, std::collections::BTreeMap<String, usize>)>,
    /// Open items on the gcc backlog when the page was built.
    #[serde(default)]
    pub backlog_open: Option<usize>,
    /// Why the page's account of each check was not compared with the
    /// check's source, when it was not. The page says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources_unchecked: Option<String>,
    /// The backlog cleanup cards the page carried, kept so the owner's
    /// answer maps back to the proposals they were about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triage: Vec<triage::TriageRow>,
    /// Triage candidates that did not fit on the page.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub triage_hidden: usize,
    /// The re-check cards for recently closed backlog items the page carried.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recheck: Vec<recheck::RecheckRow>,
    /// Owed re-checks that did not fit on the page.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub recheck_hidden: usize,
}

/// Whether the week earns a page. Findings and gate changes always do. Backlog
/// cleanup cards ride on a page that exists and never earn one. Re-check cards
/// do earn one, because each closed item is owed exactly two pages and a week
/// with nothing else would otherwise let that lapse unseen.
fn earns_page(items: usize, gates: usize, recheck: usize) -> bool {
    items > 0 || gates > 0 || recheck > 0
}

/// What a finished weekly run came to, for the schedule that started it.
#[derive(Debug, PartialEq, Eq)]
pub enum WeekOutcome {
    Page,
    /// Nothing this week needed the owner.
    Quiet,
    /// There were problems to show and not one of the model's answers held up.
    Unnamed(usize),
}

impl WeeklyRun {
    pub fn outcome(&self) -> WeekOutcome {
        if self.page_url.is_some() {
            WeekOutcome::Page
        } else if !self.forwarded.is_empty() && self.named.items.is_empty() {
            WeekOutcome::Unnamed(self.forwarded.len())
        } else {
            WeekOutcome::Quiet
        }
    }
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

fn run_dir(week: &str) -> Result<PathBuf> {
    let dir = reader_dir()?.join("runs").join(week);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// What a week's review has cost so far. A forced rerun replaces the week's
/// record, so it carries forward what the week had already spent.
fn week_tokens(this_run: u64, force: bool, already_spent: Option<u64>) -> u64 {
    this_run + if force { already_spent.unwrap_or(0) } else { 0 }
}

fn save_run(run: &WeeklyRun) -> Result<PathBuf> {
    let path = run_dir(&run.week)?.join("run.json");
    std::fs::write(&path, serde_json::to_string_pretty(run)?)?;
    Ok(path)
}

/// A weekly run by its ISO week, if it exists.
pub fn load_run(week: &str) -> Option<WeeklyRun> {
    let path = reader_dir().ok()?.join("runs").join(week).join("run.json");
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Every weekly run, newest first.
pub fn all_runs() -> Vec<WeeklyRun> {
    let Ok(dir) = reader_dir().map(|d| d.join("runs")) else {
        return vec![];
    };
    let mut weeks: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)).collect())
        .unwrap_or_default();
    weeks.sort();
    weeks.reverse();
    weeks.iter().filter_map(|w| load_run(w)).collect()
}

/// The process the weekly run follows; written on first use so the owner
/// and later runs can amend it.
fn load_process() -> Result<String> {
    let path = reader_dir()?.join("PROCESS.md");
    if !path.exists() {
        std::fs::write(&path, name::DEFAULT_PROCESS)?;
    }
    Ok(std::fs::read_to_string(path)?)
}

fn amend_process(week: &str, note: &str) -> Result<()> {
    let path = reader_dir()?.join("PROCESS.md");
    let mut body = std::fs::read_to_string(&path).unwrap_or_else(|_| name::DEFAULT_PROCESS.to_string());
    body.push_str(&format!("- {week} ({}): {}\n", Utc::now().format("%Y-%m-%d"), note.trim()));
    std::fs::write(path, body)?;
    Ok(())
}

/// What each hook did over the window, from ~/.claude/hooks/warn-events.jsonl:
/// per hook id, how many fires were real blocks, dry-run blocks, soft notes,
/// nudges or muted. Busiest hooks first.
fn hook_actions(since: DateTime<Utc>) -> Vec<(String, std::collections::BTreeMap<String, usize>)> {
    let Some(body) = dirs::home_dir().and_then(|h| std::fs::read_to_string(h.join(".claude/hooks/warn-events.jsonl")).ok())
    else {
        return vec![];
    };
    let mut by: std::collections::HashMap<String, std::collections::BTreeMap<String, usize>> = Default::default();
    for line in body.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let s = |k: &str| v.get(k).and_then(|x| x.as_str());
        if s("kind") != Some("warn") {
            continue;
        }
        let (Some(hook), Some(ts)) = (s("hook_id"), s("ts").and_then(|t| t.parse::<DateTime<Utc>>().ok())) else { continue };
        if ts < since {
            continue;
        }
        *by.entry(hook.to_string()).or_default().entry(s("action").unwrap_or("unlabelled").to_string()).or_insert(0) += 1;
    }
    let mut out: Vec<_> = by.into_iter().collect();
    out.sort_by_key(|(h, m)| (std::cmp::Reverse(m.values().sum::<usize>()), h.clone()));
    out
}

/// Hook scripts registered in the owner's ~/.claude/settings.json.
fn registered_hooks() -> std::collections::HashSet<String> {
    dirs::home_dir()
        .and_then(|h| std::fs::read_to_string(h.join(".claude/settings.json")).ok())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .map(|v| name::hook_scripts(&v))
        .unwrap_or_default()
}

/// Write a run file, saying which one when it fails.
fn write(path: &Path, body: impl AsRef<[u8]>) -> Result<()> {
    std::fs::write(path, body).with_context(|| format!("write {}", path.display()))
}

/// The clusters this week's last paid naming call answered, if any.
fn answered_clusters(week: &str) -> Option<Vec<Cluster>> {
    let body = std::fs::read_to_string(reader_dir().ok()?.join("runs").join(week).join("answered-clusters.json")).ok()?;
    serde_json::from_str(&body).ok()
}

/// The saved answer for these clusters, if an earlier run of the week got
/// one. A run that fails after the model call can then be rerun for free.
/// Keyed on the batch rather than the whole prompt, because the prompt's
/// hook counts move every time a hook fires.
fn saved_answer(dir: &Path, batch: &str) -> Option<String> {
    let same_batch = std::fs::read_to_string(dir.join("answered-batch.md")).ok()? == batch;
    let answer = std::fs::read_to_string(dir.join("response.txt")).ok()?;
    (same_batch && name::parse_answer(&answer).is_ok()).then_some(answer)
}

/// Compare what the page says about each check with the check's source and
/// fold in the corrections. A failure here never sinks the run: the page goes
/// out as named, and says it was not checked and why.
async fn check_against_sources(
    run: &mut WeeklyRun,
    client: &crate::api::ClaudeClient,
    config: &crate::config::Config,
    process: &str,
    dir: &Path,
) {
    let hooks_dir = crate::config::expand_tilde(Path::new("~/.claude/scripts/hooks"));
    let Some(prompt) = check::prompt(&run.items, &hooks_dir) else {
        return;
    };
    let saved = std::fs::read_to_string(dir.join("check-prompt.txt"))
        .ok()
        .filter(|p| p == &prompt)
        .and_then(|_| std::fs::read_to_string(dir.join("check-response.txt")).ok());
    let answer = match saved {
        Some(a) => {
            tracing::info!("reader: reusing the saved source check in {}", dir.display());
            a
        }
        None => match client.analyze(process, &prompt, &config.budget.model, 8192, 0.2).await {
            Ok(resp) => {
                run.tokens += resp.tokens_used;
                let _ = std::fs::write(dir.join("check-response.txt"), &resp.content);
                let _ = std::fs::write(dir.join("check-prompt.txt"), &prompt);
                resp.content
            }
            Err(e) => {
                tracing::warn!("reader: source check call failed: {e:#}");
                run.sources_unchecked = Some(format!("the check call failed ({e})"));
                return;
            }
        },
    };
    let headers = check::headers(&run.items, &hooks_dir);
    match check::apply(&mut run.items, &answer, &headers) {
        Ok(notes) => {
            drop_unknown_hooks_in(&mut run.items, &run.hook_actions);
            run.named.rejected.extend(notes);
        }
        Err(e) => {
            tracing::warn!("reader: source check answer unreadable: {e}; saved at {}", dir.join("check-response.txt").display());
            run.sources_unchecked = Some("the check's answer could not be read".into());
        }
    }
}

/// Checks that cost nothing, run before the briefs and the model call so a
/// broken setup fails in seconds rather than after the paid steps.
fn preflight(dry_run: bool) -> Result<()> {
    load_process().context("read the reader's PROCESS.md")?;
    if dry_run {
        return Ok(());
    }
    page_ready(&land::page_script(), "127.0.0.1:5106".parse()?, std::time::Duration::from_secs(5))
}

/// Whether a page can be published: the script exists and the server answers.
fn page_ready(script: &Path, addr: std::net::SocketAddr, retry_wait: std::time::Duration) -> Result<()> {
    anyhow::ensure!(script.exists(), "the decision-page script is missing at {}", script.display());
    // The page server restarts often, so give it a few seconds to come back.
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(retry_wait);
        }
        if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(2)).is_ok() {
            return Ok(());
        }
    }
    anyhow::bail!("the decision-page server is not answering\nstart it on :5106 and rerun")
}

/// The answer's shape and the voice rules for the owner-facing fields. Code
/// owns this so an amended PROCESS.md on disk cannot carry a stale schema.
pub const ANSWER_SCHEMA: &str = r#"## Who reads this
The owner reads this page as the person Claude worked for, not as an engineer of the
gcc. Write every owner-facing field (title, happened[].what, why_repeats, fix,
guard.plain, guard.gap, summary) as plain sentences about what Claude did to them.
Never put an evidence id, cluster id, hook id, script or file name, slug, or the
words "gcc", "backlog", "atone", "gate" or "cluster" in those fields. Counts are added
by the page; do not write numbers in guard.gap.

`happened` lists the times it happened, one per cited evidence row, each a sentence
about what Claude did. The page adds the date and project from the evidence row.
`guard.hook_id` is a hook id from the 14-day list above, or null when nothing tries
to stop it; `guard.verdict` is yes, partly or no.

## Merge
If two clusters are the same problem seen two ways, name it once and list the other
cluster ids in "merged". A cluster is named or merged, never both.

## Answer with JSON only
{"summary": "…",
 "items": [{"cluster": "c-…", "merged": ["c-…"], "kind": "repeat",
   "title": "Said it works without checking where you would see it",
   "happened": [{"evidence_id": "atone:…", "what": "told you the deploy script was simplest and certain; it had never been run, and it failed when you ran it."}],
   "why_repeats": "…", "fix": "…",
   "guard": {"hook_id": "declared-ready", "plain": "A check on \"done\" and \"works\" claims", "verdict": "partly", "gap": "\"proven on the Pi\" and \"green on the laptop\" get through"},
   "why": "…", "evidence_ids": ["atone:…"],
   "proposal": {"target": "…", "change": "…"}}],
 "process_note": null}
"#;

/// Forget a guard's hook id when no hook by that id acted in the window, so
/// the page never quotes counts for a hook the model made up. The guard's
/// plain name and verdict stay.
pub fn drop_unknown_hooks(v: &mut name::Validated, actions: &[(String, std::collections::BTreeMap<String, usize>)]) {
    drop_unknown_hooks_in(&mut v.items, actions);
}

fn drop_unknown_hooks_in(items: &mut [name::Named], actions: &[(String, std::collections::BTreeMap<String, usize>)]) {
    for item in items {
        if let Some(g) = &mut item.guard
            && let Some(h) = &g.hook_id
            && !actions.iter().any(|(id, _)| id == h)
        {
            g.hook_id = None;
        }
    }
}

/// Recorded mistakes (atone rows) whose time falls in `[since, at]`.
pub fn count_atone(rows: &[Evidence], since: DateTime<Utc>, at: DateTime<Utc>) -> usize {
    let ids: std::collections::HashSet<&str> = rows
        .iter()
        .filter(|e| e.domain == "atone" && e.ts >= since && e.ts <= at)
        .map(|e| e.id.as_str())
        .collect();
    ids.len()
}

/// Open proposals in a proposals.jsonl body; a row with no status counts as
/// open, the same default `propose.sh list` uses.
pub fn count_open_proposals(body: &str) -> usize {
    body.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v.get("status").and_then(|s| s.as_str()).unwrap_or("open") == "open")
        .count()
}

/// The current status of every backlog item, by id.
fn proposal_statuses(proposals_body: &str) -> std::collections::HashMap<String, String> {
    proposals_body
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| {
            let id = v.get("id")?.as_str()?.to_string();
            let s = v.get("status").and_then(|s| s.as_str()).unwrap_or("open").to_string();
            Some((id, s))
        })
        .collect()
}

/// Give each filed or already-filed landing the current status of the
/// proposal it names, so a surface can tell a built fix from a filed one.
pub fn attach_proposal_status(run: &mut WeeklyRun, proposals_body: &str) {
    let status = proposal_statuses(proposals_body);
    let bodies = effect::proposal_bodies(proposals_body);
    for l in run.landed.iter_mut().filter(|l| l.outcome == "filed" || l.outcome == "already-filed") {
        l.proposal_status = l.detail.as_ref().and_then(|d| status.get(d)).cloned();
        if l.proposal_status.as_deref() == Some("done") && !effect::holds_accepted(l, &run.items, &bodies) {
            l.proposal_status = Some("done for another change".into());
        }
    }
}

/// The gcc backlog file's text, read only.
fn backlog_text() -> Option<String> {
    std::fs::read_to_string(dirs::home_dir()?.join(".claude/proposals.jsonl")).ok()
}

fn backlog_open() -> Option<usize> {
    Some(count_open_proposals(&backlog_text()?))
}

/// How far back a weekly page looks for new evidence: to the last run that
/// made a page, never under a week.
fn forward_window(runs: &[WeeklyRun], week: &str, now: DateTime<Utc>) -> chrono::Duration {
    // Four weeks is as far as a run reads by default. This week's own page is
    // skipped so a forced rerun covers what the first one did.
    let (floor, ceiling) = (chrono::Duration::days(7), chrono::Duration::days(28));
    runs.iter()
        .filter(|r| r.page_slug.is_some() && r.week != week)
        .filter_map(|r| r.at)
        .max()
        .map_or(floor, |last| (now - last).clamp(floor, ceiling))
}

/// The weekly deep run: recon, one bounded naming call, the decision page.
/// With `dry_run` the clusters are named but no page is built. A failure is
/// recorded in the reader state before it is returned.
pub async fn run_weekly(
    config: &crate::config::Config,
    store: &Store,
    now: DateTime<Utc>,
    since: DateTime<Utc>,
    dry_run: bool,
    force: bool,
) -> Result<WeeklyRun> {
    let result = run_weekly_inner(config, store, now, since, dry_run, force).await;
    if let Err(e) = &result {
        let mut state = ReaderState::load();
        state.weekly_failure = Some(WeeklyFailure { at: now, error: format!("{e:#}") });
        state.save()?;
    }
    result
}

async fn run_weekly_inner(
    config: &crate::config::Config,
    store: &Store,
    now: DateTime<Utc>,
    since: DateTime<Utc>,
    dry_run: bool,
    force: bool,
) -> Result<WeeklyRun> {
    let week = join::iso_week(now);
    let mut run = WeeklyRun {
        week: week.clone(),
        at: Some(now),
        since: Some(since),
        ..Default::default()
    };
    let mut state = ReaderState::load();

    // One page per ISO week. A second run in the same week used to overwrite
    // the page, and an answer already given would then apply to new items.
    if let Some(prior) = load_run(&week).filter(|p| p.page_slug.is_some()) {
        let slug = prior.page_slug.clone().unwrap_or_default();
        if !force {
            run.skipped = Some(format!("{week} already has a page ({slug})"));
            state.weekly_pending_since = None;
            state.save()?;
            return Ok(run);
        }
        if !dry_run && !state.pending_pages.contains(&slug) {
            anyhow::bail!("{slug} was already answered; refusing to replace it");
        }
    }

    if !force && let Some(reason) = crate::paid_work::usage_gate_closed() {
        state.weekly_pending_since.get_or_insert(now);
        state.save()?;
        run.held_by_gate = Some(reason);
        return Ok(run);
    }

    preflight(dry_run)?;

    let (recon, rows) = recon_at(store, now, since);
    persist_recon(&recon, &rows)?;
    let declined = land::declined(&std::fs::read_to_string(reader_dir()?.join("landed.jsonl")).unwrap_or_default());
    let mut open = recon.clusters.clone();
    open.retain(|c| !join::still_declined(c, &rows, &declined, now));
    run.forwarded = join::forward(&open, now, forward_window(&all_runs(), &week, now), 20);
    // New evidence lands every hour, so a fresh read rarely reproduces the
    // clusters a failed run already paid to have named. A rerun after a
    // failure this week takes that run's clusters, and its saved answer applies.
    let resuming = state.weekly_failure.as_ref().is_some_and(|f| join::iso_week(f.at) == week);
    if resuming && let Some(prior) = answered_clusters(&week) {
        tracing::info!("reader: resuming this week's failed run with its {} named clusters", prior.len());
        run.forwarded = prior;
    }
    run.atone_total = count_atone(&rows, since, now);
    run.hook_actions = hook_actions(now - chrono::Duration::days(14));
    run.backlog_open = backlog_open();

    // Project briefs regenerate weekly (docs/29 3.1), for projects whose
    // patterns moved since their brief was written.
    if !dry_run {
        let client = crate::api::ClaudeClient::for_config(config)?;
        run.tokens += crate::daemon::regen_dirty_project_briefs(config, store, &client).await;
    }

    if !run.forwarded.is_empty() {
        let process = load_process()?;
        let batch = name::render_batch(&run.forwarded, &rows, 8);
        write(&run_dir(&week)?.join("batch.md"), &batch)?;
        let client = crate::api::ClaudeClient::for_config(config)?;
        let registered = registered_hooks();
        let mut hooks: Vec<&String> = registered.iter().collect();
        hooks.sort();
        let hooks: Vec<&str> = hooks.iter().map(|s| s.as_str()).collect();
        let actions: String = run
            .hook_actions
            .iter()
            .take(40)
            .map(|(h, m)| format!("- {h}: {}\n", m.iter().map(|(a, n)| format!("{n} {a}")).collect::<Vec<_>>().join(", ")))
            .collect();
        let prompt = format!(
            "Week {week}. `kind` is one of repeat, structural-need, drift or noise; a cluster's \
             'found by' label says how the join found it and is not its kind. The clusters:\n\n{batch}\n\n\
             ## Hook scripts already registered in settings.json\n{}\n\n\
             Never propose registering one of these. If one exists and its mistake still repeats, \
             name what it fails to catch, or that it only warns instead of blocking.\n\n\
             ## What each hook did in the last 14 days\n\
             block = stopped the turn or tool call; block-dry = would have blocked but runs in dry-run; \
             soft and nudge = advisory only; muted = suppressed by a mute file. Base any claim about \
             whether a hook blocks on these counts, not on its name.\n{actions}\n\n{ANSWER_SCHEMA}",
            hooks.join(", ")
        );
        let dir = run_dir(&week)?;
        let answer = match saved_answer(&dir, &batch) {
            Some(answer) => {
                tracing::info!("reader: reusing the saved naming answer in {}", dir.display());
                // The batch matched, so these are the clusters it answered.
                write(&dir.join("answered-clusters.json"), serde_json::to_string(&run.forwarded)?)?;
                answer
            }
            None => {
                let resp = client
                    .analyze(&process, &prompt, &config.budget.model, 8192, 0.2)
                    .await
                    .context("reader naming call")?;
                run.tokens += resp.tokens_used;
                write(&dir.join("prompt.txt"), &prompt)?;
                write(&dir.join("response.txt"), &resp.content)?;
                // Written last, so a call that failed never pairs a new batch
                // with an older answer.
                write(&dir.join("answered-clusters.json"), serde_json::to_string(&run.forwarded)?)?;
                write(&dir.join("answered-batch.md"), &batch)?;
                resp.content
            }
        };
        let raw = name::parse_answer(&answer).map_err(|e| {
            anyhow::anyhow!(
                "the naming answer was not the documented JSON ({e}); the answer is saved at {}",
                dir.join("response.txt").display()
            )
        })?;
        for r in &raw.unparsed {
            tracing::warn!("reader: dropped {r}");
        }
        run.named = name::validate(raw, &run.forwarded);
        drop_unknown_hooks(&mut run.named, &run.hook_actions);
        name::ground(&mut run.named, &registered, |p| {
            crate::config::expand_tilde(std::path::Path::new(p)).exists()
        });
        run.items = land::select(&run.named, &run.forwarded);
        check_against_sources(&mut run, &client, config, &process, &dir).await;
        if !dry_run && let Some(note) = run.named.process_note.clone() {
            amend_process(&week, &note)?;
        }
    }

    // Gate changes waiting for a verdict ride on the week's page, and earn a
    // page of their own in a week with no findings.
    let gates = if dry_run { vec![] } else { gate::awaiting_verdict(&gate::store_dir()?) };
    // Backlog cleanup cards ride on whatever page the week has; a week with
    // nothing else to ask does not get a page for them alone.
    let (mut triage_rows, triage_hidden) = match triage::sidecar_path() {
        Some(p) => triage::load_rows(&p, backlog_text().as_deref()),
        None => (vec![], 0),
    };
    triage::mark_kept(&mut triage_rows, &std::fs::read_to_string(reader_dir()?.join("landed.jsonl")).unwrap_or_default());
    run.triage = triage_rows;
    run.triage_hidden = triage_hidden;
    // Closed backlog items owed a re-check. Reading the ledger counts nothing;
    // the countdown moves only once the page below is published.
    let ledger = recheck::ledger_path();
    let (recheck_rows, recheck_hidden) = match &ledger {
        Some(p) => recheck::load_rows(p, &week, backlog_text().as_deref()),
        None => (vec![], 0),
    };
    run.recheck = recheck_rows;
    run.recheck_hidden = recheck_hidden;
    if !dry_run && earns_page(run.items.len(), gates.len(), run.recheck.len()) {
        let slug = land::page_slug(&week);
        run.gates = gates.iter().map(|g| g.id.clone()).collect();
        let mut cfg = land::page_config(&week, &run.items, &gates, now, &land::report_url(&slug));
        triage::add_to_page(&mut cfg, &run.triage, run.triage_hidden);
        recheck::add_to_page(&mut cfg, &run.recheck, run.recheck_hidden);
        let url = land::publish(&slug, &cfg, &land::report_markdown(&run, &rows))
            .context("publish the decision page (the named answer is saved; a rerun this week reuses it)")?;
        // The page exists, so each card on it is one page closer to done. Keyed
        // on the week, so a forced rerun of this week does not count again.
        if let Some(p) = &ledger {
            let shown: Vec<String> = run.recheck.iter().map(|r| r.id.clone()).collect();
            if let Err(e) = recheck::commit(p, &week, &shown) {
                tracing::warn!("reader: the re-check countdown was not updated: {e:#}");
            }
        }
        run.page_slug = Some(slug.clone());
        run.page_url = Some(url);
        state = ReaderState::load();
        let prior_unanswered = state.pending_pages.iter().any(|p| p != &slug);
        if let Err(e) = crate::review::record_staging(&week, prior_unanswered) {
            tracing::warn!("review ladder not updated: {e:#}");
        }
        if !state.pending_pages.contains(&slug) {
            state.pending_pages.push(slug);
        }
    }
    if dry_run {
        // Kept for inspection, but never read as the week's run.
        write(&run_dir(&week)?.join("dry-run.json"), serde_json::to_string_pretty(&run)?)?;
    } else {
        run.tokens = week_tokens(run.tokens, force, load_run(&week).map(|p| p.tokens));
        save_run(&run).context("save the run record")?;
    }
    // A dry run produces no page, so it must not count as the week's review,
    // but either kind of success ends a failure streak.
    if !dry_run {
        state.last_weekly = Some(now);
        state.weekly_pending_since = None;
    }
    state.weekly_failure = None;
    state.save()?;
    Ok(run)
}

/// Record the owner's verdict on each gate change the page showed. A yes
/// marks the change accepted and edits no hook: building it is a separate
/// command an agent session runs.
fn land_gates(
    store: &Path,
    answer: &str,
    findings: usize,
    ids: &[String],
    now: DateTime<Utc>,
) -> Result<Vec<land::Landed>> {
    let mut out = vec![];
    for (id, agreed) in gate::verdicts(answer, findings, ids) {
        // A change removed from the store since the page was built has
        // nothing left to rule on.
        let Ok(before) = gate::load(store, &id) else { continue };
        if before.state != "proposed" {
            continue;
        }
        let after = gate::decide(store, &id, agreed, now)?;
        out.push(land::Landed {
            cluster: id.clone(),
            title: after.title,
            outcome: if agreed { "gate-accepted" } else { "declined" }.into(),
            detail: Some(id),
            ts: now,
            accepted: None,
            proposal_status: None,
        });
    }
    Ok(out)
}

/// Apply the owner's answers on every reader page that has one. Pages still
/// unanswered stay pending.
pub fn apply_answers(now: DateTime<Utc>) -> Result<Vec<(String, Vec<land::Landed>)>> {
    apply_answers_with(now, false)
}

/// As `apply_answers`; with `agree_all`, every pending page is applied as
/// agreed without waiting for a Submit (the owner said so in chat).
pub fn apply_answers_with(
    now: DateTime<Utc>,
    agree_all: bool,
) -> Result<Vec<(String, Vec<land::Landed>)>> {
    let mut state = ReaderState::load();
    let script = crate::config::expand_tilde(std::path::Path::new(
        "~/.claude/scripts/decision-page/decision-page.sh",
    ));
    let filed = reader_dir()?.join("filed.jsonl");
    let mut out = vec![];
    let mut still = vec![];
    for slug in state.pending_pages.clone() {
        let week = slug.trim_start_matches("idream-reader-").to_string();
        let answer = std::process::Command::new("bash")
            .arg(&script)
            .args(["answer", &slug, "--consume"])
            .output()
            .context("run decision-page.sh answer")?;
        if !answer.status.success() && !agree_all {
            still.push(slug);
            continue;
        }
        let Some(mut run) = load_run(&week) else {
            still.push(slug);
            continue;
        };
        let text = if answer.status.success() {
            String::from_utf8_lossy(&answer.stdout).to_string()
        } else {
            "all items agreed in chat".to_string()
        };
        let verdicts = land::verdicts_by_cluster(&text, &run.items);
        let backlog = backlog_text().unwrap_or_default();
        let closed = proposal_statuses(&backlog).into_iter().filter(|(_, s)| s != "open").map(|(id, _)| id).collect();
        let mut landed = land::apply(
            &run.items,
            &verdicts,
            &filed,
            &closed,
            now,
            |n| land::file_with_propose(n, &week),
            land::arm_with_trash,
        )?;
        landed.extend(land_gates(&gate::store_dir()?, &text, run.items.len(), &run.gates, now)?);
        let script = triage::propose_script();
        landed.extend(triage::apply(&run.triage, &text, &week, now, |args| triage::run_propose(&script, args)));
        landed.extend(recheck::apply(&run.recheck, &text, &week, now, |args| triage::run_propose(&script, args)));
        // An open proposal takes on the wording agreed this time, so building
        // it builds that too.
        let bodies = effect::proposal_bodies(&backlog);
        for l in landed.iter().filter(|l| l.outcome == "already-filed") {
            let (Some(id), Some(text)) = (l.detail.as_deref(), l.accepted.as_deref()) else { continue };
            if !closed.contains(id)
                && !effect::holds_accepted(l, &run.items, &bodies)
                && let Err(e) = land::attach_note(id, &format!("also agreed: {text}"), &week)
            {
                tracing::warn!("reader: could not add the agreed fix to {id}: {e}");
            }
        }
        // A note on an item the owner agreed to travels with its proposal.
        let notes = land::notes_by_cluster(&text, &run.items);
        for l in &landed {
            let (Some(note), Some(id)) = (notes.get(&l.cluster), l.detail.as_deref()) else { continue };
            if matches!(l.outcome.as_str(), "filed" | "already-filed") {
                if let Err(e) = land::attach_note(id, note, &week) {
                    tracing::warn!("reader: could not attach the owner's note to {id}: {e}");
                }
            }
        }
        std::fs::write(run_dir(&week)?.join("answer.txt"), &text)?;
        let log = reader_dir()?.join("landed.jsonl");
        let mut body = std::fs::read_to_string(&log).unwrap_or_default();
        for l in &landed {
            body.push_str(&serde_json::to_string(l)?);
            body.push('\n');
        }
        std::fs::write(log, body)?;
        run.landed = landed.clone();
        save_run(&run)?;
        out.push((slug, landed));
    }
    state.pending_pages = still;
    state.save()?;
    Ok(out)
}

/// The daily job: recon, answer pickup, and a retry of a weekly run the
/// usage gate held back in the last 48 hours.
pub async fn daily(
    config: &crate::config::Config,
    store: &Store,
    now: DateTime<Utc>,
    since: DateTime<Utc>,
) -> Result<(Recon, Vec<(String, Vec<land::Landed>)>, Option<WeeklyRun>, ExtractorOutcome)> {
    let (recon, rows) = recon_at(store, now, since);
    persist_recon(&recon, &rows)?;
    let applied = apply_answers(now)?;
    // The LLM extractors (dreaming, metacog, introspection) run here, once a
    // day and usage-gated, instead of in the daemon's idle cycle (ruling D9).
    // Each hold costs nothing and is retried by the daemon.
    let extracted = match crate::paid_work::held() {
        Some(reason) => {
            tracing::info!("extractors held: {reason}");
            ExtractorOutcome::Held(reason)
        }
        None => {
            let client = crate::api::ClaudeClient::for_config(config)?;
            ExtractorOutcome::Ran(crate::daemon::run_extractors(config, store, &client).await?)
        }
    };
    let mut state = ReaderState::load();
    state.extractors_retry = next_extractor_retry(state.extractors_retry.take(), &extracted, Utc::now());
    state.save()?;
    let retry = match state.weekly_pending_since {
        // The gcc daily run keeps the weekly run due until it is done.
        _ if crate::settings::daily_run_is_on() => None,
        Some(t) if now - t < chrono::Duration::hours(48) => {
            Some(run_weekly(config, store, now, since, false, false).await?)
        }
        Some(_) => {
            let mut s = state.clone();
            s.weekly_pending_since = None;
            s.save()?;
            None
        }
        None => None,
    };
    Ok((recon, applied, retry, extracted))
}

/// The contract the widget reads (`i-dream reader --json`): the latest recon,
/// every weekly run, and the evidence rows the shown clusters cite.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReaderView {
    pub state: ReaderState,
    pub recon: Option<Recon>,
    pub runs: Vec<WeeklyRun>,
    /// Evidence rows cited by the latest recon's clusters, for drill-down.
    pub evidence: Vec<Evidence>,
}

pub fn view() -> ReaderView {
    let recon = latest_recon();
    let mut evidence = vec![];
    if let Some(r) = &recon {
        let day = r.at.format("%Y-%m-%d").to_string();
        let wanted: std::collections::HashSet<&str> =
            r.clusters.iter().flat_map(|c| c.evidence.iter().map(String::as_str)).collect();
        if let Ok(dir) = reader_dir() {
            let body = std::fs::read_to_string(dir.join("daily").join(format!("{day}.evidence.jsonl")))
                .unwrap_or_default();
            evidence = body
                .lines()
                .filter_map(|l| serde_json::from_str::<Evidence>(l).ok())
                .filter(|e| wanted.contains(e.id.as_str()))
                .collect();
        }
    }
    restore_whole(&mut evidence);
    let mut runs = all_runs();
    if let Some(body) = dirs::home_dir().and_then(|h| std::fs::read_to_string(h.join(".claude/proposals.jsonl")).ok()) {
        for run in &mut runs {
            attach_proposal_status(run, &body);
        }
    }
    ReaderView {
        state: ReaderState::load(),
        recon,
        runs,
        evidence,
    }
}

/// Gives each excerpt its whole text back, for a person to read.
fn restore_whole(rows: &mut [Evidence]) {
    let whole = {
        let cut = rows.iter().filter(|e| evidence::is_excerpt(&e.text)).map(|e| e.id.as_str()).collect();
        evidence::whole_texts(&cut)
    };
    for e in rows {
        if let Some(t) = whole.get(&e.id) {
            e.text = t.clone();
        }
    }
}

/// One i-dream job in the gcc schedule registry (`~/.claude/scheduled/registry.json`),
/// the same registry Switchboard's Schedules list reads.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduledJob {
    pub name: String,
    pub label: String,
    /// The registry's schedule word, e.g. `daily@04:30`, `weekly@wed@02:30`.
    pub fire_at: String,
    pub description: String,
    pub plist: String,
    pub installed: bool,
    /// The shell command the scheduler runs.
    pub command: String,
    /// Where the scheduler writes the job's output and errors.
    pub out_log: String,
    pub err_log: String,
}

/// i-dream's scheduled jobs: every registry entry whose name starts with
/// `i-dream` or `idream`. Help, status and the domain list derive from this,
/// so nothing advertises a job that is not registered.
pub fn scheduled_jobs() -> Vec<ScheduledJob> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    let Ok(body) = std::fs::read_to_string(home.join(".claude/scheduled/registry.json")) else {
        return vec![];
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
        return vec![];
    };
    let Some(map) = v.as_object() else { return vec![] };
    let replaced = crate::settings::replaced_by_daily_run();
    let mut out: Vec<ScheduledJob> = map
        .values()
        .filter_map(|j| {
            let name = j.get("name")?.as_str()?.to_string();
            let ours = ["i-dream", "idream", "gcc-daily", "gcc-tuesday"].iter().any(|p| name.starts_with(p));
            if !ours || replaced.contains(&name) {
                return None;
            }
            let s = |k: &str| j.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
            let plist = s("plist");
            Some(ScheduledJob {
                installed: !plist.is_empty() && std::path::Path::new(&plist).exists(),
                label: s("label"),
                fire_at: s("fire_at"),
                description: s("description"),
                command: s("command"),
                out_log: s("out_log"),
                err_log: s("err_log"),
                plist,
                name,
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Rebuild a week's decision page from its saved run and that day's evidence.
pub fn republish(week: &str) -> Result<String> {
    let run = load_run(week).with_context(|| format!("no saved run for {week}"))?;
    let at = run.at.context("run has no timestamp")?;
    let day = at.format("%Y-%m-%d").to_string();
    let body = std::fs::read_to_string(reader_dir()?.join("daily").join(format!("{day}.evidence.jsonl")))
        .unwrap_or_default();
    let rows: Vec<Evidence> = body.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let slug = land::page_slug(week);
    let store = gate::store_dir()?;
    let gates: Vec<gate::GateChange> = run.gates.iter().filter_map(|id| gate::load(&store, id).ok()).collect();
    let mut cfg = land::page_config(week, &run.items, &gates, at, &land::report_url(&slug));
    triage::add_to_page(&mut cfg, &run.triage, run.triage_hidden);
    recheck::add_to_page(&mut cfg, &run.recheck, run.recheck_hidden);
    land::publish(&slug, &cfg, &land::report_markdown(&run, &rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::ExtractorRun;

    fn at(hour: i64) -> DateTime<Utc> {
        "2026-11-09T00:00:00Z".parse::<DateTime<Utc>>().unwrap() + chrono::Duration::hours(hour)
    }

    fn failed_run() -> ExtractorOutcome {
        ExtractorOutcome::Ran(ExtractorRun { tokens: 0, failed: vec!["dreaming", "metacog"] })
    }

    #[test]
    fn a_week_with_only_re_checks_still_gets_a_page_but_one_with_only_cleanup_cards_does_not() {
        assert!(earns_page(1, 0, 0) && earns_page(0, 1, 0));
        assert!(earns_page(0, 0, 3), "closed items are owed two pages, so they earn one");
        assert!(!earns_page(0, 0, 0), "backlog cleanup cards alone never earn a page");
    }

    #[test]
    fn the_run_record_keeps_the_re_check_cards_and_old_records_still_load() {
        let mut run = WeeklyRun { week: "2026w48".into(), ..Default::default() };
        run.recheck.push(recheck::RecheckRow {
            key: "R1".into(),
            id: "prop-a".into(),
            title: "A".into(),
            closed: "done".into(),
            closed_at: "2026-11-27".into(),
            why: "w".into(),
            category: None,
            effort: None,
        });
        let back: WeeklyRun = serde_json::from_str(&serde_json::to_string(&run).unwrap()).unwrap();
        assert_eq!(back.recheck, run.recheck);
        let old: WeeklyRun = serde_json::from_str(&serde_json::to_string(&WeeklyRun::default()).unwrap()).unwrap();
        assert!(old.recheck.is_empty() && old.recheck_hidden == 0);
        assert!(!serde_json::to_string(&WeeklyRun::default()).unwrap().contains("recheck"), "an empty list is not written");
    }

    #[test]
    fn the_owners_answer_marks_gate_changes_and_touches_nothing_else() {
        let store = tempfile::tempdir().unwrap();
        let change = |id: &str| gate::GateChange {
            id: id.into(),
            title: format!("change {id}"),
            fix: "f".into(),
            gate: "scripts/hooks/x.sh".into(),
            test: "scripts/hooks/x.test.sh".into(),
            replay: gate::Replay::default(),
            created: at(0),
            state: "proposed".into(),
            accepted_at: None,
            built_at: None,
            commit: None,
            last_error: None,
        };
        for id in ["gate-a", "gate-b"] {
            gate::save(store.path(), &change(id)).unwrap();
        }
        let ids = vec!["gate-a".to_string(), "gate-b".to_string(), "gate-gone".to_string()];
        // Two findings come first, so the gate cards are 3, 4 and 5.
        let landed = land_gates(store.path(), "1: DISAGREE\n4: DISAGREE no, too broad\n", 2, &ids, at(5)).unwrap();
        let outcomes: Vec<(&str, &str)> = landed.iter().map(|l| (l.cluster.as_str(), l.outcome.as_str())).collect();
        assert_eq!(outcomes, vec![("gate-a", "gate-accepted"), ("gate-b", "declined")]);
        assert_eq!(gate::load(store.path(), "gate-a").unwrap().accepted_at, Some(at(5)));
        assert_eq!(gate::owed(store.path()), vec![at(5)]);
        // A second pickup of the same answer changes nothing.
        assert!(land_gates(store.path(), "", 2, &ids, at(9)).unwrap().is_empty());
        assert_eq!(gate::load(store.path(), "gate-b").unwrap().state, "declined");
    }

    #[test]
    fn a_forced_rerun_keeps_the_cost_the_week_already_paid() {
        assert_eq!(week_tokens(0, true, Some(66_000)), 66_000);
        assert_eq!(week_tokens(1_000, true, None), 1_000);
        assert_eq!(week_tokens(1_000, false, Some(66_000)), 1_000);
    }

    #[test]
    fn a_clean_run_clears_the_retry() {
        let clean = ExtractorOutcome::Ran(ExtractorRun { tokens: 40_000, failed: vec![] });
        let open = next_extractor_retry(None, &failed_run(), at(0));
        assert!(open.is_some());
        assert_eq!(next_extractor_retry(open, &clean, at(2)), None);
    }

    #[test]
    fn a_hold_costs_no_failure_and_can_retry_at_once() {
        let first = next_extractor_retry(None, &ExtractorOutcome::Held("dark wake".into()), at(0)).unwrap();
        assert_eq!((first.failures, first.not_before), (0, at(0)));
        let again = next_extractor_retry(Some(first), &ExtractorOutcome::Held("dark wake".into()), at(3)).unwrap();
        assert_eq!((again.failures, again.since), (0, at(0)));
    }

    #[test]
    fn repeated_failures_back_off_then_give_up() {
        let one = next_extractor_retry(None, &failed_run(), at(0)).unwrap();
        assert_eq!(one.failures, 1);
        assert_eq!(one.not_before, at(1));
        assert!(one.reason.contains("dreaming, metacog"), "{}", one.reason);
        let two = next_extractor_retry(Some(one), &failed_run(), at(2)).unwrap();
        assert_eq!(two.failures, 2);
        assert_eq!(next_extractor_retry(Some(two), &failed_run(), at(4)), None);
    }

    #[test]
    fn a_retry_from_yesterday_starts_over() {
        let old = next_extractor_retry(None, &failed_run(), at(0)).unwrap();
        let fresh = next_extractor_retry(Some(old), &failed_run(), at(25)).unwrap();
        assert_eq!((fresh.failures, fresh.since), (1, at(25)));
    }

    /// A broken publish setup is found in seconds, before any paid step, and
    /// the error says which part is broken.
    #[test]
    fn a_broken_page_setup_fails_fast_and_says_why() {
        let wait = std::time::Duration::from_millis(10);
        let started = std::time::Instant::now();
        let missing = page_ready(Path::new("/no/such/decision-page.sh"), "127.0.0.1:9".parse().unwrap(), wait);
        assert!(format!("{:#}", missing.unwrap_err()).contains("decision-page script is missing"));

        let script = tempfile::NamedTempFile::new().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let up = listener.local_addr().unwrap();
        assert!(page_ready(script.path(), up, wait).is_ok());
        drop(listener);
        // not the port just closed: a process another test is starting can hold it open a moment longer
        let down = page_ready(script.path(), "127.0.0.1:9".parse().unwrap(), wait).unwrap_err();
        assert!(format!("{down:#}").contains("is not answering"), "{down:#}");
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    #[test]
    fn a_page_covers_everything_since_the_last_run_that_made_one() {
        let now = at(0);
        let ago = |d: i64| now - chrono::Duration::days(d);
        let run = |week: &str, days: i64, page: bool| WeeklyRun {
            week: week.into(),
            at: Some(ago(days)),
            page_slug: page.then(|| format!("idream-reader-{week}")),
            ..Default::default()
        };
        let quiet_for = |days: i64| Cluster {
            id: "c-1".into(),
            kind: join::ClusterKind::Repeat,
            key: "k".into(),
            summary: "s".into(),
            evidence: vec![],
            domains: vec![],
            provenances: vec![],
            first_ts: ago(days),
            last_ts: ago(days),
            score: 1.0,
            weekly: vec![],
        };
        let goes = |runs: &[WeeklyRun], days: i64| {
            !join::forward(&[quiet_for(days)], now, forward_window(runs, "2026w46", now), 20).is_empty()
        };
        assert!(goes(&[run("2026w44", 12, true)], 10), "12 days since the last page: 10-day-old evidence is new");
        assert!(!goes(&[run("2026w45", 3, true)], 10), "3 days since: that page had it");
        assert!(goes(&[run("2026w45", 3, true)], 6), "never under a week");
        assert!(goes(&[run("2026w45", 3, false), run("2026w44", 12, true)], 10), "a run with no page covered nothing");
        assert!(goes(&[run("2026w46", 0, true), run("2026w44", 12, true)], 10), "a forced rerun ignores its own page");
        assert!(!goes(&[run("2026w40", 60, true)], 30), "never past the four weeks a run reads");
        assert!(!goes(&[], 10), "with no page yet, one week");
    }

    #[test]
    fn a_week_with_no_page_says_whether_it_was_quiet_or_lost_its_answers() {
        let problem: Cluster = serde_json::from_value(serde_json::json!({
            "id": "c-1", "kind": "repeat", "key": "k", "summary": "s", "evidence": [], "domains": [],
            "provenances": [], "first_ts": at(0), "last_ts": at(0), "score": 1.0, "weekly": []
        }))
        .unwrap();
        let mut run = WeeklyRun::default();
        assert_eq!(run.outcome(), WeekOutcome::Quiet);
        run.forwarded = vec![problem];
        assert_eq!(run.outcome(), WeekOutcome::Unnamed(1), "a problem was found and never named");
        run.named.items = vec![name::Named { cluster: "c-1".into(), kind: "noise".into(), ..Default::default() }];
        assert_eq!(run.outcome(), WeekOutcome::Quiet, "a problem judged to be noise needs no page");
        run.page_url = Some("http://localhost:5106/dp/x/".into());
        assert_eq!(run.outcome(), WeekOutcome::Page);
    }

    /// A run.json written before the page fields existed still loads.
    #[test]
    fn old_runs_still_load() {
        let body = r#"{"week":"2026w41","at":"2026-10-06T14:44:00Z","forwarded":[],
            "named":{"items":[],"rejected":[],"dropped_ids":0},
            "items":[{"cluster":"c-0d4db80b","kind":"repeat","title":"t","why":"w",
                      "evidence_ids":["atone:a"],"proposal":{"target":"x","change":"y"}}],
            "page_slug":"idream-reader-2026w41","tokens":66766}"#;
        let run: WeeklyRun = serde_json::from_str(body).unwrap();
        assert_eq!(run.items.len(), 1);
        assert!(run.items[0].happened.is_empty() && run.items[0].merged.is_empty());
        assert!(run.items[0].guard.is_none() && run.items[0].fix.is_empty());
        assert!(run.since.is_none() && run.backlog_open.is_none());
        assert_eq!(run.atone_total, 0);
        assert!(run.named.summary.is_empty());
    }

    #[test]
    fn a_filed_landing_carries_its_proposal_status_now() {
        let mk = |outcome: &str, detail: Option<&str>| land::Landed {
            cluster: "c".into(),
            title: "t".into(),
            outcome: outcome.into(),
            detail: detail.map(str::to_string),
            ts: Utc::now(),
            accepted: None,
            proposal_status: None,
        };
        let rows = vec![mk("filed", Some("prop-1")), mk("filed", Some("prop-2")), mk("armed", Some("hook-x"))];
        let body = "{\"id\":\"prop-1\",\"status\":\"done\"}\n{\"id\":\"prop-2\"}\n";
        let mut run = WeeklyRun { landed: rows, ..Default::default() };
        attach_proposal_status(&mut run, body);
        let rows = run.landed;
        assert_eq!(rows[0].proposal_status.as_deref(), Some("done"));
        assert_eq!(rows[1].proposal_status.as_deref(), Some("open"));
        assert_eq!(rows[2].proposal_status, None, "an armed hook is not a proposal");
    }

    #[test]
    fn open_proposals_count_a_missing_status_as_open() {
        let body = "{\"id\":\"a\",\"status\":\"open\"}\n{\"id\":\"b\"}\n{\"id\":\"c\",\"status\":\"done\"}\nnot json\n";
        assert_eq!(count_open_proposals(body), 2);
    }

    #[test]
    fn a_made_up_hook_id_is_forgotten() {
        let mut v = name::Validated {
            items: vec![name::Named {
                guard: Some(name::Guard { hook_id: Some("invented".into()), plain: "p".into(), verdict: "no".into(), gap: String::new() }),
                ..Default::default()
            }],
            ..Default::default()
        };
        let actions = vec![("declared-ready".to_string(), std::collections::BTreeMap::from([("block".to_string(), 3)]))];
        drop_unknown_hooks(&mut v, &actions);
        let g = v.items[0].guard.as_ref().unwrap();
        assert!(g.hook_id.is_none());
        assert_eq!(g.plain, "p");
    }

    /// Prints the live hook-action counts the weekly prompt carries, to check
    /// them against warn-events.jsonl. `cargo test -- --ignored live_hook_actions`
    #[test]
    #[ignore]
    fn live_hook_actions() {
        for (h, m) in super::hook_actions(chrono::Utc::now() - chrono::Duration::days(14)) {
            if ["declared-ready", "dense-briefing-shapes", "named-next-work", "prose-smell"].contains(&h.as_str()) {
                println!("{h}: {m:?}");
            }
        }
    }
}
