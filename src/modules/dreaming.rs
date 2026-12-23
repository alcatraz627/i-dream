//! Dreaming Engine — three-phase sleep cycle.
//!
//! Phase 1 (SWS): Compress and consolidate session data into structured learnings.
//! Phase 2 (REM): Creative recombination — find unexpected connections across domains.
//! Phase 3 (Wake): Verify and promote high-value insights, discard speculation.

use crate::api::ClaudeClient;
use crate::config::{Config, expand_tilde};
use crate::dream_trace::{DreamTracer, EventKind, Phase as TracePhase};
use crate::modules::Module;
use crate::modules::prospective::{Action, Intention, Priority, Trigger};
use crate::store::Store;
use crate::transcript;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tracing::{info, warn};
use uuid::Uuid;

/// Sessions already consolidated in a prior dream cycle. Persisted at
/// `dreams/processed.json` — prevents re-compressing sessions that haven't
/// changed since last cycle. Maps session_id → file size in bytes at last
/// processing time. A session is re-queued when its current size exceeds the
/// stored size, meaning new turns have been appended to the live JSONL file.
#[derive(Debug, Default, Serialize, Deserialize)]
struct ProcessedState {
    sessions: HashMap<String, u64>,
}

/// B3 wake pass: recompute intervention strengths, compost expired shadows.
/// Compost records land BEFORE the save (archive-before-delete): a save
/// failure can duplicate a ledger line next cycle, never forget silently.
pub fn govern_interventions_pass(store: &crate::store::Store) -> anyhow::Result<String> {
    let (ipath, wf_path) = crate::interventions::live_paths()?;
    let mut items = crate::interventions::load_interventions(&ipath)?;
    let composted = if items.is_empty() {
        vec![]
    } else {
        let ifires = crate::interventions::would_fire_sessions(&wf_path);
        crate::interventions::recompute_strength(&mut items, &ifires, Utc::now());
        let composted = crate::consolidation::forgetting::govern_interventions(
            &mut items,
            &ifires,
            Utc::now(),
        );
        for f in &composted {
            store.append_jsonl("dreams/forgotten.jsonl", f)?;
        }
        let read = |p: &std::path::Path| std::fs::read_to_string(p).unwrap_or_default();
        let mistakes = dirs::home_dir().unwrap_or_default().join(".claude/atone/events.jsonl");
        for slug in crate::interventions::gate_repeats(&mut items, &read(&wf_path), &read(&mistakes), Utc::now()) {
            info!("nudge {slug} is now a gate: its mistake came back on a file it was shown for");
        }
        crate::interventions::save_interventions(&ipath, &items)?;
        composted
    };
    let count = |s: &str| items.iter().filter(|i| i.state == s).count();
    Ok(format!(
        "interventions: {} in economy ({} live / {} candidate / {} shadow), {} composted",
        items.len(),
        count("live"),
        count("candidate"),
        count("shadow"),
        composted.len()
    ))
}

/// A compressed learning extracted during SWS phase.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractedPattern {
    pub id: String,
    pub pattern: String,
    pub valence: String,
    pub confidence: f64,
    pub category: String,
    pub source_sessions: Vec<String>,
    /// Distinct project ids (folder names) where this pattern was observed.
    /// Empty for legacy patterns from before D2 (2026-05-01) — readers should
    /// treat absent/empty as "unknown project".
    #[serde(default)]
    pub source_projects: Vec<String>,
    pub occurrences: u64,
    pub first_seen: String,
    pub last_seen: String,
    /// D11 v2 (2026-05-02) — per-occurrence timestamps. Each merge bump
    /// appends now() to this list (capped at the most recent 50 entries
    /// to keep patterns.json size bounded). Lets the dashboard render a
    /// real per-pattern frequency sparkline instead of an interpolated
    /// (first_seen, last_seen) line. `#[serde(default)]` so legacy
    /// patterns without the field deserialize as an empty history.
    #[serde(default)]
    pub occurrence_history: Vec<String>,
    /// Memory strength (Wave 2 item 9). A lesson the store keeps rediscovering
    /// but never reusing should fade; one that keeps proving useful should
    /// endure. Strength starts at the pattern's confidence, decays a little
    /// each cycle, and is re-potentiated when the insight it feeds is honored.
    /// Eviction removes the weakest, not the least confident — confidence is
    /// saturated (nearly every pattern sits at ~0.9) and cannot rank.
    /// The sentinel default (-1) means "not yet initialized"; the first decay
    /// pass seeds it from confidence, so legacy rows migrate transparently.
    #[serde(default = "uninitialized_strength")]
    pub strength: f64,
    /// Decay-rate governor (SM-2's ease factor). Higher = slower forgetting.
    /// Honoring a lesson raises it; rejecting one lowers it, so a repeatedly
    /// rejected lesson forgets itself faster each time.
    #[serde(default = "default_ease")]
    pub ease: f64,
    /// How many times this pattern's insight has been honored (an up-vote or a
    /// surfaced-and-not-corrected reactivation). Zero for a pattern that has
    /// never earned its keep; the reactivation-rate metric docs/24 asks for,
    /// and the signal that marks a graduated anchor eviction must spare.
    #[serde(default)]
    pub reactivations: u32,
}

/// Sentinel for a strength field that predates the field (or a brand-new
/// pattern): the reinforcement pass seeds it from confidence on first touch.
/// A real strength is always in [0, 1], so a negative value is unambiguous.
fn uninitialized_strength() -> f64 {
    -1.0
}

/// SM-2's initial ease factor. The reinforcement pass keeps ease in [1.3, 3.0].
fn default_ease() -> f64 {
    2.5
}

/// D11 v2 — cap occurrence_history at 50 most-recent entries. Keeps
/// patterns.json bounded; 50 timestamps × ~30 bytes = 1.5KB worst-case
/// per pattern, vs unbounded growth otherwise.
const OCCURRENCE_HISTORY_CAP: usize = 50;

/// D11 v3 — one-time backfill for legacy patterns whose `occurrence_history`
/// is empty because they were last merged before D11 v2 shipped. Seeds each
/// such pattern with a single entry equal to `last_seen` so the dashboard
/// sparkline has at least one data point to render. Natural SWS merges will
/// append real timestamps going forward; this just closes the visual gap.
/// Returns the number of patterns that were backfilled.
pub fn backfill_occurrence_history(patterns: &mut Vec<ExtractedPattern>) -> usize {
    let mut count = 0;
    for p in patterns.iter_mut() {
        if p.occurrence_history.is_empty() {
            p.occurrence_history.push(p.last_seen.clone());
            count += 1;
        }
    }
    count
}

/// A creative association discovered during REM phase.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Association {
    pub id: String,
    pub patterns_linked: Vec<String>,
    pub hypothesis: String,
    pub confidence: f64,
    pub actionable: bool,
    pub suggested_rule: Option<String>,
    /// True once this association has been promoted to insights.md by
    /// the Wake phase. Used to avoid re-promoting across cycles.
    #[serde(default)]
    pub promoted: bool,
    /// D3 v1 (2026-05-01): set true when an explicit user down-vote drives
    /// confidence below the dismissal threshold (default 0.2). Dismissed
    /// associations are filtered from Wake promotion permanently and may
    /// later be filtered from REM re-emission. Distinct from `promoted=false`
    /// (which means "not yet promoted") — `dismissed=true` means "do not
    /// surface this again". `#[serde(default)]` so legacy associations
    /// missing the field deserialize as not-dismissed.
    #[serde(default)]
    pub dismissed: bool,
    /// D8 (2026-05-02): id of an Intention auto-promoted from this
    /// association, or None if no auto-promotion has happened yet. Lets
    /// `auto-intentions` be safely re-run without spawning duplicate
    /// intentions for the same association.
    #[serde(default)]
    pub auto_intention_id: Option<String>,
    /// The text identity of each linked pattern, index-aligned with
    /// `patterns_linked`. Pattern UUIDs are reminted on re-extraction; this
    /// is what lets a link find the same pattern again. Filled by reinforce.
    #[serde(default)]
    pub patterns_linked_stable: Vec<String>,
    /// When dreaming last proposed this. A full store drops the oldest first.
    /// `None` on rows older than the field, which count as oldest.
    #[serde(default)]
    pub last_seen: Option<DateTime<Utc>>,
    /// What already says this, when Wake judged it a repeat: the association
    /// behind a live rule (or that rule's own id), or `STANDING_RULES`. A
    /// covered association is settled, so it never becomes a second rule.
    #[serde(default)]
    pub covered_by: Option<String>,
}

/// `covered_by` for a rule Claude already loads every session.
const STANDING_RULES: &str = "standing-rules";

/// How many associations the live store holds.
const MAX_ASSOCIATIONS: usize = 300;

/// Bring the association store back under its limit and return what was
/// dropped, for the archive.
///
/// An association still waiting for Wake to judge it is the last to go:
/// ranking on confidence alone once filled the store with settled rows and
/// threw every new one away before Wake saw it. The rest go oldest first,
/// then unpromoted before promoted, then lowest confidence.
fn cap_associations(all: &mut Vec<Association>, max: usize, threshold: f64) -> Vec<Association> {
    if all.len() <= max {
        return Vec::new();
    }
    all.sort_by(|a, b| {
        promotable(b, threshold, false)
            .cmp(&promotable(a, threshold, false))
            .then(b.last_seen.cmp(&a.last_seen))
            .then(b.promoted.cmp(&a.promoted))
            .then(b.confidence.total_cmp(&a.confidence))
    });
    all.split_off(max)
}

/// How far into the feedback ledger wake has applied votes.
pub const WAKE_FEEDBACK_STATE: &str = "dreams/wake-feedback-state.json";

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
pub struct WakeFeedbackState {
    pub watermark: Option<DateTime<Utc>>,
}

/// Apply the feedback rows newer than `watermark` to association confidence:
/// up adds 0.05, down takes 0.10, un-promotes, and dismisses below 0.2.
/// Returns how many votes landed and the new watermark.
///
/// With no watermark yet, nothing is applied and the watermark jumps to the
/// newest row: until 2026-10 wake replayed the whole ledger every pass, so the
/// history is already in every confidence and must not land again.
pub fn apply_wake_feedback(
    assocs: &mut [Association],
    ledger: &str,
    watermark: Option<DateTime<Utc>>,
) -> (usize, Option<DateTime<Utc>>) {
    let rows: Vec<(DateTime<Utc>, String, String)> = ledger
        .lines()
        .filter_map(|line| {
            let fb: serde_json::Value = serde_json::from_str(line).ok()?;
            let ts = fb
                .get("ts")
                .and_then(|t| t.as_str())
                .and_then(|t| DateTime::parse_from_rfc3339(t).ok())?
                .with_timezone(&Utc);
            let id = fb
                .get("insight_id")
                .or_else(|| fb.get("pattern_id"))
                .and_then(|v| v.as_str())?
                .to_string();
            let vote = match fb.get("rating")? {
                v if v.is_string() => v.as_str()?.to_string(),
                v if v.is_number() => match v.as_i64()? {
                    n if n > 0 => "up".to_string(),
                    n if n < 0 => "down".to_string(),
                    _ => return None,
                },
                _ => return None,
            };
            (!id.is_empty() && (vote == "up" || vote == "down")).then_some((ts, id, vote))
        })
        .collect();
    let newest = rows.iter().map(|r| r.0).max();
    let Some(mark) = watermark else {
        return (0, newest);
    };
    let mut applied = 0;
    for (_, id, vote) in rows.iter().filter(|r| r.0 > mark) {
        // CLI and daemon votes carry a UUID; widget votes carry the
        // hypothesis text as their id.
        let is_uuid = id.len() == 36 || id.len() == 16;
        for assoc in assocs.iter_mut() {
            let matched = if is_uuid { assoc.id == *id } else { assoc.hypothesis.starts_with(id.as_str()) };
            if !matched {
                continue;
            }
            applied += 1;
            if vote == "up" {
                assoc.confidence = (assoc.confidence + 0.05).min(1.0);
            } else {
                assoc.confidence = (assoc.confidence - 0.10).max(0.0);
                assoc.promoted = false;
                if assoc.confidence < 0.2 {
                    assoc.dismissed = true;
                }
            }
        }
    }
    (applied, newest.max(Some(mark)))
}

/// Dream journal entry (appended after each dream cycle).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DreamEntry {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub phase: String,
    pub sessions_analyzed: u64,
    pub patterns_extracted: u64,
    pub associations_found: u64,
    pub insights_promoted: u64,
    pub tokens_used: u64,
    /// The dream cycle that produced this entry. Joins the journal row to its
    /// event trace (traces/<ts>-<cycle_id prefix>.jsonl), so a one-line journal
    /// summary and the full trace of the same cycle can be lined up. Empty on
    /// rows written before this field existed.
    #[serde(default)]
    pub cycle_id: String,
    /// The mechanical health panel over this cycle's output (felt-metabolism
    /// D1). Absent on rows written before the assay existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assay: Option<crate::consolidation::assay::AssayPanel>,
}

impl DreamEntry {
    /// The entry a just-finished run appended, if any: the journal's last
    /// entry, when its id differs from the last id seen BEFORE the run.
    /// Identity-based on purpose — a concurrent `prune` trims the journal
    /// from the oldest end, so a length comparison can shrink below the
    /// pre-run count and misreport "nothing happened" on a real write
    /// (Batch B+C gate finding); the tail id survives pruning.
    pub fn appended_since<'a>(
        entries: &'a [DreamEntry],
        last_id_before: Option<&str>,
    ) -> Option<&'a DreamEntry> {
        let last = entries.last()?;
        if Some(last.id.as_str()) != last_id_before {
            Some(last)
        } else {
            None
        }
    }

    /// One-line cycle receipt for the CLI: what went in, what came out,
    /// what it cost.
    pub fn summary_line(&self, cycle: Option<u64>, elapsed_secs: u64) -> String {
        let cycle_label = match cycle {
            Some(c) => format!("cycle {c}"),
            None => "cycle".to_string(),
        };
        format!(
            "[dream] {cycle_label}: {} sessions · {} patterns · {} associations · {} insights promoted · {} tok · {}s",
            self.sessions_analyzed,
            self.patterns_extracted,
            self.associations_found,
            self.insights_promoted,
            self.tokens_used,
            elapsed_secs,
        )
    }
}

/// Per-turn summary used to build the SWS consolidation prompt.
///
/// **D1 (2026-05-01):** previously this carried only `prompt_preview =
/// topic_keywords[:5]` — a "noun salad" that the model couldn't usefully
/// reason over. Now carries truncated raw user text + assistant excerpt +
/// tool names, so SWS sees what the user actually said and what the agent
/// actually did. The dump format / system prompt updated in lockstep.
#[derive(Debug)]
struct SessionSummary {
    session_id: String,
    /// D2: project folder name (e.g. "i-dream"), derived from `TranscriptFile.project_dir`.
    project_id: String,
    /// Truncated raw user message text (~400 chars).
    user_text: String,
    /// First text block from the assistant reply, truncated (~250 chars).
    assistant_excerpt: String,
    /// Distinct tool names used in this turn.
    tool_names: Vec<String>,
    is_correction: bool,
    reply_length: usize,
}

/// Why a dream phase did not run, for the trace: switched off in config, or
/// the earlier phases already spent the cycle budget.
fn skip_reason(enabled: bool, spent: u64, budget: u64) -> String {
    if !enabled {
        "disabled in config".to_string()
    } else {
        format!("cycle budget exhausted by earlier phases ({spent} of {budget} tokens spent)")
    }
}

/// How one dreaming cycle's token allowance is divided between its phases.
///
/// Each phase gets a fixed share (SWS 45, REM 35, Wake 20 percent) so a heavy
/// early phase can never starve a later one; Wake in particular always keeps
/// its slice even when SWS and REM ran at their limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PhaseBudgets {
    sws: u64,
    rem: u64,
    wake: u64,
}

impl PhaseBudgets {
    fn split(total: u64) -> Self {
        let sws = total * 45 / 100;
        let rem = total * 35 / 100;
        Self { sws, rem, wake: total - sws - rem }
    }
}

/// Fixed cost of every CLI call (system prompt, tool schemas) in tokens.
pub(crate) const CALL_OVERHEAD_TOKENS: u64 = 3_400;
/// Output tokens SWS typically emits for its JSON pattern list.
const SWS_OUTPUT_RESERVE: u64 = 5_500;
/// Overhead plus output tokens REM typically spends outside its digest.
const REM_FIXED_TOKENS: u64 = 7_900;
/// Rough size of one REM digest line, in chars.
const REM_CHARS_PER_SCHEMA: u64 = 300;
/// Never shrink the SWS dump or the REM digest below these floors.
const SWS_MIN_DUMP_CHARS: usize = 4_000;
const REM_MIN_SCHEMAS: usize = 5;

/// How many chars of session text SWS may put in its prompt to stay inside
/// `slice` tokens, assuming about 4 chars per token.
fn sws_dump_char_budget(slice: u64, max_chars: usize) -> usize {
    let input_tokens = slice.saturating_sub(CALL_OVERHEAD_TOKENS + SWS_OUTPUT_RESERVE);
    ((input_tokens * 4) as usize).clamp(SWS_MIN_DUMP_CHARS, max_chars)
}

/// How many schemas REM may list in its digest to stay inside `slice` tokens.
fn rem_schema_budget(slice: u64, max_schemas: usize) -> usize {
    let digest_tokens = slice.saturating_sub(REM_FIXED_TOKENS);
    ((digest_tokens * 4 / REM_CHARS_PER_SCHEMA) as usize).clamp(REM_MIN_SCHEMAS, max_schemas)
}

/// Truncate a string at a char (not byte) boundary, appending "…" if cut.
fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}

/// Collapse runs of whitespace to single spaces. Keeps SWS dump compact.
fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Walk transcript entries and produce (user_text, assistant_excerpt, tool_names)
/// triples per User→Assistant pair. Aligned with `into_execution_units` ordering
/// so an `Iterator::zip` over (units, pairs) gives matching turns.
///
/// Skips:
///   - Synthetic user blocks (tool results) — those carry no human input.
///   - Assistant turns whose first text block is empty (pure tool-call turns).
fn build_turn_pairs(entries: &[transcript::TranscriptEntry]) -> Vec<(String, String, Vec<String>)> {
    use transcript::{AssistantBlock, TranscriptEntry, UserContent};
    let mut pairs: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut pending_user: Option<String> = None;

    for entry in entries {
        match entry {
            TranscriptEntry::User(u) => {
                if let UserContent::Text(t) = &u.message.content {
                    let text = collapse_ws(t);
                    if !text.is_empty() {
                        pending_user = Some(truncate_chars(&text, 400));
                    }
                }
                // Block-content user entries (tool results) don't reset
                // the pending user prompt — they're plumbing, not input.
            }
            TranscriptEntry::Assistant(a) => {
                if let Some(user_text) = pending_user.take() {
                    let mut excerpt = String::new();
                    let mut tool_names: Vec<String> = Vec::new();
                    for block in &a.message.content {
                        match block {
                            AssistantBlock::Text { text } if excerpt.is_empty() => {
                                excerpt = truncate_chars(&collapse_ws(text), 250);
                            }
                            AssistantBlock::ToolUse { name, .. } if !tool_names.contains(name) => {
                                tool_names.push(name.clone());
                            }
                            _ => {}
                        }
                    }
                    pairs.push((user_text, excerpt, tool_names));
                }
            }
            _ => {}
        }
    }
    pairs
}

// ── Raw API response shapes ───────────────────────────────────────────────────
//
// The model returns a JSON array wrapped in a ```json … ``` code fence.
// These structs deserialize only the fields the API actually returns;
// the remaining ExtractedPattern / Association fields are filled in by us.

#[derive(Debug, Deserialize)]
struct RawPattern {
    pattern: String,
    #[serde(default = "default_valence")]
    valence: String,
    #[serde(default)]
    confidence: f64,
    #[serde(default = "default_category")]
    category: String,
}

#[derive(Debug, Deserialize)]
struct RawAssociation {
    #[serde(default)]
    patterns_linked: Vec<String>,
    hypothesis: String,
    #[serde(default)]
    confidence: f64,
    #[serde(default)]
    actionable: bool,
    suggested_rule: Option<String>,
}

fn default_valence() -> String {
    "neutral".to_string()
}
fn default_category() -> String {
    "approach".to_string()
}

// ── JSON extraction helper ────────────────────────────────────────────────────

/// Extract the JSON body from a markdown code-fence response.
///
/// The model frequently wraps its JSON output in ` ```json ... ``` ` blocks.
/// This function strips the fences and returns the raw JSON string so callers
/// can hand it directly to `serde_json::from_str`.
///
/// Falls back to bare ` ``` ... ``` ` and then to the whole content (if it
/// looks like a JSON array or object) so we handle every response style the
/// model has been observed to use.
// parse_json_codeblock is now shared — see super::parse_json_codeblock
use super::parse_json_codeblock;

/// Normalize a pattern string for deduplication. Lowercases, strips punctuation,
/// and collapses whitespace so near-duplicate phrasings hash to the same key.
fn normalize_pattern(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// ─────────────────────────────────────────────────────────────────────────────

// ── Ingest-queue drain (docs/24 Wave 1, item 5) ──────────────────────────────
//
// Sessions leave a distilled checkpoint behind (the insight and pending bullets
// a `/core-dump` writes), and those land as JSON files in
// `dreams/ingest-queue/`. For months nothing read them — the write-only lane
// the health registry flags red. The drain makes SWS the queue's consumer:
// each cycle, empty entries archive as trivial, files queued twice collapse to
// the newest, unparseable ones quarantine, and the rest join the SWS prompt as
// pre-distilled session evidence. Files only ever MOVE (into
// `_processed/<date>/`), never delete; entries that feed the prompt move only
// after the API call succeeds, so a failed cycle leaves them queued.
//
// A checkpoint is NOT a copy of its session's transcript, so the drain does not
// skip entries whose session was already read by the transcript scanner. That
// scanner sees raw, truncated turn-blocks; a checkpoint carries the conclusions
// an agent drew at the end of the session — the one artifact the raw scan
// cannot produce. Discarding it whenever the transcript had been scanned would
// have emptied this lane permanently (the scanner reads nearly every session),
// which is a green light over an unread backlog. Where the same lesson does
// arrive twice by both routes, the merge pass folds the rewordings into one
// schema and counts the evidence twice, which is the correct outcome:
// corroboration, not noise.

/// Cap on queued checkpoints fed to one SWS call. A deep backlog drains over
/// several cycles instead of starving transcript signal; the remainder is
/// counted in the trace, never silently dropped.
const QUEUE_FEED_CAP: usize = 25;

/// Budget (chars) for queue blocks appended to the SWS dump, separate from
/// the ~30KB transcript budget.
const QUEUE_DUMP_BUDGET: usize = 20_000;

/// One queued checkpoint distillation awaiting a dream pass.
///
/// `id` is the contract id (docs/20 §2): the transcript UUID that joins
/// `dreams/processed.json`. Entries written headless carry null — they can
/// never be proven redundant, so they always read as new signal.
#[derive(Debug, Deserialize)]
struct QueueEntry {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    project_root: String,
    #[serde(default)]
    ts: String,
    #[serde(default)]
    insights: QueueInsights,
    #[serde(default)]
    pending: Vec<String>,
}

/// The five insight buckets ingest-checkpoint.sh distills from a checkpoint.
#[derive(Debug, Default, Deserialize)]
struct QueueInsights {
    #[serde(default)]
    worked: Vec<String>,
    #[serde(default)]
    didnt_work: Vec<String>,
    #[serde(default)]
    gotchas: Vec<String>,
    #[serde(default)]
    notes: Vec<String>,
    #[serde(default)]
    feedback: Vec<String>,
}

impl QueueEntry {
    /// An entry with nothing to say: no insights and no real pending items.
    /// The writer's "(no tasks ... captured)" filler line is not a pending item.
    fn is_trivial(&self) -> bool {
        let i = &self.insights;
        i.worked.is_empty()
            && i.didnt_work.is_empty()
            && i.gotchas.is_empty()
            && i.notes.is_empty()
            && i.feedback.is_empty()
            && self.pending.iter().all(|p| p.trim_start().starts_with("_(no tasks"))
    }

    /// Identity for within-queue dedup: the contract id — the transcript UUID,
    /// which is genuinely unique.
    ///
    /// With no id (a headless writer) the entry falls back to its filename,
    /// deliberately NOT the friendly session id: friendly ids are
    /// `[word]-[word]-[2 hex]` and repeat across time, so keying on one would
    /// silently collapse two unrelated sessions that happened to draw the same
    /// slug and archive the older one unread. A filename key means such an
    /// entry simply never dedups, which costs at worst a duplicate reading of
    /// one checkpoint — the safe direction.
    fn dedup_key(&self, path: &Path) -> String {
        if let Some(id) = &self.id {
            if !id.is_empty() {
                return id.clone();
            }
        }
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string()
    }
}

/// What one cycle does with the scanned queue: which entries feed the SWS
/// prompt, which archive immediately (and why), and how many stay queued.
#[derive(Default)]
struct QueueDrainPlan {
    feed: Vec<(PathBuf, QueueEntry)>,
    archive: Vec<(PathBuf, &'static str)>,
    deferred: usize,
}

/// Read every pending queue file, tolerating rot. Unparseable files are
/// returned separately as poison — quarantined by the caller so they can't
/// wedge the drain forever — and `_`-prefixed entries (the `_processed/`
/// archive itself) plus dotfiles are skipped.
fn scan_ingest_queue(dir: &Path) -> (Vec<(PathBuf, QueueEntry)>, Vec<PathBuf>) {
    let mut entries = Vec::new();
    let mut poison = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (entries, poison);
    };
    for e in rd.flatten() {
        let path = e.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('_') || name.starts_with('.') || !name.ends_with(".json") {
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let parsed = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<QueueEntry>(&s).ok());
        match parsed {
            Some(q) => entries.push((path, q)),
            None => poison.push(path),
        }
    }
    // Oldest first: the backlog drains in arrival order.
    entries.sort_by(|a, b| a.1.ts.cmp(&b.1.ts));
    (entries, poison)
}

/// Decide each entry's fate. Pure set logic — hermetically testable.
///
/// The same checkpoint queued twice keeps only the newest; entries with nothing
/// in them are trivial; everything else feeds, up to `feed_cap`. Consumption is
/// tracked by the move into `_processed/`, so the queue is its own cursor and
/// needs no cross-reference to decide what it has already read.
fn classify_queue_entries(entries: Vec<(PathBuf, QueueEntry)>, feed_cap: usize) -> QueueDrainPlan {
    // Entries arrive oldest-first, so the last index per key is the survivor.
    let keys: Vec<String> = entries.iter().map(|(path, q)| q.dedup_key(path)).collect();
    let mut survivor: HashMap<&str, usize> = HashMap::new();
    for (i, k) in keys.iter().enumerate() {
        survivor.insert(k.as_str(), i);
    }

    let mut plan = QueueDrainPlan::default();
    for (i, (path, q)) in entries.into_iter().enumerate() {
        if survivor[keys[i].as_str()] != i {
            plan.archive.push((path, "duplicate"));
            continue;
        }
        if q.is_trivial() {
            plan.archive.push((path, "trivial"));
            continue;
        }
        if plan.feed.len() < feed_cap {
            plan.feed.push((path, q));
        } else {
            plan.deferred += 1;
        }
    }
    plan
}

/// Move a queue file into the archive rather than deleting it —
/// `_processed/<bucket>/`, where bucket is the UTC date (or `_poison` for
/// unparseable files). Archive-before-delete is a standing constraint.
fn archive_queue_file(path: &Path, queue_dir: &Path, bucket: &str, disposition: &str) -> Result<()> {
    let dest_dir = queue_dir.join("_processed").join(bucket);
    std::fs::create_dir_all(&dest_dir)?;
    let Some(name) = path.file_name() else {
        return Ok(());
    };
    let dest = dest_dir.join(name);
    std::fs::rename(path, &dest)?;
    // Janitor ledger (docs/25 item 12): the move is reversible by moving the
    // file back — the token names the archived copy. The disposition rides in
    // `diff` because the two archive reasons revert differently: a
    // duplicate/trivial/poison file was never read into the store (restore is
    // free), while a "consumed" entry's content already lives in patterns —
    // restoring it re-feeds one duplicate reading, which the merge pass folds
    // (gate finding, 2026-07-13).
    crate::consolidation::autonomous::record_if_live(
        queue_dir,
        "drain-checkpoint",
        &path.to_string_lossy(),
        disposition,
        &format!("restore:{}", dest.to_string_lossy()),
        "dreaming::drain",
    );
    Ok(())
}

/// Render one queued checkpoint in the same one-block-per-unit shape as the
/// transcript turn blocks, so the model reads both as session evidence.
fn format_queue_block(q: &QueueEntry) -> String {
    fn push_bucket(out: &mut String, label: &str, items: &[String]) {
        if items.is_empty() {
            return;
        }
        let joined = items
            .iter()
            .map(|i| {
                const MAX: usize = 200;
                if i.chars().count() <= MAX {
                    i.clone()
                } else {
                    let mut t: String = i.chars().take(MAX).collect();
                    t.push('…');
                    t
                }
            })
            .collect::<Vec<_>>()
            .join("; ");
        out.push_str(&format!("  {label}: {joined}\n"));
    }

    let project = q
        .project_root
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    let mut s = format!(
        "─── queued-checkpoint session={} project={}─\n",
        q.session_id, project
    );
    push_bucket(&mut s, "WORKED", &q.insights.worked);
    push_bucket(&mut s, "DIDNT_WORK", &q.insights.didnt_work);
    push_bucket(&mut s, "GOTCHAS", &q.insights.gotchas);
    push_bucket(&mut s, "NOTES", &q.insights.notes);
    push_bucket(&mut s, "FEEDBACK", &q.insights.feedback);
    push_bucket(&mut s, "PENDING", &q.pending);
    s
}

pub struct DreamingModule<'a> {
    config: &'a Config,
    store: &'a Store,
}

impl<'a> DreamingModule<'a> {
    pub fn new(config: &'a Config, store: &'a Store) -> Self {
        Self { config, store }
    }

    /// Run only the SWS compression phase.
    ///
    /// Returns `(tokens_used, sessions_analyzed, patterns_extracted)`.
    pub async fn run_sws(
        &self,
        client: &ClaudeClient,
        budget: u64,
        tracer: &DreamTracer<'_>,
    ) -> Result<(u64, u64, u64)> {
        info!("SWS Phase: Compressing session data into structured learnings");
        tracer.note(
            TracePhase::Sws,
            EventKind::PhaseStart,
            "compressing session data into structured learnings",
        )?;

        // 1. Scan new sessions
        let projects_dir = expand_tilde(&self.config.ingestion.projects_dir);
        let (summaries, sessions_seen) = self.load_session_summaries()?;

        // 1b. Drain the ingest queue (Wave 1 item 5). Bookkeeping dispositions
        // — duplicate, redundant, trivial, poison — archive immediately; feed
        // entries ride this cycle's SWS prompt and archive only after the API
        // call succeeds, so a failed cycle redrives them next time.
        let queue_dir = self.store.path("dreams/ingest-queue");
        let (queue_entries, queue_poison) = scan_ingest_queue(&queue_dir);
        let drain = classify_queue_entries(queue_entries, QUEUE_FEED_CAP);
        let archive_date = Utc::now().format("%Y-%m-%d").to_string();
        let (mut n_duplicate, mut n_trivial) = (0usize, 0usize);
        for (path, reason) in &drain.archive {
            match *reason {
                "duplicate" => n_duplicate += 1,
                _ => n_trivial += 1,
            }
            if let Err(e) = archive_queue_file(path, &queue_dir, &archive_date, reason) {
                warn!("queue drain: cannot archive {}: {e:#}", path.display());
            }
        }
        for path in &queue_poison {
            if let Err(e) = archive_queue_file(path, &queue_dir, "_poison", "poison") {
                warn!("queue drain: cannot quarantine {}: {e:#}", path.display());
            }
        }

        // Build the one-line-per-unit preview dump now so we can attach
        // it as the payload of the SessionsScanned event (the "what" the
        // scanner actually saw). We re-use the same string below when
        // building the API prompt.
        // D1 (2026-05-01): dump now carries the actual user prompt + assistant
        // excerpt + tool names, instead of the old `topic_keywords` noun-salad.
        // Also tags every line with the project_id (D2) so the model can spot
        // cross-project regularities. Kept compact: one block per turn,
        // ~700 chars worst case → ~40 turns per 30KB cap.
        // The slice decides how much text goes in: transcripts take up to
        // three quarters of it, the queue the rest (bounded by its own cap).
        let dump_chars = sws_dump_char_budget(budget, 30_000 + QUEUE_DUMP_BUDGET);
        let transcript_cap = (dump_chars * 3 / 4).min(30_000);
        let mut dump = String::new();
        for s in &summaries {
            let correction_tag = if s.is_correction { " [CORRECTION]" } else { "" };
            let tools_str = if s.tool_names.is_empty() {
                String::new()
            } else {
                format!("  tools: {}\n", s.tool_names.join(", "))
            };
            dump.push_str(&format!(
                "─── session={} project={}{}─\n  USER: {}\n  ASSISTANT: {}\n{}",
                s.session_id,
                s.project_id,
                correction_tag,
                if s.user_text.is_empty() {
                    "<no text>".into()
                } else {
                    s.user_text.clone()
                },
                if s.assistant_excerpt.is_empty() {
                    format!("<{} chars, tool-only turn>", s.reply_length)
                } else {
                    s.assistant_excerpt.clone()
                },
                tools_str,
            ));
            if dump.len() > transcript_cap {
                dump.push_str("...(truncated)\n");
                break;
            }
        }

        // Queued checkpoints join the same dump under their own budget so a
        // deep backlog can't starve transcript signal. Only blocks that made
        // it into the prompt are archived as consumed later.
        let queue_dump_start = dump.len();
        let queue_cap = QUEUE_DUMP_BUDGET.min(dump_chars.saturating_sub(dump.len()));
        let mut queue_fed = 0usize;
        for (_path, q) in &drain.feed {
            if dump.len() - queue_dump_start > queue_cap {
                break;
            }
            dump.push_str(&format_queue_block(q));
            queue_fed += 1;
        }
        let fed = &drain.feed[..queue_fed];
        let queue_deferred = drain.deferred + (drain.feed.len() - queue_fed);

        let (dump_payload, dump_kind) = if dump.is_empty() {
            (None, None)
        } else {
            (Some(dump.clone()), Some("text"))
        };
        tracer.emit_with_payload(
            TracePhase::Sws,
            EventKind::SessionsScanned,
            format!(
                "{} new sessions → {} turn summaries",
                sessions_seen.len(),
                summaries.len()
            ),
            vec![format!("{}", projects_dir.display())],
            sessions_seen
                .iter()
                .map(|(sid, _)| format!("session:{sid}"))
                .collect(),
            dump_payload,
            dump_kind,
        )?;

        if queue_fed + n_duplicate + n_trivial + queue_poison.len() + queue_deferred > 0 {
            let mut drain_inputs = vec!["dreams/ingest-queue".to_string()];
            drain_inputs.extend(fed.iter().map(|(_, q)| format!("session:{}", q.session_id)));
            tracer.emit(
                TracePhase::Sws,
                EventKind::QueueDrained,
                format!(
                    "queue drain: {queue_fed} feeding this cycle, {n_duplicate} duplicate, \
                     {n_trivial} trivial, {} poison, {queue_deferred} still queued",
                    queue_poison.len()
                ),
                drain_inputs,
                vec![format!("dreams/ingest-queue/_processed/{archive_date}")],
            )?;
        }

        if summaries.is_empty() && queue_fed == 0 {
            info!(
                "SWS: no new sessions to consolidate (scanned {}), skipping API call",
                sessions_seen.len()
            );
            tracer.emit(
                TracePhase::Sws,
                EventKind::PhaseSkipped,
                "no new sessions to consolidate",
                vec![],
                vec!["dreams/processed.json".into()],
            )?;
            self.persist_processed(&sessions_seen)?;
            tracer.note(TracePhase::Sws, EventKind::PhaseEnd, "skipped")?;
            return Ok((0, sessions_seen.len() as u64, 0));
        }

        info!(
            "SWS: consolidating {} new sessions ({} turn summaries)",
            sessions_seen.len(),
            summaries.len()
        );

        let system_prompt = r#"You are a memory consolidation system for a software engineering AI assistant. Analyze session transcripts and extract reusable behavioral learnings.

The input is a sequence of turn-blocks. Each block contains:
  USER: <what the developer typed, truncated>
  ASSISTANT: <first text reply from the agent, truncated>
  tools: <names of tools the assistant invoked in this turn>
A `[CORRECTION]` tag on the session line marks turns that look like the user pushing back on the previous assistant action. Each block is also tagged with `project=<id>` — when you see the same behavior across multiple distinct projects, that is high-confidence evidence the pattern is general (not project-specific).
Blocks headed `queued-checkpoint` are different: they are end-of-session insight digests the developer's checkpoint system distilled (WORKED / DIDNT_WORK / GOTCHAS / NOTES / FEEDBACK / PENDING lines). Treat each bullet as a pre-distilled, high-signal learning from that session.

For each learning, output a JSON object with:
- pattern: one concise sentence describing an abstract, reusable insight (no file paths, variable names, or session-specific details). Refer to roles ("the user", "the agent"), not names.
- valence: "positive" (approach worked), "negative" (approach failed or was corrected), or "neutral" (observation)
- confidence: 0.0–1.0 (start at 0.5; raise only with multiple clear signals; cross-project repetition is one such signal)
- category: one of approach|tool-use|domain|user-preference|architecture

Prioritization rules:
1. Explicit user corrections ("no", "revert", "wrong", "stop doing X", `[CORRECTION]` tag) → always extract, confidence ≥ 0.85
2. Repeated failure on the same type of task → negative pattern, confidence 0.70–0.85
3. Novel successful approaches the assistant hasn't tried before → positive pattern, confidence 0.60–0.75
4. Behavior that recurs in ≥2 distinct projects → bump confidence by +0.10
5. Patterns that reinforce already-obvious behavior → skip
6. Session handoff boilerplate (/catchup, /core-dump, context summaries, "this session is continued from") → skip entirely

Skip: one-off incidents with no generalization value, trivia, transient errors, individual file-edit mechanics.
Output ONLY a JSON array of objects. No preamble, no commentary."#;

        let prompt =
            format!("Analyze the following session data and extract key learnings:\n\n{dump}");

        // Attach the full prompt body (system + user) as the event
        // payload so the dashboard can show the exact text we sent to
        // Claude — invaluable when the extracted patterns look wrong.
        let full_prompt_payload = format!("{system_prompt}\n\n---\n\n{prompt}");

        tracer.emit_with_payload(
            TracePhase::Sws,
            EventKind::ApiCall,
            format!(
                "model={}, prompt={} chars, max_tokens=4096, temp=0.3",
                self.config.budget.model,
                prompt.len()
            ),
            sessions_seen
                .iter()
                .map(|(sid, _)| format!("session:{sid}"))
                .collect(),
            vec![],
            Some(full_prompt_payload),
            Some("text"),
        )?;

        let response = client
            .analyze(
                system_prompt,
                &prompt,
                &self.config.budget.model,
                4096,
                0.3, // Low temperature for structured extraction
            )
            .await?;

        tracer.emit_with_payload(
            TracePhase::Sws,
            EventKind::ApiResponse,
            format!("tokens={}", response.tokens_used),
            vec![],
            vec![],
            Some(response.content.clone()),
            Some("text"),
        )?;

        // Parse the JSON code-block response into ExtractedPattern structs and
        // append them to dreams/patterns.json. The model wraps its output in
        // ```json … ``` fences; parse_json_codeblock handles that stripping.
        let now = Utc::now().to_rfc3339();

        // D2: derive the distinct project set from this batch's summaries —
        // attached to every pattern this cycle produces so cross-project
        // queries can later filter / colour by project.
        let mut batch_projects: Vec<String> = Vec::new();
        for s in &summaries {
            if !s.project_id.is_empty() && !batch_projects.contains(&s.project_id) {
                batch_projects.push(s.project_id.clone());
            }
        }
        for (_path, q) in fed {
            let project = q
                .project_root
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_string();
            if !project.is_empty() && !batch_projects.contains(&project) {
                batch_projects.push(project);
            }
        }

        // Queue-fed sessions join the provenance list under their contract id
        // (or the friendly id when the entry was written headless).
        let mut batch_source_sessions: Vec<String> =
            sessions_seen.iter().map(|(sid, _)| sid.clone()).collect();
        for (_path, q) in fed {
            let sid = q.id.clone().unwrap_or_else(|| q.session_id.clone());
            if !sid.is_empty() && !batch_source_sessions.contains(&sid) {
                batch_source_sessions.push(sid);
            }
        }

        let mut new_patterns: Vec<ExtractedPattern> = Vec::new();
        if let Some(json_str) = parse_json_codeblock(&response.content) {
            match serde_json::from_str::<Vec<RawPattern>>(&json_str) {
                Ok(raw) => {
                    for r in raw {
                        new_patterns.push(ExtractedPattern {
                            id: Uuid::new_v4().to_string(),
                            pattern: r.pattern,
                            valence: r.valence,
                            confidence: r.confidence,
                            category: r.category,
                            source_sessions: batch_source_sessions.clone(),
                            source_projects: batch_projects.clone(),
                            occurrences: 1,
                            first_seen: now.clone(),
                            last_seen: now.clone(),
                            occurrence_history: vec![now.clone()],
                            strength: r.confidence,
                            ease: default_ease(),
                            reactivations: 0,
                        });
                    }
                }
                Err(e) => warn!("SWS: pattern JSON parse failed: {e:#}"),
            }
        } else {
            let preview: String = response.content.chars().take(200).collect();
            warn!(
                "SWS: no JSON block found in API response — patterns not saved\n  response[:200]: {preview}"
            );
        }

        // Load existing patterns for deduplication and cap enforcement.
        let mut all: Vec<ExtractedPattern> = if self.store.exists("dreams/patterns.json") {
            self.store
                .read_json("dreams/patterns.json")
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        // Deduplicate: for patterns whose normalized text matches an existing entry,
        // increment the existing entry's occurrence count and update last_seen/sources
        // rather than silently dropping the new observation. This lets high-frequency
        // patterns accumulate signal across cycles instead of staying at occurrences=1.
        let now_str = now.clone();
        let mut existing_key_to_idx: HashMap<String, usize> = all
            .iter()
            .enumerate()
            .map(|(i, p)| (normalize_pattern(&p.pattern), i))
            .collect();

        let mut truly_new: Vec<ExtractedPattern> = Vec::new();
        let mut had_merges = false;
        for p in new_patterns {
            let key = normalize_pattern(&p.pattern);
            if let Some(&idx) = existing_key_to_idx.get(&key) {
                // Merge: bump occurrence counter and refresh last_seen.
                all[idx].occurrences += 1;
                all[idx].last_seen = now_str.clone();
                // D11 v2: append to the per-occurrence history, capped.
                all[idx].occurrence_history.push(now_str.clone());
                let len = all[idx].occurrence_history.len();
                if len > OCCURRENCE_HISTORY_CAP {
                    all[idx]
                        .occurrence_history
                        .drain(..(len - OCCURRENCE_HISTORY_CAP));
                }
                // Absorb confidence if this observation is more confident.
                if p.confidence > all[idx].confidence {
                    all[idx].confidence = p.confidence;
                }
                // Union the source sessions.
                for sid in &p.source_sessions {
                    if !all[idx].source_sessions.contains(sid) {
                        all[idx].source_sessions.push(sid.clone());
                    }
                }
                // D2: union the source projects too — lets a pattern accumulate
                // cross-project evidence over many cycles.
                for pid in &p.source_projects {
                    if !all[idx].source_projects.contains(pid) {
                        all[idx].source_projects.push(pid.clone());
                    }
                }
                had_merges = true;
            } else {
                existing_key_to_idx.insert(key, all.len() + truly_new.len());
                truly_new.push(p);
            }
        }
        let patterns_count = truly_new.len() as u64;

        if had_merges || !truly_new.is_empty() {
            all.extend(truly_new);
            // The 500-cap is enforced by the reinforcement pass (Wave 2 item 9),
            // which evicts by memory STRENGTH — a signal that ranks — not by the
            // saturated confidence value this used to sort on. SWS just records
            // what it learned; a cycle's post-phase trims the store.
            self.store.write_json("dreams/patterns.json", &all)?;
        }

        tracer.note(
            TracePhase::Sws,
            EventKind::PatternsExtracted,
            format!("{patterns_count} patterns extracted and saved"),
        )?;

        self.persist_processed(&sessions_seen)?;
        tracer.emit(
            TracePhase::Sws,
            EventKind::ProcessedStateUpdated,
            format!("+{} sessions marked processed", sessions_seen.len()),
            sessions_seen
                .iter()
                .map(|(sid, _)| format!("session:{sid}"))
                .collect(),
            vec!["dreams/processed.json".into()],
        )?;

        // Consumed queue entries archive only now — after the successful API
        // round — so a failed cycle redrives them. A crash between the API call
        // and this rename re-feeds an entry once. That costs a duplicate
        // reading of one checkpoint, which the merge pass folds back into a
        // single schema; losing a checkpoint by archiving it before the model
        // saw it would be unrecoverable, so the duplicate is the right way to
        // fail.
        let mut queue_consumed = 0usize;
        for (path, _q) in fed {
            match archive_queue_file(path, &queue_dir, &archive_date, "consumed") {
                Ok(()) => queue_consumed += 1,
                Err(e) => warn!(
                    "queue drain: cannot archive consumed {}: {e:#}",
                    path.display()
                ),
            }
        }
        if queue_consumed > 0 {
            tracer.note(
                TracePhase::Sws,
                EventKind::QueueDrained,
                format!("{queue_consumed} queued checkpoints consumed → _processed/{archive_date}/"),
            )?;
        }

        info!("SWS phase complete ({} tokens used)", response.tokens_used);
        tracer.note(TracePhase::Sws, EventKind::PhaseEnd, "complete")?;
        Ok((
            response.tokens_used,
            sessions_seen.len() as u64,
            patterns_count,
        ))
    }

    /// Scan projects and build short per-turn summaries from new sessions.
    /// Pure data-loading, no API calls.
    ///
    /// Returns `(summaries, sessions_seen)` where each entry in `sessions_seen`
    /// is `(session_id, current_file_size_bytes)`. The file size is stored in
    /// `ProcessedState` so sessions are re-scanned when new turns are appended.
    fn load_session_summaries(&self) -> Result<(Vec<SessionSummary>, Vec<(String, u64)>)> {
        let projects_dir = expand_tilde(&self.config.ingestion.projects_dir);
        let files = transcript::scan_interactive(&projects_dir)?;

        let processed: ProcessedState = if self.store.exists("dreams/processed.json") {
            self.store
                .read_json("dreams/processed.json")
                .unwrap_or_default()
        } else {
            ProcessedState::default()
        };

        let max_sessions = self.config.ingestion.max_sessions_per_scan as usize;
        let mut summaries = Vec::new();
        let mut sessions_seen: Vec<(String, u64)> = Vec::new();
        let mut scanned = 0usize;

        for file in &files {
            if scanned >= max_sessions {
                break;
            }
            // Re-scan only if the file has grown since last processing.
            // A size of 0 means we can't stat the file — include it to be safe.
            let current_size = std::fs::metadata(&file.path).map(|m| m.len()).unwrap_or(0);
            let last_size = processed
                .sessions
                .get(&file.session_id)
                .copied()
                .unwrap_or(0);
            if last_size > 0 && current_size <= last_size {
                continue;
            }

            let entries = match transcript::read_transcript(&file.path) {
                Ok(e) => e,
                Err(e) => {
                    warn!(
                        "skipping unreadable transcript {}: {e:#}",
                        file.path.display()
                    );
                    continue;
                }
            };

            // D2: project_id = the leaf folder name, e.g.
            // "/Users/x/.claude/projects/-Users-alcatraz-Code-i-dream/abc.jsonl"
            // → "-Users-alcatraz-Code-i-dream".
            let project_id = file
                .project_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown")
                .to_string();

            // Use the existing ExecutionUnit pipeline for the
            // metadata fields metacog already curates (is_correction,
            // tool_count, reply_length). D1 also walks `entries` directly
            // to pair raw user text with the next assistant reply so SWS
            // sees something the model can actually reason over.
            let units = transcript::into_execution_units(&entries, &file.session_id);

            // Build an ordered list of (user_text, assistant_excerpt, tool_names)
            // by walking entries: each User block is paired with the immediately
            // following Assistant block.
            let pairs = build_turn_pairs(&entries);
            for (i, unit) in units.into_iter().enumerate() {
                let (user_text, assistant_excerpt, tool_names) =
                    pairs.get(i).cloned().unwrap_or_default();
                summaries.push(SessionSummary {
                    session_id: file.session_id.clone(),
                    project_id: project_id.clone(),
                    user_text,
                    assistant_excerpt,
                    tool_names,
                    is_correction: unit.input.is_correction,
                    reply_length: unit.output.message_length,
                });
            }
            sessions_seen.push((file.session_id.clone(), current_size));
            scanned += 1;
        }

        Ok((summaries, sessions_seen))
    }

    fn persist_processed(&self, sessions: &[(String, u64)]) -> Result<()> {
        if sessions.is_empty() {
            return Ok(());
        }
        let mut state: ProcessedState = if self.store.exists("dreams/processed.json") {
            self.store
                .read_json("dreams/processed.json")
                .unwrap_or_default()
        } else {
            ProcessedState::default()
        };
        for (sid, size) in sessions {
            state.sessions.insert(sid.clone(), *size);
        }
        self.store.write_json("dreams/processed.json", &state)?;
        Ok(())
    }

    /// Run only the REM creative recombination phase.
    ///
    /// Returns `(tokens_used, associations_stored)`.
    /// Skips (returning `(0, 0)`) if no patterns have been accumulated yet —
    /// sending a blank prompt to Opus wastes tokens and produces no signal.
    pub async fn run_rem(
        &self,
        client: &ClaudeClient,
        budget: u64,
        tracer: &DreamTracer<'_>,
    ) -> Result<(u64, u64)> {
        info!("REM Phase: Exploring creative associations");
        tracer.note(
            TracePhase::Rem,
            EventKind::PhaseStart,
            "exploring creative associations",
        )?;

        // Gate: skip if there are no accumulated patterns to reason over.
        // Before this check existed every REM cycle burned Opus tokens on a
        // literal placeholder prompt — the model complained each time.
        let all_patterns: Vec<ExtractedPattern> = if self.store.exists("dreams/patterns.json") {
            self.store
                .read_json("dreams/patterns.json")
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        if all_patterns.is_empty() {
            info!("REM Phase: no patterns accumulated yet, skipping");
            tracer.note(
                TracePhase::Rem,
                EventKind::PhaseSkipped,
                "no patterns available — run more SWS cycles first",
            )?;
            tracer.note(TracePhase::Rem, EventKind::PhaseEnd, "skipped")?;
            return Ok((0, 0));
        }

        // Serialize the store into a compact line-per-lesson digest the model
        // can reference by ID, capped at 50 lines to bound tokens.
        //
        // The cap is why this reads SCHEMAS (Wave 2 item 8) and not raw
        // patterns: at 2.16 rewordings per lesson, a top-50-by-confidence
        // window over the episodic store spent most of its slots on near-
        // copies of a handful of lessons — REM was recombining a lesson with
        // itself, which is why 293 of 300 associations came back "promotable".
        // Schemas give 50 DISTINCT lessons, ranked by weight of evidence
        // (how often a lesson was actually observed) rather than by the
        // confidence of a single assertion. Falls back to raw patterns when
        // the merge has not run yet.
        // The phase slice can lower the cap below 50 so the call fits.
        let max_patterns_for_rem = rem_schema_budget(budget, 50);
        let schemas = crate::consolidation::schemas::load_schemas(self.store);

        let pattern_digest: String = if !schemas.is_empty() {
            info!(
                "REM: reasoning over {} consolidated schemas (from {} episodic patterns)",
                schemas.len(),
                all_patterns.len()
            );
            schemas
                .iter()
                .take(max_patterns_for_rem)
                .map(|s| {
                    format!(
                        "[{}] ({}, valence={}, conf={:.2}, seen {}×): {}",
                        s.id, s.category, s.valence, s.confidence, s.occurrences, s.text
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            let mut sorted_patterns: Vec<&ExtractedPattern> = all_patterns.iter().collect();
            sorted_patterns.sort_by(|a, b| {
                b.confidence
                    .partial_cmp(&a.confidence)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            sorted_patterns.truncate(max_patterns_for_rem);
            sorted_patterns
                .iter()
                .map(|p| {
                    format!(
                        "[{}] ({}, valence={}, conf={:.2}): {}",
                        p.id, p.category, p.valence, p.confidence, p.pattern
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };

        let system_prompt = r#"You are in creative association mode for an AI assistant's memory system. Find non-obvious connections between behavioral patterns across sessions and domains.

For each connection, output a JSON object with:
- patterns_linked: [id1, id2, ...] — exact IDs from the input (link 2–4 patterns per connection)
- hypothesis: one sentence describing what the connection reveals about underlying behavior
- confidence: 0.0–1.0 (be honest; unexpected connections rarely exceed 0.6)
- actionable: true if the hypothesis suggests a concrete behavioral change
- suggested_rule: if actionable, a specific directive in the form "Always X when Y" or "Avoid X unless Z"

Look for:
- Cross-domain structural similarities (same mistake recurring in different areas)
- Temporal degradation (approaches that work initially but fail under complexity)
- Contradiction pairs (two patterns that conflict and need reconciliation)

Skip obvious connections between directly-related patterns. If no genuine connection exists, return [].
Output ONLY a JSON array. No commentary."#;

        // Rules Claude already loads every session. A suggested rule that says
        // the same thing adds nothing, so REM is told to leave it unactionable.
        let standing = standing_rule_titles();
        let standing_note = if standing.is_empty() {
            String::new()
        } else {
            format!(
                "\n\nClaude already follows these standing rules every session. If a suggested_rule would restate one of them, even in other words, set actionable to false and omit suggested_rule:\n- {}",
                standing.join("\n- ")
            )
        };
        let prompt = format!(
            "Find creative connections between these patterns:\n\n{pattern_digest}{standing_note}"
        );

        let full_prompt_payload = format!("{system_prompt}\n\n---\n\n{prompt}");

        let digest_lines = pattern_digest.lines().count();
        // Name the file the digest was actually built from — the dashboard turns
        // these into lineage chips, so a stale path opens the wrong evidence.
        let digest_source = if schemas.is_empty() {
            "dreams/patterns.json"
        } else {
            crate::consolidation::schemas::SCHEMAS_PATH
        };
        tracer.emit_with_payload(
            TracePhase::Rem,
            EventKind::ApiCall,
            format!(
                "model={} (heavy), {} {}/{} (capped), max_tokens=4096, temp=0.9",
                self.config.budget.model_heavy,
                if schemas.is_empty() {
                    "patterns"
                } else {
                    "schemas"
                },
                digest_lines,
                if schemas.is_empty() {
                    all_patterns.len()
                } else {
                    schemas.len()
                }
            ),
            vec![digest_source.to_string()],
            vec![],
            Some(full_prompt_payload),
            Some("text"),
        )?;

        let response = client
            .analyze(
                system_prompt,
                &prompt,
                &self.config.budget.model_heavy, // Use stronger model for creative work
                4096,
                0.9, // High temperature for creative association
            )
            .await?;

        tracer.emit_with_payload(
            TracePhase::Rem,
            EventKind::ApiResponse,
            format!("tokens={}", response.tokens_used),
            vec![],
            vec![],
            Some(response.content.clone()),
            Some("text"),
        )?;

        // Parse and persist associations.
        let mut new_assocs: Vec<Association> = Vec::new();
        if let Some(json_str) = parse_json_codeblock(&response.content) {
            match serde_json::from_str::<Vec<RawAssociation>>(&json_str) {
                Ok(raw) => {
                    for r in raw {
                        new_assocs.push(Association {
                            id: Uuid::new_v4().to_string(),
                            // The model links what it was shown (schema ids),
                            // but this field is resolved against patterns.json
                            // downstream — translate back to episodic ids.
                            patterns_linked: crate::consolidation::schemas::resolve_to_episodic_ids(
                                &r.patterns_linked,
                                &schemas,
                            ),
                            hypothesis: r.hypothesis,
                            confidence: r.confidence,
                            actionable: r.actionable,
                            suggested_rule: r.suggested_rule,
                            promoted: false,
                            dismissed: false,
                            auto_intention_id: None,
                            patterns_linked_stable: Vec::new(),
                            last_seen: Some(Utc::now()),
                            covered_by: None,
                        });
                    }
                }
                Err(e) => warn!("REM: association JSON parse failed: {e:#}"),
            }
        } else {
            // Retry once with a direct "return JSON only" prompt. This
            // recovers the ~3.6% of REM calls where the model wraps
            // valid associations in prose without a code fence.
            warn!("REM: no JSON block in first response, retrying with extraction prompt");
            let extract_prompt = format!(
                "The following text contains association data. Extract ONLY the JSON array \
                 from it. Output nothing but the raw JSON array, no markdown fences, no \
                 commentary.\n\n{}",
                &response.content
            );
            match client
                .analyze(
                    "Extract the JSON array from the text. Output ONLY valid JSON.",
                    &extract_prompt,
                    &self.config.budget.model,
                    4096,
                    0.0,
                )
                .await
            {
                Ok(retry_resp) => {
                    if let Some(json_str) = parse_json_codeblock(&retry_resp.content) {
                        match serde_json::from_str::<Vec<RawAssociation>>(&json_str) {
                            Ok(raw) => {
                                info!("REM: retry recovered {} associations", raw.len());
                                for r in raw {
                                    new_assocs.push(Association {
                                        id: Uuid::new_v4().to_string(),
                                        patterns_linked:
                                            crate::consolidation::schemas::resolve_to_episodic_ids(
                                                &r.patterns_linked,
                                                &schemas,
                                            ),
                                        hypothesis: r.hypothesis,
                                        confidence: r.confidence,
                                        actionable: r.actionable,
                                        suggested_rule: r.suggested_rule,
                                        promoted: false,
                                        dismissed: false,
                                        auto_intention_id: None,
                                        patterns_linked_stable: Vec::new(),
                                        last_seen: Some(Utc::now()),
                                        covered_by: None,
                                    });
                                }
                            }
                            Err(e) => warn!("REM: retry parse also failed: {e:#}"),
                        }
                    } else {
                        let preview: String = response.content.chars().take(200).collect();
                        warn!("REM: retry also produced no JSON\n  original[:200]: {preview}");
                    }
                }
                Err(e) => warn!("REM: retry API call failed: {e:#}"),
            }
        }

        let assoc_count = new_assocs.len() as u64;
        let mut stored = 0;
        if assoc_count > 0 {
            let mut all: Vec<Association> = if self.store.exists("dreams/associations.json") {
                self.store
                    .read_json("dreams/associations.json")
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

            let threshold = self.config.modules.dreaming.wake_promotion_threshold;
            let dropped;
            (stored, dropped) = store_associations(&mut all, new_assocs, threshold);
            let now = Utc::now().to_rfc3339();
            for a in &dropped {
                self.store.append_jsonl(
                    crate::consolidation::reinforce::ASSOC_ARCHIVE,
                    &serde_json::json!({ "archived_at": now, "reason": "store full", "association": a }),
                )?;
            }
            self.store.write_json("dreams/associations.json", &all)?;
        }

        tracer.note(
            TracePhase::Rem,
            EventKind::AssociationsFound,
            format!("{assoc_count} associations found, {stored} stored"),
        )?;

        info!("REM phase complete ({} tokens used)", response.tokens_used);
        tracer.note(TracePhase::Rem, EventKind::PhaseEnd, "complete")?;
        Ok((response.tokens_used, stored))
    }

    /// Run only the Wake integration phase.
    ///
    /// Promotes high-confidence, actionable associations to `dreams/insights.md`
    /// and marks them as promoted in `dreams/associations.json` so they aren't
    /// re-emitted on the next cycle.
    ///
    /// Returns `(tokens_used, insights_promoted)`. The only model call asks a
    /// small model whether a new rule repeats a standing one, and a night with
    /// no new rule makes none.
    pub async fn run_wake(
        &self,
        client: &ClaudeClient,
        _budget: u64,
        tracer: &DreamTracer<'_>,
    ) -> Result<(u64, u64)> {
        info!("Wake Phase: Verifying and promoting insights");
        tracer.note(
            TracePhase::Wake,
            EventKind::PhaseStart,
            "verifying and promoting insights",
        )?;

        // Load all associations, find those that are:
        //   - not yet promoted
        //   - actionable (user can act on the rule)
        //   - confidence ≥ threshold (configurable; default 0.5 — low bar since
        //     insights.md is human-readable, not machine-executed)
        let threshold = self.config.modules.dreaming.wake_promotion_threshold;

        let mut all_assocs: Vec<Association> = if self.store.exists("dreams/associations.json") {
            self.store
                .read_json("dreams/associations.json")
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // Apply feedback that arrived since the last wake: upvotes add 0.05,
        // downvotes take 0.10 and un-promote. Each vote applies once; the
        // watermark is what stops a single correction compounding every pass.
        if self.store.exists("dreams/insight-feedback.jsonl") {
            let state: WakeFeedbackState = self
                .store
                .read_json(WAKE_FEEDBACK_STATE)
                .unwrap_or_default();
            let content = std::fs::read_to_string(self.store.path("dreams/insight-feedback.jsonl"))
                .unwrap_or_default();
            let (applied, watermark) = apply_wake_feedback(&mut all_assocs, &content, state.watermark);
            if applied > 0 {
                self.store.write_json("dreams/associations.json", &all_assocs)?;
                info!("Wake: applied {applied} new feedback vote(s)");
            }
            if watermark != state.watermark {
                self.store
                    .write_json(WAKE_FEEDBACK_STATE, &WakeFeedbackState { watermark })?;
            }
        }

        // Governed forgetting (Wave 2 item 11): a gap-claim reality has already
        // resolved must not be promoted or re-surfaced. Dismiss any association
        // a resolution overtakes, and record each retirement once in the
        // forgotten ledger — the single writer of that file.
        let resolutions = crate::modules::grounding::load_resolutions(self.store);
        // Pre-images for the janitor ledger (docs/25 item 12): the removed
        // association rides in the record, so the revert is a re-insert.
        let assoc_pre_image: HashMap<String, String> = all_assocs
            .iter()
            .map(|a| (a.id.clone(), serde_json::to_string(a).unwrap_or_default()))
            .collect();
        let forgotten =
            crate::consolidation::forgetting::govern_associations(&mut all_assocs, &resolutions, Utc::now());
        for f in &forgotten {
            self.store.append_jsonl("dreams/forgotten.jsonl", f)?;
            crate::consolidation::autonomous::record_if_live(
                &self.store.path(""),
                "forget-association",
                &f.id,
                assoc_pre_image.get(&f.id).map(String::as_str).unwrap_or(""),
                "reinsert:dreams/associations.json",
                "dreaming::wake-govern",
            );
        }
        // Grounding is only watchable if it reports the no-op case too — a
        // filter that logs nothing when it forgets nothing is
        // indistinguishable from one that never ran (the UNCONFIRMED caveat
        // carried since 2026-07-16; this unconditional note is its closure
        // path: one observed cycle proves live behavior either way).
        tracer.note(
            TracePhase::Wake,
            EventKind::InsightsPromoted,
            format!(
                "grounding: {} association(s) checked against {} resolution(s), {} forgotten (governed)",
                // govern_associations soft-retires IN PLACE (the slice keeps
                // its rows), so the container length already counts the
                // forgotten (validation MINOR-3: adding them double-counted).
                all_assocs.len(),
                resolutions.len(),
                forgotten.len()
            ),
        )?;

        // B3: interventions ride the same wake governance. Non-fatal (gate
        // M3) and the note is unconditional either way (gate m4).
        let b3_note = match govern_interventions_pass(&self.store) {
            Ok(note) => note,
            Err(e) => {
                warn!("B3 interventions pass failed: {e:#}");
                format!("interventions: pass FAILED ({e:#})")
            }
        };
        tracer.note(TracePhase::Wake, EventKind::InsightsPromoted, b3_note)?;

        // Graduation-yield SLO (docs/25 item 14): when the last two judged
        // reviews both yielded under the floor, WAKE stops generating new
        // candidates and only lets bypass-confidence ones through — the
        // system spends less while yield is low, rather than more. The
        // verdict is recomputed from the outcome ledger every cycle, so a
        // recovering review clears it with no separate exit path.
        let yield_state = crate::consolidation::yield_slo::evaluate(self.store);
        if yield_state.maintenance {
            info!(
                "Wake: MAINTENANCE mode — graduation yield {:?} under {} for {} reviews; only ≥{} confidence promotes",
                yield_state.judged_window,
                crate::consolidation::yield_slo::YIELD_FLOOR,
                yield_state.judged_window.len(),
                crate::consolidation::yield_slo::MAINTENANCE_BYPASS_CONFIDENCE,
            );
            tracer.note(
                TracePhase::Wake,
                EventKind::PhaseStart,
                format!(
                    "maintenance mode: yield window {:?} under SLO floor",
                    yield_state.judged_window
                ),
            )?;
        }

        // Collect candidates by cloning so we can mutate all_assocs afterward
        // without fighting the borrow checker. D3 v1: filter dismissed too.
        let mut candidates: Vec<Association> = all_assocs
            .iter()
            .filter(|a| promotable(a, threshold, yield_state.maintenance))
            .cloned()
            .collect();
        let live: Vec<Intention> = match self.store.read_jsonl::<Intention>("intentions/registry.jsonl") {
            Ok(rules) => {
                let now = Utc::now();
                rules.into_iter().filter(|i| i.expires > now && i.fire_count < i.max_fires).collect()
            }
            Err(e) => {
                // Without the live rules every candidate looks new, so they wait.
                warn!("Wake: rule registry unreadable, promoting nothing: {e:#}");
                candidates.clear();
                Vec::new()
            }
        };
        let rule_expiry =
            Utc::now() + chrono::Duration::days(self.config.modules.prospective.default_expiry_days as i64);
        // A vote or a fresh sighting can reopen an association whose own rule is
        // still live. That is neither a new rule nor a repeat, so it waits.
        candidates.retain(|c| !live.iter().any(|i| rule_origin(i) == c.id));
        let standing = standing_rules();
        let (mut candidates, mut covered) = settle_repeats(candidates, &live, &all_assocs, &standing);
        let mut tokens = 0;
        match said_by_standing_rules(client, &candidates, &standing).await {
            Ok((said, used)) => {
                tokens = used;
                candidates.retain(|c| !said.contains(&c.id));
                covered.extend(said.into_iter().map(|id| (id, STANDING_RULES.to_string())));
            }
            // A rule let through costs a line of context; one held back by a
            // failed call would be lost, so they all go on.
            Err(e) => {
                warn!("Wake: could not compare new rules with the standing ones: {e:#}");
                tracer.note(TracePhase::Wake, EventKind::InsightsPromoted, "new rules not compared with the standing ones by meaning")?;
            }
        }
        if !covered.is_empty() {
            for a in all_assocs.iter_mut() {
                if let Some(by) = covered.get(&a.id) {
                    a.covered_by = Some(by.clone());
                }
            }
            self.store.write_json("dreams/associations.json", &all_assocs)?;
            // Dreaming the same thing again is evidence for the rule that says it,
            // unless the owner has voted that rule down.
            let voted_down: HashSet<&str> =
                all_assocs.iter().filter(|a| a.dismissed || !a.promoted).map(|a| a.id.as_str()).collect();
            let again: HashSet<&str> =
                covered.values().map(String::as_str).filter(|by| !voted_down.contains(by)).collect();
            crate::modules::prospective::ProspectiveModule::new(self.config, self.store)
                .renew(&again, rule_expiry)?;
            let standing = covered.values().filter(|by| *by == STANDING_RULES).count();
            let note = format!(
                "{} repeat(s) held back: {} of a live rule, {standing} of a standing rule",
                covered.len(),
                covered.len() - standing
            );
            info!("Wake: {note}");
            tracer.note(TracePhase::Wake, EventKind::InsightsPromoted, note)?;
        }

        let promoted_count = candidates.len() as u64;

        if promoted_count > 0 {
            // D7 (2026-05-01): load patterns once so promoted insights can
            // cite their evidence (pattern texts, source projects, session
            // count). Patterns are typically <500 entries — cheap to load.
            let all_patterns: Vec<ExtractedPattern> = if self.store.exists("dreams/patterns.json") {
                self.store
                    .read_json("dreams/patterns.json")
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let pattern_by_id: HashMap<&str, &ExtractedPattern> =
                all_patterns.iter().map(|p| (p.id.as_str(), p)).collect();

            // Build the markdown block to append.
            let timestamp = Utc::now().format("%Y-%m-%d %H:%M UTC");
            let mut block = format!("\n\n## Wake Cycle — {timestamp}\n\n");
            for assoc in &candidates {
                block.push_str(&format!(
                    "### Insight (conf={:.2})\n> {}\n\n",
                    assoc.confidence, assoc.hypothesis
                ));
                if let Some(rule) = &assoc.suggested_rule {
                    block.push_str(&format!("**Rule:** {rule}\n\n"));
                }

                // D7: enrich with evidence chips from the linked patterns.
                // Falls back to the bare id list when a pattern can't be
                // resolved (legacy data, deleted pattern, etc.).
                if !assoc.patterns_linked.is_empty() {
                    let mut resolved_quotes: Vec<String> = Vec::new();
                    let mut all_projects: Vec<String> = Vec::new();
                    let mut all_sessions: Vec<String> = Vec::new();
                    for pid in &assoc.patterns_linked {
                        if let Some(p) = pattern_by_id.get(pid.as_str()) {
                            let quote = if p.pattern.chars().count() > 140 {
                                let mut q: String = p.pattern.chars().take(140).collect();
                                q.push('…');
                                q
                            } else {
                                p.pattern.clone()
                            };
                            resolved_quotes.push(format!("- _Pattern_: \"{}\"", quote));
                            for proj in &p.source_projects {
                                if !all_projects.contains(proj) {
                                    all_projects.push(proj.clone());
                                }
                            }
                            for sid in &p.source_sessions {
                                if !all_sessions.contains(sid) {
                                    all_sessions.push(sid.clone());
                                }
                            }
                        }
                    }
                    if !resolved_quotes.is_empty() {
                        block.push_str("**Evidence:**\n");
                        for q in &resolved_quotes {
                            block.push_str(q);
                            block.push('\n');
                        }
                        if !all_projects.is_empty() {
                            block.push_str(&format!(
                                "- _Projects_ ({}): {}\n",
                                all_projects.len(),
                                all_projects.join(", ")
                            ));
                        }
                        if !all_sessions.is_empty() {
                            // Sessions can be many — just count + show first 3 prefixes.
                            let preview: Vec<String> = all_sessions
                                .iter()
                                .take(3)
                                .map(|s| s.chars().take(8).collect())
                                .collect();
                            let suffix = if all_sessions.len() > 3 {
                                format!(", +{} more", all_sessions.len() - 3)
                            } else {
                                String::new()
                            };
                            block.push_str(&format!(
                                "- _Sessions_ ({}): {}{}\n",
                                all_sessions.len(),
                                preview.join(", "),
                                suffix
                            ));
                        }
                        block.push('\n');
                    } else {
                        // Unresolved fallback — preserve the legacy line so old
                        // consumers (Insights tab parser) still see something.
                        block.push_str(&format!(
                            "_Patterns: {}_\n\n",
                            assoc.patterns_linked.join(", ")
                        ));
                    }
                }
                block.push_str("---\n");
            }

            // Append to insights.md, creating the file with a header if new.
            let insights_path = self.store.path("dreams/insights.md");
            let header =
                "# Dream Insights\n\n_High-confidence associations promoted by the Wake phase._\n";
            let existing = if insights_path.exists() {
                std::fs::read_to_string(&insights_path).unwrap_or_default()
            } else {
                header.to_string()
            };
            let full = format!("{existing}{block}");

            // Rotate: if insights.md exceeds 100KB, keep only the last 15 Wake
            // cycles to prevent unbounded growth. Archive the rest.
            const MAX_INSIGHTS_BYTES: usize = 100_000;
            const KEEP_CYCLES: usize = 15;
            let content = if full.len() > MAX_INSIGHTS_BYTES {
                let sections: Vec<&str> = full.split("\n## Wake Cycle").collect();
                if sections.len() > KEEP_CYCLES + 1 {
                    // Archive older content
                    let archive_path = self.store.path("dreams/insights-archive.md");
                    let archived: Vec<&str> =
                        sections[1..=(sections.len() - KEEP_CYCLES - 1)].to_vec();
                    let archive_content = archived
                        .iter()
                        .map(|s| format!("\n## Wake Cycle{s}"))
                        .collect::<String>();
                    let prev_archive = if archive_path.exists() {
                        std::fs::read_to_string(&archive_path).unwrap_or_default()
                    } else {
                        String::new()
                    };
                    std::fs::write(&archive_path, format!("{prev_archive}{archive_content}"))?;
                    info!(
                        "Wake: archived {} old cycles to insights-archive.md",
                        archived.len()
                    );

                    // Keep header + last N cycles
                    let kept: Vec<&str> = sections[(sections.len() - KEEP_CYCLES)..].to_vec();
                    let kept_content = kept
                        .iter()
                        .map(|s| format!("\n## Wake Cycle{s}"))
                        .collect::<String>();
                    format!("{header}{kept_content}")
                } else {
                    full
                }
            } else {
                full
            };
            std::fs::write(&insights_path, content)?;

            // Mark promoted in the persisted associations array.
            let promoted_ids: HashSet<&str> = candidates.iter().map(|a| a.id.as_str()).collect();
            for assoc in all_assocs.iter_mut() {
                if promoted_ids.contains(assoc.id.as_str()) {
                    assoc.promoted = true;
                }
            }
            self.store
                .write_json("dreams/associations.json", &all_assocs)?;

            info!("Wake: promoted {promoted_count} insights to dreams/insights.md");

            // Wire promoted actionable insights into the prospective module
            // as Context-trigger intentions. This is the bridge that feeds
            // the intention matching engine — without it, the prospective
            // module's registry stays empty forever.
            let mut intentions_created = 0u32;
            for assoc in all_assocs.iter() {
                if !promoted_ids.contains(assoc.id.as_str()) {
                    continue;
                }
                let rule = match &assoc.suggested_rule {
                    Some(r) if !r.is_empty() && assoc.actionable => r,
                    _ => continue,
                };
                // The trigger needs two matches, so two topic words at least.
                let keywords = wake_keywords(rule);
                if keywords.len() < 2 {
                    continue;
                }

                let intention = Intention {
                    id: Uuid::new_v4().to_string(),
                    trigger: Trigger::Context {
                        keywords,
                        min_keyword_matches: 2,
                    },
                    action: Action {
                        message: rule.clone(),
                        priority: if assoc.confidence >= 0.8 {
                            Priority::High
                        } else {
                            Priority::Medium
                        },
                        source: format!("dream-wake:{}", assoc.id),
                    },
                    created: Utc::now(),
                    expires: rule_expiry,
                    fire_count: 0,
                    max_fires: 5,
                    last_fired: None,
                };
                if let Err(e) = self
                    .store
                    .append_jsonl("intentions/registry.jsonl", &intention)
                {
                    warn!("Wake: failed to create intention: {e:#}");
                } else {
                    intentions_created += 1;
                }
            }
            if intentions_created > 0 {
                info!("Wake: created {intentions_created} prospective intentions");
                crate::modules::prospective::ProspectiveModule::new(self.config, self.store)
                    .enforce_active_cap()?;
            }
        } else {
            info!("Wake: no new promotable associations");
        }

        tracer.note(
            TracePhase::Wake,
            EventKind::InsightsPromoted,
            format!("{promoted_count} insights promoted to dreams/insights.md"),
        )?;

        tracer.note(TracePhase::Wake, EventKind::PhaseEnd, "complete")?;
        Ok((tokens, promoted_count))
    }
}

/// How long a queued item may wait for the usual three new sessions before it
/// earns a cycle by itself. Half the queue's 48h limit, so one nightly run
/// always falls between the two.
const QUEUE_WAIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

impl<'a> Module for DreamingModule<'a> {
    fn should_run(&self) -> Result<bool> {
        if !self.config.modules.dreaming.enabled {
            return Ok(false);
        }

        // Gate: only run if there are new/changed sessions to process.
        // Scan session files and compare sizes against processed state.
        let projects_dir = expand_tilde(&self.config.ingestion.projects_dir);
        let files = match transcript::scan_interactive(&projects_dir) {
            Ok(f) => f,
            Err(_) => return Ok(false),
        };

        let processed: ProcessedState = if self.store.exists("dreams/processed.json") {
            self.store
                .read_json("dreams/processed.json")
                .unwrap_or_default()
        } else {
            ProcessedState::default()
        };

        let min_new = self.config.modules.dreaming.min_sessions_since_last as usize;
        let mut new_count = 0usize;
        for file in &files {
            let current_size = std::fs::metadata(&file.path).map(|m| m.len()).unwrap_or(0);
            let last_size = processed
                .sessions
                .get(&file.session_id)
                .copied()
                .unwrap_or(0);
            if last_size == 0 || current_size > last_size {
                new_count += 1;
                if new_count >= min_new {
                    return Ok(true);
                }
            }
        }

        // The queue is read inside this cycle, so a quiet stretch must not
        // leave a queued item waiting for sessions that are not coming.
        let queued = crate::modules::registry::oldest_child_age(&self.store.path("dreams/ingest-queue"));
        if queued.is_some_and(|age| age >= QUEUE_WAIT_LIMIT) {
            info!(
                "Dreaming: only {} new sessions (need {}), running for a queued item",
                new_count, min_new
            );
            return Ok(true);
        }

        info!(
            "Dreaming: only {} new sessions (need {}), skipping cycle",
            new_count, min_new
        );
        Ok(false)
    }

    async fn run(&self, client: &ClaudeClient, budget: u64) -> Result<u64> {
        // One tracer per cycle — file is created lazily on first emit.
        let tracer = DreamTracer::new(self.store);
        tracer.emit(
            TracePhase::Init,
            EventKind::CycleStart,
            format!("3-phase consolidation, budget={budget} tokens"),
            vec![],
            vec![tracer.trace_rel_path().to_string()],
        )?;

        let mut total_tokens = 0u64;
        let slices = PhaseBudgets::split(budget);
        let mut sessions_analyzed = 0u64;
        let mut patterns_extracted = 0u64;
        let mut associations_found = 0u64;
        let mut insights_promoted = 0u64;

        // Phase 1: SWS
        if self.config.modules.dreaming.sws_enabled && slices.sws > 0 {
            let (tokens, sessions, patterns) = self.run_sws(client, slices.sws, &tracer).await?;
            total_tokens += tokens;
            sessions_analyzed = sessions;
            patterns_extracted = patterns;
        } else {
            tracer.note(
                TracePhase::Sws,
                EventKind::PhaseSkipped,
                "disabled in config or budget exhausted",
            )?;
        }

        // Merge pass (Wave 2 item 8) — fold this cycle's fresh patterns into
        // schemas before REM reads them, so REM reasons over distinct lessons
        // ranked by weight of evidence rather than over rewordings. Cheap,
        // deterministic, no API budget. A failure here is not fatal: REM falls
        // back to raw patterns.
        match crate::consolidation::schemas::rebuild_schemas(self.store) {
            Ok(report) => {
                info!(
                    "Merge pass: {} patterns → {} schemas ({} collapsed, redundancy {:.2}, largest {}×)",
                    report.patterns,
                    report.schemas,
                    report.collapsed,
                    report.redundancy_ratio(),
                    report.largest
                );
                tracer.note(
                    TracePhase::Sws,
                    EventKind::PatternsMerged,
                    format!(
                        "{} patterns → {} schemas ({} rewordings collapsed, redundancy {:.2})",
                        report.patterns,
                        report.schemas,
                        report.collapsed,
                        report.redundancy_ratio()
                    ),
                )?;
            }
            Err(e) => warn!("Merge pass failed (REM falls back to raw patterns): {e:#}"),
        }

        // Phase 2: REM
        if self.config.modules.dreaming.rem_enabled && slices.rem > 0 {
            let (tokens, assocs) = self.run_rem(client, slices.rem, &tracer).await?;
            total_tokens += tokens;
            associations_found = assocs;
        } else {
            tracer.note(
                TracePhase::Rem,
                EventKind::PhaseSkipped,
                "disabled in config or budget exhausted",
            )?;
        }

        // Phase 3: Wake
        if self.config.modules.dreaming.wake_enabled && slices.wake > 0 {
            let (tokens, promoted) = self.run_wake(client, slices.wake, &tracer).await?;
            total_tokens += tokens;
            insights_promoted = promoted;
        } else {
            tracer.note(
                TracePhase::Wake,
                EventKind::PhaseSkipped,
                skip_reason(self.config.modules.dreaming.wake_enabled, total_tokens, budget),
            )?;
        }

        // D1 assay: a mechanical panel over what this cycle left behind.
        // Store-read failures degrade to an empty panel — the assay never
        // blocks the journal write it rides on.
        let assay = {
            let patterns: Vec<ExtractedPattern> = self
                .store
                .read_json("dreams/patterns.json")
                .unwrap_or_default();
            let mut panel =
                crate::consolidation::assay::assay_patterns(&patterns, total_tokens, budget);
            crate::consolidation::assay::assay_queue(
                &mut panel,
                &self.store.path("dreams/ingest-queue"),
            );
            panel
        };

        // Record dream in journal with real counts.
        let entry = DreamEntry {
            id: Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            phase: "all".into(),
            sessions_analyzed,
            patterns_extracted,
            associations_found,
            insights_promoted,
            tokens_used: total_tokens,
            cycle_id: tracer.cycle_id().to_string(),
            assay: Some(assay),
        };
        // Phase 2 compiler + evidence promotion (felt-metabolism B1-B3):
        // lower newly-qualified atone lessons into shadow interventions and
        // let hints that met the evidence bar go live (owner ladder
        // 2026-07-22; nudges always wait for the flip surface). Delta-driven
        // — no new qualifying slug means no LLM call. Never fails the cycle.
        match crate::interventions::run_compile(client).await {
            Ok(r) if r.compiled_new + r.rejected_by_validation > 0 => info!(
                "Compiler: {} new shadow intervention(s), {} rejected ({} qualified, {} covered, {} batch-capped)",
                r.compiled_new, r.rejected_by_validation, r.qualifying_slugs, r.already_covered, r.deferred_batch_cap
            ),
            Ok(_) => {}
            Err(e) => warn!("Compiler pass failed: {e:#}"),
        }
        if let Ok((ipath, wfpath)) = crate::interventions::live_paths() {
            // Parse failure warns and skips — never promote over an unreadable
            // store, never fail the cycle (gate M3/M4 posture).
            let mut items = match crate::interventions::load_interventions(&ipath) {
                Ok(v) => v,
                Err(e) => {
                    warn!("Promotion pass skipped — interventions store unreadable: {e:#}");
                    vec![]
                }
            };
            if !items.is_empty() {
                let fires = crate::interventions::would_fire_sessions(&wfpath);
                // Owner ladder: hints auto-promote on evidence; nudges only
                // via review::auto_nudges_now (streak + currently-behind).
                let auto_nudges = crate::review::auto_nudges_now();
                let changed = crate::interventions::promote_on_evidence(
                    &mut items,
                    &fires,
                    Utc::now(),
                    true,
                    auto_nudges,
                );
                if changed > 0 {
                    if let Err(e) = crate::interventions::save_interventions(&ipath, &items) {
                        warn!("Promotion save failed: {e:#}");
                    } else {
                        info!("Promotions: {} intervention(s) advanced on evidence", changed);
                    }
                }
            }
        }

        self.store.append_jsonl("dreams/journal.jsonl", &entry)?;
        let entry_json = serde_json::to_string_pretty(&entry).ok();
        tracer.emit_with_payload(
            TracePhase::Done,
            EventKind::JournalWritten,
            format!("cycle recorded: sessions={sessions_analyzed}, tokens={total_tokens}"),
            vec![],
            vec!["dreams/journal.jsonl".into()],
            entry_json,
            Some("json"),
        )?;

        tracer.emit(
            TracePhase::Done,
            EventKind::CycleEnd,
            format!("total_tokens={total_tokens}"),
            vec![],
            vec![],
        )?;

        Ok(total_tokens)
    }
}

/// Add this cycle's associations to the stored ones. Returns how many of them
/// the store still holds, and the rows a full store dropped, for the archive.
///
/// One that repeats a stored hypothesis is folded into it. Counting proposals
/// instead would report links that a full store threw away.
fn store_associations(all: &mut Vec<Association>, found: Vec<Association>, threshold: f64) -> (u64, Vec<Association>) {
    let mut row_of: HashMap<String, usize> =
        all.iter().enumerate().map(|(i, a)| (normalize_pattern(&a.hypothesis), i)).collect();
    let mut from_this_cycle: HashSet<String> = HashSet::new();
    for a in found {
        let key = normalize_pattern(&a.hypothesis);
        let Some(&idx) = row_of.get(&key) else {
            row_of.insert(key, all.len());
            from_this_cycle.insert(a.id.clone());
            all.push(a);
            continue;
        };
        let row = &mut all[idx];
        from_this_cycle.insert(row.id.clone());
        row.last_seen = a.last_seen;
        row.confidence = row.confidence.max(a.confidence);
        // What covered it may have lapsed since, so Wake judges it afresh.
        row.covered_by = None;
        for pid in a.patterns_linked {
            if !row.patterns_linked.contains(&pid) {
                row.patterns_linked.push(pid);
            }
        }
        if row.suggested_rule.is_none() {
            row.suggested_rule = a.suggested_rule;
        }
        // A repeat this confident earns the row another look from Wake.
        if row.promoted && a.confidence > 0.8 {
            row.promoted = false;
        }
    }
    let dropped = cap_associations(all, MAX_ASSOCIATIONS, threshold);
    (all.iter().filter(|a| from_this_cycle.contains(&a.id)).count() as u64, dropped)
}

/// Whether an association may be promoted to insights.md this cycle. Normal
/// mode admits any unpromoted, undismissed, actionable association at or
/// above the confidence threshold. Maintenance mode (graduation yield under
/// the SLO floor two judged reviews running — docs/25 item 14) additionally
/// requires bypass confidence, so a clear, evidence-backed correction still
/// gets through while ordinary candidate generation pauses.
pub fn promotable(a: &Association, threshold: f64, maintenance: bool) -> bool {
    if a.promoted || a.dismissed || a.covered_by.is_some() || !a.actionable || a.confidence < threshold {
        return false;
    }
    !maintenance
        || a.confidence >= crate::consolidation::yield_slo::MAINTENANCE_BYPASS_CONFIDENCE
}

/// Words a rule uses to give an order rather than to say what it is about.
/// A trigger on them matches every prompt, so it is no trigger.
pub(crate) const GENERIC_RULE_WORDS: &[&str] = &[
    "always", "never", "before", "after", "every", "should", "must", "make", "sure", "ensure",
    "check", "when", "with", "without", "instead", "rather", "that", "this", "from", "your",
    "their", "then", "than", "into", "only", "each", "what", "which", "about", "first", "next",
    "does", "done", "have", "being", "these", "those", "there", "here", "them", "they", "will",
    "would", "could", "just", "also", "even", "more", "most", "less", "very", "over", "under",
];

/// The content words of a rule, lowercase, at least four letters, minus the
/// generic ones, with a plural folded to its singular ("paths" is "path").
fn rule_content_words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for w in text.split(|c: char| !c.is_alphanumeric()) {
        let mut lw = w.to_ascii_lowercase();
        // Judge the word as written first: folding "always" to "alway" would
        // let it slip past the list.
        if GENERIC_RULE_WORDS.contains(&lw.as_str()) {
            continue;
        }
        if lw.len() > 4 && lw.ends_with('s') && !lw.ends_with("ss") {
            lw.pop();
        }
        if lw.len() >= 4 && !GENERIC_RULE_WORDS.contains(&lw.as_str()) && !out.contains(&lw) {
            out.push(lw);
        }
    }
    out
}


/// Trigger keywords for a Wake rule: up to five words that say what the rule
/// is about.
fn wake_keywords(rule: &str) -> Vec<String> {
    rule_content_words(rule).into_iter().take(5).collect()
}

/// The headings of a markdown file at levels 1 to 3, without their hashes.
/// Word matching cannot tell a paraphrase from a new rule, so REM is handed
/// these titles and judges the overlap itself.
fn heading_titles(md: &str) -> Vec<String> {
    md.lines()
        .filter_map(|l| {
            let t = l.trim_start();
            let level = t.chars().take_while(|c| *c == '#').count();
            (1..=3).contains(&level).then(|| t[level..].trim().to_string())
        })
        .filter(|t| !t.is_empty())
        .collect()
}

/// Titles of the rules Claude already loads every session: the global
/// CLAUDE.md headings and the first heading of each rules file.
fn standing_rule_titles() -> Vec<String> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    let mut titles = heading_titles(&std::fs::read_to_string(home.join(".claude/CLAUDE.md")).unwrap_or_default());
    if let Ok(dir) = std::fs::read_dir(home.join(".claude/rules")) {
        let mut files: Vec<_> = dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md")).collect();
        files.sort();
        for p in files {
            if let Some(t) = heading_titles(&std::fs::read_to_string(&p).unwrap_or_default()).into_iter().next() {
                titles.push(t);
            }
        }
    }
    titles
}

/// Words that hedge an order or join its parts. Two rules sharing only these
/// share a sentence shape, not a topic.
const HEDGE_WORDS: &[&str] = &["avoid", "unless", "explicit", "explicitly", "while", "same", "both"];

/// Short words that would break a phrase in two: "period after a path" and
/// "path, then a period" should both hold "path" next to "period".
const JOINING_WORDS: &[&str] = &[
    "to", "of", "in", "or", "and", "the", "an", "is", "it", "be", "by", "on", "at", "as", "if", "no",
    "not", "any", "are", "for", "has", "was", "its", "but", "so", "do", "we", "you", "all", "own",
    "out", "can", "may",
];

fn is_topical(word: &str) -> bool {
    !GENERIC_RULE_WORDS.contains(&word) && !HEDGE_WORDS.contains(&word)
}

/// The roots of the words that say what a text is about.
pub(crate) fn topic_roots(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.len() >= 4 && is_topical(w))
        .map(|w| crate::hook_server::word_root(&w))
        .collect()
}

/// The pairs of neighbouring words in a text, in either order. "em dash" or
/// "path, period" names a rule far more surely than any one word does.
fn phrases(text: &str) -> HashSet<(String, String)> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.len() >= 2 && is_topical(w) && !JOINING_WORDS.contains(&w.as_str()))
        .map(|w| crate::hook_server::word_root(&w))
        .collect();
    words
        .windows(2)
        .filter(|w| w[0] != w[1])
        .map(|w| if w[0] < w[1] { (w[0].clone(), w[1].clone()) } else { (w[1].clone(), w[0].clone()) })
        .collect()
}

/// The rules Claude already loads: the global CLAUDE.md and every rules file.
#[derive(Default)]
pub(crate) struct StandingRules {
    /// Each line that says something, with its content words, for rules
    /// restated nearly word for word.
    lines: Vec<(String, Vec<String>)>,
    /// The phrases of each file, for rules restated in other sentences.
    files: Vec<HashSet<(String, String)>>,
    /// How many files use each phrase.
    phrase_files: HashMap<(String, String), usize>,
}

impl StandingRules {
    fn from_texts(texts: &[String]) -> Self {
        let files: Vec<HashSet<(String, String)>> = texts.iter().map(|t| phrases(t)).collect();
        let mut phrase_files = HashMap::new();
        for p in files.iter().flatten() {
            *phrase_files.entry(p.clone()).or_default() += 1;
        }
        let lines = texts
            .iter()
            .flat_map(|t| t.lines())
            .map(|l| (l.to_string(), rule_content_words(l)))
            .filter(|(_, words)| words.len() >= 3)
            .collect();
        Self { lines, files, phrase_files }
    }

    /// What finding a phrase in a standing file is worth: 1 when only that
    /// file uses it, falling to 0 for one that every file uses.
    fn phrase_weight(&self, phrase: &(String, String)) -> f64 {
        let used = self.phrase_files.get(phrase).copied().unwrap_or(1) as f64;
        1.0 - used.ln() / (self.files.len().max(2) as f64).ln()
    }
}

/// The phrase weight one standing file must share with a rule before the rule
/// counts as said there. Over 1,719 dream rules this catches 19, nearly all of
/// them real restatements; shared words alone could not tell those apart.
const RESTATED_PHRASE_WEIGHT: f64 = 3.4;

/// How alike two rules are, by the words they share, where a word that few
/// rules use counts for more than one that most use.
pub(crate) struct TopicScale {
    texts: usize,
    used_in: HashMap<String, usize>,
}

/// The likeness at which two rules are about the same thing. Read by hand, about
/// one match in nine from here up joined different topics, against more than one
/// in four between 0.30 and here.
const SAME_TOPIC: f64 = 0.35;

impl TopicScale {
    pub(crate) fn new<'a>(standing: &'a StandingRules, rules: impl Iterator<Item = &'a str>) -> Self {
        let mut scale = Self { texts: 0, used_in: HashMap::new() };
        for text in standing.lines.iter().map(|(line, _)| line.as_str()).chain(rules) {
            scale.texts += 1;
            for root in topic_roots(text) {
                *scale.used_in.entry(root).or_default() += 1;
            }
        }
        scale
    }

    fn weight<'a>(&self, roots: impl Iterator<Item = &'a String>) -> f64 {
        roots
            .map(|r| {
                let used = self.used_in.get(r).copied().unwrap_or(0);
                ((self.texts + 1) as f64 / (used + 1) as f64).ln() + 1.0
            })
            .sum()
    }

    /// How much of the shorter text's meaning the other text also holds, from
    /// the `topic_roots` of each.
    fn likeness(&self, a: &HashSet<String>, b: &HashSet<String>) -> f64 {
        if a.is_empty() || b.is_empty() {
            return 0.0;
        }
        self.weight(a.intersection(b)) / self.weight(a.iter()).min(self.weight(b.iter()))
    }

    pub(crate) fn same_topic(&self, a: &HashSet<String>, b: &HashSet<String>) -> bool {
        self.likeness(a, b) >= SAME_TOPIC
    }
}

/// The name a live rule goes by in `covered_by`: the association it came from,
/// or its own id when dreaming did not make it.
pub(crate) fn rule_origin(rule: &Intention) -> &str {
    rule.action.source.strip_prefix("dream-wake:").unwrap_or(&rule.id)
}

/// Split this cycle's candidates into the ones that say something new and the
/// ones already said, each of those with what says it.
///
/// Dreaming proposes the same few lessons night after night in new words, so a
/// candidate is compared with every live rule and with the stronger candidates
/// beside it, on the rule and on the hypothesis behind it.
fn settle_repeats(
    mut candidates: Vec<Association>,
    live: &[Intention],
    all: &[Association],
    standing: &StandingRules,
) -> (Vec<Association>, HashMap<String, String>) {
    candidates.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    let hypothesis_of: HashMap<&str, &str> = all.iter().map(|a| (a.id.as_str(), a.hypothesis.as_str())).collect();
    let mut said: Vec<(String, HashSet<String>, HashSet<String>)> = live
        .iter()
        .map(|i| {
            let origin = rule_origin(i);
            let hypothesis = hypothesis_of.get(origin).copied().unwrap_or_default();
            (origin.to_string(), topic_roots(&i.action.message), topic_roots(hypothesis))
        })
        .collect();
    let scale = TopicScale::new(
        standing,
        live.iter()
            .map(|i| i.action.message.as_str())
            .chain(candidates.iter().filter_map(|c| c.suggested_rule.as_deref())),
    );
    let mut covered = HashMap::new();
    let mut fresh = Vec::new();
    for c in candidates {
        let rule = c.suggested_rule.as_deref().unwrap_or_default();
        if restates_standing_rule(rule, standing) {
            covered.insert(c.id, STANDING_RULES.to_string());
            continue;
        }
        let (rule, hypothesis) = (topic_roots(rule), topic_roots(&c.hypothesis));
        let closest = said
            .iter()
            .map(|(origin, said_rule, said_hypothesis)| {
                (scale.likeness(&rule, said_rule).max(scale.likeness(&hypothesis, said_hypothesis)), origin)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        match closest {
            Some((likeness, origin)) if likeness >= SAME_TOPIC => {
                covered.insert(c.id, origin.clone());
            }
            _ => {
                // Without a rule of its own it teaches nothing yet, so it covers nothing.
                if !rule.is_empty() {
                    said.push((c.id.clone(), rule, hypothesis));
                }
                fresh.push(c);
            }
        }
    }
    (fresh, covered)
}

/// Judges whether two texts ask for the same thing, which takes little.
const REPEAT_MODEL: &str = "haiku";

/// How many standing lines the model sees beside each new rule.
const NEAREST_LINES: usize = 12;

/// How many new rules go in one call. More, and the model starts to skip some.
const RULES_PER_CALL: usize = 8;

const REPEAT_PROMPT: &str = r#"Each lesson below may be handed to a coding agent. Under it are the lines of the agent's standing instructions that come closest. The agent already reads those lines.

For each lesson, decide whether the lines already tell the agent to do the same thing in the same situation. Then the lesson is a repeat.
- One line can say it, or a few lines together.
- Different wording is still a repeat.
- The same topic with a different instruction is not a repeat.
- A lesson that adds a concrete step, case or limit the lines do not hold is not a repeat.
- When unsure, it is not a repeat.

Answer with one JSON object and nothing else: {"lessons": [{"lesson": 1, "said_by": [3]}]}
List every lesson once. "said_by" holds the numbers of the lines that say it, or is empty when it is not a repeat.
"#;

/// The standing lines that share the most telling words with a rule, closest first.
fn nearest_lines<'a>(rule: &str, standing: &'a StandingRules, scale: &TopicScale) -> Vec<&'a str> {
    let ours = topic_roots(rule);
    let mut lines: Vec<(f64, &str)> = standing
        .lines
        .iter()
        .map(|(line, _)| (scale.weight(ours.intersection(&topic_roots(line))), line.trim()))
        .filter(|(shared, _)| *shared > 0.0)
        .collect();
    lines.sort_by(|a, b| b.0.total_cmp(&a.0));
    lines.into_iter().take(NEAREST_LINES).map(|(_, line)| line).collect()
}

/// Which new rules a standing rule already says in other words, and the tokens
/// it took to ask. Shared words cannot tell: of 17 known repeats they gave away one.
async fn said_by_standing_rules(
    client: &ClaudeClient,
    candidates: &[Association],
    standing: &StandingRules,
) -> Result<(HashSet<String>, u64)> {
    let scale = TopicScale::new(standing, std::iter::empty());
    let to_ask: Vec<(&str, &str, Vec<&str>)> = candidates
        .iter()
        .filter_map(|c| {
            let rule = c.suggested_rule.as_deref()?;
            let near = nearest_lines(rule, standing, &scale);
            (!near.is_empty()).then_some((c.id.as_str(), rule, near))
        })
        .collect();
    let (mut said, mut tokens) = (HashSet::new(), 0);
    for batch in to_ask.chunks(RULES_PER_CALL) {
        let mut prompt = REPEAT_PROMPT.to_string();
        for (n, (_, rule, near)) in batch.iter().enumerate() {
            prompt.push_str(&format!("\n## Lesson {}\n{rule}\n", n + 1));
            for (i, line) in near.iter().enumerate() {
                let line: String = line.chars().take(400).collect();
                prompt.push_str(&format!("{}. {line}\n", i + 1));
            }
        }
        let resp = client
            .analyze("You compare instructions given to a coding agent.", &prompt, REPEAT_MODEL, 2000, 0.0)
            .await?;
        tokens += resp.tokens_used;
        said.extend(repeats_named(&resp.content, batch)?);
    }
    Ok((said, tokens))
}

/// The rules an answer calls repeats. One counts only when the answer points at
/// a line that rule was really shown.
fn repeats_named(answer: &str, batch: &[(&str, &str, Vec<&str>)]) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Judged {
        lesson: usize,
        #[serde(default)]
        said_by: Vec<usize>,
    }
    #[derive(Deserialize)]
    struct Answer {
        lessons: Vec<Judged>,
    }
    let json = crate::modules::parse_json_codeblock(answer).context("the comparison answer held no JSON")?;
    let answer: Answer = serde_json::from_str(&json).context("the comparison answer was not the documented JSON")?;
    Ok(answer
        .lessons
        .iter()
        .filter_map(|j| {
            let (id, _, near) = batch.get(j.lesson.checked_sub(1)?)?;
            j.said_by.iter().any(|n| (1..=near.len()).contains(n)).then(|| id.to_string())
        })
        .collect())
}

/// The standing rules of this machine.
#[cfg(not(test))]
pub(crate) fn standing_rules() -> StandingRules {
    dirs::home_dir().map(|home| standing_rules_at(&home)).unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    /// The standing rules a test wants in force. Empty unless the test sets it.
    pub(crate) static TEST_STANDING_RULES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// In tests the standing rules are whatever the test set, never the rules of
/// the machine the suite runs on, which change under it.
#[cfg(test)]
pub(crate) fn standing_rules() -> StandingRules {
    TEST_STANDING_RULES.with(|r| StandingRules::from_texts(&r.borrow()))
}

/// The standing rules under one home folder. The index and the README describe
/// the other files, so counting them would make every phrase look common.
pub(crate) fn standing_rules_at(home: &std::path::Path) -> StandingRules {
    let mut texts = vec![std::fs::read_to_string(home.join(".claude/CLAUDE.md")).unwrap_or_default()];
    if let Ok(dir) = std::fs::read_dir(home.join(".claude/rules")) {
        let mut files: Vec<_> = dir
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "md"))
            .filter(|p| !p.ends_with("00-index.md") && !p.ends_with("README.md"))
            .collect();
        files.sort();
        texts.extend(files.iter().map(|p| std::fs::read_to_string(p).unwrap_or_default()));
    }
    StandingRules::from_texts(&texts)
}

/// Does a candidate rule say what a standing rule already says? True when one
/// standing line holds at least three of its topic words and 60 percent of
/// them, or when one standing file holds enough of its phrases.
pub(crate) fn restates_standing_rule(rule: &str, standing: &StandingRules) -> bool {
    let words = rule_content_words(rule);
    let in_one_line = words.len() >= 3
        && standing.lines.iter().any(|(_, theirs)| {
            let shared = words.iter().filter(|w| theirs.contains(w)).count();
            shared >= 3 && shared * 10 >= words.len() * 6
        });
    let ours = phrases(rule);
    in_one_line
        || standing.files.iter().any(|file| {
            ours.intersection(file).map(|p| standing.phrase_weight(p)).sum::<f64>() >= RESTATED_PHRASE_WEIGHT
        })
}

#[cfg(test)]
mod wake_rule_tests {
    use super::*;

    #[test]
    fn a_candidate_that_restates_a_standing_line_is_caught_by_full_text_not_headings() {
        // Real pair: a dream rule of 27 Oct and the line of the standing
        // grep-scope rule it repeats. The body line is not a heading.
        let standing = StandingRules::from_texts(&[
            "Before claiming there is no existing module, grep the full project tree and say what you excluded.".to_string(),
        ]);
        let rule = "Grep the full project tree before claiming a module does not exist";
        assert!(restates_standing_rule(rule, &standing));
        assert!(!restates_standing_rule("Prefer small commits when refactoring parsers", &standing));
    }

    #[test]
    fn a_rule_whose_parts_a_standing_file_already_says_is_caught() {
        // Real text: no line of the standing file holds 60 percent of the
        // first rule, so only its phrases can give it away.
        let standing = StandingRules::from_texts(&["### File paths in output: never directly followed by a period\n\
             Follow every path with a space, a word or a comma.\n\
             Human readers get a human voice, meaning first, with no em-dashes."
            .to_string()]);
        assert!(restates_standing_rule(
            "Always scan the final reply text for em dashes, file paths followed by a period, and clustered bold \
             spans before ending the turn when any format correction has occurred earlier in the session.",
            &standing
        ));
        assert!(!restates_standing_rule(
            "Always put the single most urgent ask with its full reason, cause and skip consequence in the reply when \
             several approvals are pending, and move the remaining asks to a file cited by full path.",
            &standing
        ));
    }

    #[tokio::test]
    async fn wake_makes_one_rule_per_topic_and_renews_the_rule_already_live() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();
        let config = Config::default();
        let association = |id: &str, confidence: f64, rule: &str| -> Association {
            serde_json::from_value(serde_json::json!({
                "id": id, "patterns_linked": [], "hypothesis": "", "confidence": confidence,
                "actionable": true, "suggested_rule": rule, "promoted": id == "gloss-live"
            }))
            .unwrap()
        };
        let gloss = "Always pair every machine identifier (ID, hash, file:line, count) with a plain-language gloss \
                     when the output will be read by a human";
        store
            .write_json(
                "dreams/associations.json",
                &vec![
                    association("gloss-live", 0.7, gloss),
                    association("gloss-again", 0.6, "Always pair every machine identifier (tool call ID, task ID, \
                        commit hash, file:line ref) with a human-readable gloss when it appears in user-visible text"),
                    association("wake-weaker", 0.5, "Always reply with only the instructed word when a keep-warm wake \
                        specifies an exact reply; execute pending owner-independent work only when the wake prompt does \
                        not dictate the reply content."),
                    association("wake", 0.6, "Always let the wake prompt's literal text choose the protocol when a \
                        keep-warm wake arrives: if it dictates an exact reply word, output only that word and start no \
                        work; execute pending work only if the prompt asks for it."),
                ],
            )
            .unwrap();
        let soon = Utc::now() + chrono::Duration::days(2);
        store
            .append_jsonl(
                "intentions/registry.jsonl",
                &Intention {
                    id: "rule-1".into(),
                    trigger: Trigger::Context { keywords: vec!["machine".into(), "identifier".into()], min_keyword_matches: 2 },
                    action: Action {
                        message: gloss.into(),
                        priority: Priority::Medium,
                        source: "dream-wake:gloss-live".into(),
                    },
                    created: Utc::now() - chrono::Duration::days(28),
                    expires: soon,
                    fire_count: 0,
                    max_fires: 5,
                    last_fired: None,
                },
            )
            .unwrap();
        let client = ClaudeClient::new_subprocess("/usr/bin/false");
        let tracer = DreamTracer::new(&store);
        let module = DreamingModule::new(&config, &store);

        let (_, promoted) = module.run_wake(&client, 0, &tracer).await.unwrap();
        assert_eq!(promoted, 1);
        let rules: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        let origins: Vec<&str> = rules.iter().map(rule_origin).collect();
        assert_eq!(origins, ["gloss-live", "wake"], "the stronger of two new rules on one topic");
        assert!(rules[0].expires > soon, "a rule dreamed again gets a fresh term");
        let kept: Vec<Association> = store.read_json("dreams/associations.json").unwrap();
        let covered: Vec<Option<&str>> = kept.iter().map(|a| a.covered_by.as_deref()).collect();
        assert_eq!(covered, [None, Some("gloss-live"), Some("wake"), None]);

        let (_, again) = module.run_wake(&client, 0, &tracer).await.unwrap();
        assert_eq!(again, 0, "a repeat is judged once");

        // The owner votes the live rule down, which reopens its association. The
        // repeat is dreamed once more: the rule is not made twice, nor renewed.
        let mut kept: Vec<Association> = store.read_json("dreams/associations.json").unwrap();
        kept[0].promoted = false;
        kept[1].covered_by = None;
        store.write_json("dreams/associations.json", &kept).unwrap();
        let term = rules[0].expires;
        let (_, third) = module.run_wake(&client, 0, &tracer).await.unwrap();
        assert_eq!(third, 0);
        let rules: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        assert_eq!((rules.len(), rules[0].expires), (2, term), "a rule voted down runs out its term");
    }

    /// Shared words miss this pair, so only the model's answer can hold it back.
    #[tokio::test]
    async fn a_rule_a_standing_line_says_in_other_words_is_held_back_and_a_failed_call_holds_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let line = "Report outcomes faithfully: if tests fail, say so with the output.";
        let rules = [
            "Never describe failing tests as passing; paste what the runner printed",
            "Always name the port when tests need a running server",
        ];
        assert!(!restates_standing_rule(rules[0], &StandingRules::from_texts(&[line.to_string()])));
        TEST_STANDING_RULES.with(|r| *r.borrow_mut() = vec![line.to_string()]);

        let dir = tempfile::tempdir().unwrap();
        let claude = dir.path().join("claude");
        // Lesson 2 points at a line it was never shown, which must not count.
        let answer = r#"{\"lessons\":[{\"lesson\":1,\"said_by\":[1]},{\"lesson\":2,\"said_by\":[9]}]}"#;
        std::fs::write(
            &claude,
            format!("#!/bin/sh\ncat > /dev/null\necho '{{\"result\":\"{answer}\",\"usage\":{{\"input_tokens\":40,\"output_tokens\":2}}}}'\n"),
        )
        .unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();

        let config = Config::default();
        for (binary, want) in [(claude.to_str().unwrap(), (42, 1)), ("/usr/bin/false", (0, 2))] {
            let home = tempfile::tempdir().unwrap();
            let store = Store::new(home.path().to_path_buf()).unwrap();
            store.init_dirs().unwrap();
            let made: Vec<Association> = rules
                .iter()
                .enumerate()
                .map(|(i, rule)| {
                    serde_json::from_value(serde_json::json!({
                        "id": format!("r{i}"), "patterns_linked": [], "hypothesis": "", "confidence": 0.9 - i as f64 / 10.0,
                        "actionable": true, "suggested_rule": rule
                    }))
                    .unwrap()
                })
                .collect();
            store.write_json("dreams/associations.json", &made).unwrap();
            let tracer = DreamTracer::new(&store);
            let got = DreamingModule::new(&config, &store)
                .run_wake(&ClaudeClient::new_subprocess(binary), 0, &tracer)
                .await
                .unwrap();
            assert_eq!(got, want, "{binary}");
            let kept: Vec<Association> = store.read_json("dreams/associations.json").unwrap();
            assert_eq!(kept[0].covered_by.as_deref(), (want.1 == 1).then_some(STANDING_RULES), "{binary}");
        }
    }

    #[test]
    fn a_repeat_comes_back_when_seen_again_and_one_without_a_rule_covers_nothing() {
        let named = |confidence: f64, rule: Option<&str>| {
            serde_json::from_value::<Association>(serde_json::json!({
                "id": format!("said-{confidence}"), "patterns_linked": [], "confidence": confidence, "actionable": true,
                "hypothesis": "Claims of absence rest on one narrow folder search", "suggested_rule": rule
            }))
            .unwrap()
        };
        let rule = Some("Search the whole project tree before saying a module is absent");
        let mut covered = named(0.6, rule);
        covered.covered_by = Some("a rule since lapsed".into());
        let mut all = vec![covered];
        store_associations(&mut all, vec![named(0.7, rule)], 0.5);
        assert!(promotable(&all[0], 0.5, false));

        let (bare, ruled) = (named(0.9, None), named(0.6, rule));
        let want = ruled.id.clone();
        let (fresh, covered) = settle_repeats(vec![bare, ruled], &[], &[], &StandingRules::default());
        assert!(fresh.iter().any(|a| a.id == want) && covered.is_empty());
    }

    #[test]
    fn standing_lines_come_from_the_given_home_and_nowhere_else() {
        let home = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(home.path().join(".claude/rules")).unwrap();
        std::fs::write(home.path().join(".claude/CLAUDE.md"), "Never chain shell commands with pipes\n").unwrap();
        std::fs::write(home.path().join(".claude/rules/a.md"), "Grep the full project tree before claiming absence\nok\n").unwrap();
        std::fs::write(home.path().join(".claude/rules/notes.txt"), "Only markdown rule files are read here\n").unwrap();
        let standing = standing_rules_at(home.path());
        assert_eq!(standing.lines.len(), 2, "one line per file, short lines and non-markdown dropped: {:?}", standing.lines);
        assert!(restates_standing_rule("Grep the full project tree before claiming a module is absent", &standing));
    }

    #[test]
    fn trigger_keywords_skip_the_rules_own_imperatives() {
        let k = wake_keywords("Always execute the migration dry-run before claiming it works");
        assert!(!k.iter().any(|w| w.starts_with("alway") || w == "before"), "{k:?}");
        assert!(k.contains(&"migration".to_string()), "{k:?}");
    }

    #[test]
    fn a_generic_word_ending_in_s_is_not_folded_past_the_filter() {
        // "always" folds to "alway", which is not on the list.
        let k = wake_keywords("Always verify migrations");
        assert!(!k.iter().any(|w| w.starts_with("alway")), "{k:?}");
        assert!(k.contains(&"verify".to_string()), "{k:?}");
    }

    #[test]
    fn standing_rule_titles_are_the_headings_without_hashes() {
        let md = "# Global\n\n### File paths in output: never directly followed by a period\nbody\n#### deep\n";
        assert_eq!(heading_titles(md), vec!["Global", "File paths in output: never directly followed by a period"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_day_still_runs_for_an_item_queued_over_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("subconscious")).unwrap();
        store.init_dirs().unwrap();
        let mut config = Config::default();
        config.ingestion.projects_dir = dir.path().join("empty-projects");
        let module = DreamingModule::new(&config, &store);
        assert!(!module.should_run().unwrap(), "no sessions and nothing queued");

        let queue = store.path("dreams/ingest-queue");
        std::fs::create_dir_all(&queue).unwrap();
        let stamp = |age: chrono::Duration| (Utc::now() - age).format("%Y-%m-%dT%H%M%SZ").to_string();
        let fresh = queue.join(format!("{}-new.json", stamp(chrono::Duration::hours(2))));
        std::fs::write(&fresh, "{}").unwrap();
        assert!(!module.should_run().unwrap(), "a fresh item waits for the usual sessions");

        std::fs::write(queue.join(format!("{}-old.json", stamp(chrono::Duration::hours(25)))), "{}").unwrap();
        assert!(module.should_run().unwrap(), "an item queued over a day earns a cycle");
    }

    #[test]
    fn dream_entry_summary_line_reads_like_a_receipt() {
        let entry = DreamEntry {
            id: "x".into(),
            timestamp: Utc::now(),
            phase: "all".into(),
            sessions_analyzed: 5,
            patterns_extracted: 3,
            associations_found: 2,
            insights_promoted: 1,
            tokens_used: 8452,
            cycle_id: "c".into(),
            assay: None,
        };
        assert_eq!(
            entry.summary_line(Some(1312), 34),
            "[dream] cycle 1312: 5 sessions · 3 patterns · 2 associations · 1 insights promoted · 8452 tok · 34s"
        );
        // Unknown cycle number degrades to a label, not a fabricated 0.
        assert!(entry.summary_line(None, 34).starts_with("[dream] cycle: 5 sessions"));
    }

    #[test]
    fn appended_since_detects_by_identity_not_count() {
        let e = |id: &str| DreamEntry {
            id: id.into(),
            timestamp: Utc::now(),
            phase: "all".into(),
            sessions_analyzed: 0,
            patterns_extracted: 0,
            associations_found: 0,
            insights_promoted: 0,
            tokens_used: 0,
            cycle_id: String::new(),
            assay: None,
        };

        // Nothing written → None, regardless of prior state.
        assert!(DreamEntry::appended_since(&[], None).is_none());
        assert!(DreamEntry::appended_since(&[], Some("a")).is_none());

        // Same tail id as before the run → nothing new.
        let unchanged = [e("a"), e("b")];
        assert!(DreamEntry::appended_since(&unchanged, Some("b")).is_none());

        // Fresh tail id → the new entry, including first-ever writes.
        let grew = [e("a"), e("b"), e("c")];
        assert_eq!(DreamEntry::appended_since(&grew, Some("b")).unwrap().id, "c");
        let first = [e("a")];
        assert_eq!(DreamEntry::appended_since(&first, None).unwrap().id, "a");

        // The gate's race: before = [a, b] (len 2); a concurrent prune kept
        // the last 2 AFTER this run appended c → [b, c], len 2 again. A
        // count comparison (len > before) says "nothing happened"; identity
        // finds c.
        let pruned_after_append = [e("b"), e("c")];
        assert_eq!(
            DreamEntry::appended_since(&pruned_after_append, Some("b"))
                .unwrap()
                .id,
            "c"
        );
    }

    // ── cycle_id correlation (Wave 0 item 3) ────────────────────────────────

    #[test]
    fn journal_entry_cycle_id_joins_to_its_trace_file() {
        // The trace filename embeds the first 8 hex of the cycle_id, and the
        // journal row now carries the full cycle_id, so a row and its trace
        // line up by construction. That is the join item 3 restores.
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("subconscious")).unwrap();
        let tracer = DreamTracer::new(&store);

        let entry = DreamEntry {
            id: "some-row-id".into(),
            timestamp: Utc::now(),
            phase: "all".into(),
            sessions_analyzed: 0,
            patterns_extracted: 0,
            associations_found: 0,
            insights_promoted: 0,
            tokens_used: 0,
            cycle_id: tracer.cycle_id().to_string(),
            assay: None,
        };

        assert!(!entry.cycle_id.is_empty());
        assert!(
            tracer.trace_rel_path().contains(&entry.cycle_id[..8]),
            "trace file {} should embed cycle_id prefix {}",
            tracer.trace_rel_path(),
            &entry.cycle_id[..8]
        );
    }

    #[test]
    fn old_journal_rows_deserialize_without_cycle_id() {
        // Rows written before the field must still load (serde default -> "").
        let old = r#"{"id":"x","timestamp":"2026-05-01T00:00:00Z","phase":"all",
            "sessions_analyzed":3,"patterns_extracted":2,"associations_found":1,
            "insights_promoted":0,"tokens_used":42}"#;
        let entry: DreamEntry = serde_json::from_str(old).expect("old row must still parse");
        assert_eq!(entry.cycle_id, "");
        assert_eq!(entry.sessions_analyzed, 3);
    }

    // ── normalize_pattern ──────────────────────────────────────────────────

    #[test]
    fn normalize_pattern_lowercases_and_strips_punctuation() {
        assert_eq!(
            normalize_pattern("Always use --no-verify!"),
            "always use noverify"
        );
    }

    #[test]
    fn normalize_pattern_collapses_whitespace() {
        assert_eq!(normalize_pattern("  foo   bar  "), "foo bar");
    }

    #[test]
    fn normalize_pattern_same_for_near_duplicates() {
        let a = normalize_pattern("Use cargo test before committing.");
        let b = normalize_pattern("use cargo test before committing");
        assert_eq!(a, b);
    }

    // ── ingest-queue drain (Wave 1 item 5) ─────────────────────────────────

    fn queue_entry(id: Option<&str>, sid: &str, ts: &str, gotchas: &[&str]) -> QueueEntry {
        QueueEntry {
            id: id.map(|s| s.to_string()),
            session_id: sid.to_string(),
            project_root: format!("/Users/u/Code/{sid}-proj"),
            ts: ts.to_string(),
            insights: QueueInsights {
                gotchas: gotchas.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            },
            pending: vec![],
        }
    }

    #[test]
    fn queue_classify_keeps_newest_duplicate_and_archives_empty() {
        let entries = vec![
            (
                PathBuf::from("a.json"),
                queue_entry(Some("uuid-same"), "sess", "2026-01-01", &["old"]),
            ),
            (
                PathBuf::from("b.json"),
                queue_entry(Some("uuid-same"), "sess", "2026-02-01", &["new"]),
            ),
            (
                PathBuf::from("d.json"),
                queue_entry(Some("uuid-new"), "fresh", "2026-04-01", &["y"]),
            ),
            (
                PathBuf::from("e.json"),
                queue_entry(Some("uuid-empty"), "empty", "2026-05-01", &[]),
            ),
        ];
        let plan = classify_queue_entries(entries, 25);
        let feed: Vec<&str> = plan
            .feed
            .iter()
            .map(|(_, q)| q.session_id.as_str())
            .collect();
        assert_eq!(feed, vec!["sess", "fresh"]);
        // The surviving entry of the re-queued pair is the newest.
        assert_eq!(plan.feed[0].1.insights.gotchas, vec!["new"]);
        let mut reasons: Vec<(&str, &str)> = plan
            .archive
            .iter()
            .map(|(p, r)| (p.to_str().unwrap(), *r))
            .collect();
        reasons.sort();
        assert_eq!(
            reasons,
            vec![("a.json", "duplicate"), ("e.json", "trivial")]
        );
        assert_eq!(plan.deferred, 0);
    }

    #[test]
    fn queue_placeholder_pending_alone_is_trivial() {
        let mut q = queue_entry(Some("u"), "s", "2026-05-01", &[]);
        q.pending = vec!["_(no tasks or workspace todos captured at compaction)_".into()];
        assert!(q.is_trivial());
        q.pending.push("ship the fix".into());
        assert!(!q.is_trivial(), "a real pending item keeps it");
    }

    #[test]
    fn phase_budgets_split_45_35_20_and_sum_to_total() {
        let b = PhaseBudgets::split(35_000);
        assert_eq!((b.sws, b.rem, b.wake), (15_750, 12_250, 7_000));
        for total in [0u64, 1, 99, 25_000, 35_001] {
            let b = PhaseBudgets::split(total);
            assert_eq!(b.sws + b.rem + b.wake, total);
        }
    }

    #[test]
    fn sws_and_rem_shrink_input_to_fit_their_slice() {
        let b = PhaseBudgets::split(35_000);
        let full = 30_000 + QUEUE_DUMP_BUDGET;
        let small = PhaseBudgets::split(20_000);
        assert!(sws_dump_char_budget(b.sws, full) < full);
        assert!(sws_dump_char_budget(small.sws, full) < sws_dump_char_budget(b.sws, full));
        assert!(rem_schema_budget(small.rem, 50) < 50, "tight slice lists fewer schemas");
        assert_eq!(rem_schema_budget(1_000_000, 50), 50, "never above the cap");
        assert_eq!(sws_dump_char_budget(0, full), SWS_MIN_DUMP_CHARS, "floor holds");
        assert_eq!(rem_schema_budget(0, 50), REM_MIN_SCHEMAS);
    }

    /// SWS and REM spending their whole slices leaves Wake's slice untouched:
    /// the split is fixed up front, not carved from what is left.
    #[test]
    fn wake_keeps_its_slice_when_sws_and_rem_used_theirs() {
        let b = PhaseBudgets::split(35_000);
        let spent = b.sws + b.rem;
        assert!(spent < 35_000);
        assert_eq!(b.wake, 7_000);
        assert!(b.wake > 0);
        // Even overspending earlier phases (27,893 against a 25k cycle) cannot shrink it.
        assert_eq!(PhaseBudgets::split(25_000).wake, 5_000);
    }

    #[test]
    fn skip_reason_names_budget_or_config() {
        assert_eq!(skip_reason(false, 0, 25_000), "disabled in config");
        assert!(skip_reason(true, 27_893, 25_000).contains("27893 of 25000"));
    }

    /// A checkpoint whose session the transcript scanner already read must STILL
    /// feed: the two carry different artifacts (raw turns vs the conclusions the
    /// agent drew), and skipping on that basis emptied the lane permanently.
    #[test]
    fn queue_feeds_even_when_the_transcript_was_already_scanned() {
        let entries = vec![(
            PathBuf::from("seen.json"),
            queue_entry(Some("uuid-already-dreamed"), "sess", "2026-05-01", &["g"]),
        )];
        let plan = classify_queue_entries(entries, 25);
        assert_eq!(plan.feed.len(), 1, "an already-scanned session still feeds");
        assert!(plan.archive.is_empty());
    }

    /// Id-less entries key on their filename, never the friendly session id —
    /// friendly ids repeat across time, so two unrelated sessions sharing a slug
    /// must not collapse into one.
    #[test]
    fn idless_entries_with_a_shared_slug_do_not_collapse() {
        let entries = vec![
            (
                PathBuf::from("one.json"),
                queue_entry(None, "recycled-slug-a1", "2026-01-01", &["first"]),
            ),
            (
                PathBuf::from("two.json"),
                queue_entry(None, "recycled-slug-a1", "2026-06-01", &["second"]),
            ),
        ];
        let plan = classify_queue_entries(entries, 25);
        assert_eq!(plan.feed.len(), 2, "distinct sessions must both survive");
        assert!(plan.archive.is_empty());
    }

    #[test]
    fn queue_classify_defers_beyond_feed_cap() {
        let entries: Vec<(PathBuf, QueueEntry)> = (0..4)
            .map(|i| {
                (
                    PathBuf::from(format!("{i}.json")),
                    queue_entry(
                        Some(&format!("uuid-{i}")),
                        &format!("s{i}"),
                        &format!("2026-0{}-01", i + 1),
                        &["g"],
                    ),
                )
            })
            .collect();
        let plan = classify_queue_entries(entries, 2);
        assert_eq!(plan.feed.len(), 2);
        assert_eq!(plan.deferred, 2);
        assert!(
            plan.archive.is_empty(),
            "deferred entries stay queued, not archived"
        );
    }

    #[test]
    fn queue_scan_skips_archives_and_quarantines_poison() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("good.json"),
            r#"{"id":"u","session_id":"s","ts":"t","insights":{"gotchas":["g"]},"pending":[]}"#,
        )
        .unwrap();
        std::fs::write(root.join("rotten.json"), "not json").unwrap();
        std::fs::write(root.join(".hidden.json"), "{}").unwrap();
        std::fs::create_dir_all(root.join("_processed/2026-07-11")).unwrap();
        std::fs::write(root.join("_processed/2026-07-11/old.json"), "{}").unwrap();
        let (entries, poison) = scan_ingest_queue(root);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].1.session_id, "s");
        assert_eq!(poison.len(), 1);
        assert!(poison[0].ends_with("rotten.json"));
    }

    #[test]
    fn queue_archive_moves_not_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let f = root.join("x.json");
        std::fs::write(&f, "{}").unwrap();
        archive_queue_file(&f, root, "2026-07-11", "duplicate").unwrap();
        assert!(!f.exists());
        assert!(root.join("_processed/2026-07-11/x.json").exists());
    }

    #[test]
    fn queue_block_renders_buckets_and_clips() {
        let mut q = queue_entry(None, "sess-1", "t", &["watch the symlink trap"]);
        q.pending = vec!["push the branch".into()];
        let block = format_queue_block(&q);
        assert!(block.starts_with("─── queued-checkpoint session=sess-1 project=sess-1-proj─"));
        assert!(block.contains("GOTCHAS: watch the symlink trap"));
        assert!(block.contains("PENDING: push the branch"));
        // Long bullets clip at 200 chars.
        let long = "x".repeat(500);
        let q2 = queue_entry(None, "s2", "t", &[long.as_str()]);
        let b2 = format_queue_block(&q2);
        assert!(b2.contains('…'));
        assert!(b2.len() < 400);
    }

    #[test]
    fn queue_entry_dedup_key_prefers_contract_id() {
        let p = PathBuf::from("f.json");
        assert_eq!(
            queue_entry(Some("uuid-1"), "slug", "t", &[]).dedup_key(&p),
            "uuid-1"
        );
        // No id → the filename, never the friendly slug: slugs are reused over
        // time, and keying on one would collapse two unrelated sessions.
        assert_eq!(queue_entry(None, "slug", "t", &[]).dedup_key(&p), "f.json");
        assert_eq!(queue_entry(None, "", "t", &[]).dedup_key(&p), "f.json");
    }

    // ── parse_json_codeblock ────────────────────────────────────────────────

    #[test]
    fn parse_json_codeblock_strips_json_fence() {
        let input = "Here is the result:\n```json\n[{\"a\": 1}]\n```\nDone.";
        let result = parse_json_codeblock(input).expect("should extract");
        assert_eq!(result, "[{\"a\": 1}]");
    }

    #[test]
    fn parse_json_codeblock_strips_bare_fence_for_json_content() {
        let input = "```\n[{\"b\": 2}]\n```";
        let result = parse_json_codeblock(input).expect("should extract");
        assert_eq!(result, "[{\"b\": 2}]");
    }

    #[test]
    fn parse_json_codeblock_bare_fence_non_json_returns_none() {
        // Bare fence whose content doesn't start with [ or { → should not match
        let input = "```\nsome plain text\n```";
        assert!(parse_json_codeblock(input).is_none());
    }

    #[test]
    fn parse_json_codeblock_raw_json_no_fence() {
        let input = "[{\"c\": 3}, {\"d\": 4}]";
        let result = parse_json_codeblock(input).expect("should return as-is");
        assert_eq!(result, input.trim());
    }

    #[test]
    fn parse_json_codeblock_raw_object_no_fence() {
        let input = "  {\"key\": \"value\"}  ";
        let result = parse_json_codeblock(input).expect("should trim and return");
        assert_eq!(result, "{\"key\": \"value\"}");
    }

    #[test]
    fn parse_json_codeblock_plain_text_returns_none() {
        let input = "No JSON here, just a sentence.";
        assert!(parse_json_codeblock(input).is_none());
    }

    #[test]
    fn parse_json_codeblock_prefers_json_fence_over_bare() {
        // When both ```json and ``` appear, should prefer the ```json match
        let input = "```\nplain\n```\n```json\n[1,2,3]\n```";
        let result = parse_json_codeblock(input).expect("should find json fence");
        assert_eq!(result, "[1,2,3]");
    }

    // ── Wake promotion filter ───────────────────────────────────────────────

    fn make_assoc(confidence: f64, actionable: bool, promoted: bool) -> Association {
        Association {
            id: Uuid::new_v4().to_string(),
            patterns_linked: vec![],
            hypothesis: "test".into(),
            confidence,
            actionable,
            suggested_rule: None,
            promoted,
            dismissed: false,
            auto_intention_id: None,
            patterns_linked_stable: Vec::new(),
            last_seen: None,
            covered_by: None,
        }
    }

    #[test]
    fn wake_promotion_selects_correct_candidates() {
        const THRESHOLD: f64 = 0.5;
        let assocs = vec![
            make_assoc(0.8, true, false),  // should promote
            make_assoc(0.3, true, false),  // below threshold
            make_assoc(0.9, false, false), // not actionable
            make_assoc(0.7, true, true),   // already promoted
            make_assoc(0.6, true, false),  // should promote
        ];

        // Exercise the production predicate, not a re-typed copy of it.
        let candidates: Vec<&Association> = assocs
            .iter()
            .filter(|a| promotable(a, THRESHOLD, false))
            .collect();

        assert_eq!(candidates.len(), 2);
        assert!(candidates.iter().all(|a| a.confidence >= THRESHOLD));
        assert!(candidates.iter().all(|a| a.actionable));
        assert!(candidates.iter().all(|a| !a.promoted));
    }

    #[test]
    fn wake_promotion_empty_when_all_promoted() {
        const THRESHOLD: f64 = 0.5;
        let assocs = [make_assoc(0.9, true, true), make_assoc(0.8, true, true)];

        let candidates: Vec<&Association> = assocs
            .iter()
            .filter(|a| promotable(a, THRESHOLD, false))
            .collect();

        assert!(candidates.is_empty());
    }

    #[test]
    fn maintenance_mode_blocks_ordinary_candidates_but_not_bypass() {
        // docs/25 item 14 acceptance: in maintenance mode ordinary candidates
        // stop promoting; a high-confidence, evidence-backed one gets through.
        const THRESHOLD: f64 = 0.5;
        let ordinary = make_assoc(0.7, true, false);
        let strong = make_assoc(0.95, true, false);

        assert!(promotable(&ordinary, THRESHOLD, false), "normal mode admits");
        assert!(
            !promotable(&ordinary, THRESHOLD, true),
            "maintenance blocks sub-bypass confidence"
        );
        assert!(
            promotable(&strong, THRESHOLD, true),
            "bypass confidence still promotes in maintenance"
        );
    }

    #[test]
    fn a_full_store_keeps_a_new_association_until_wake_has_judged_it() {
        const THRESHOLD: f64 = 0.5;
        let now = Utc::now();
        let mut all: Vec<Association> = (0..172).map(|_| make_assoc(0.7, true, true)).collect();
        all.extend((0..128).map(|_| make_assoc(0.9, false, false)));
        let mut fresh = make_assoc(0.55, true, false);
        fresh.last_seen = Some(now);
        let id = fresh.id.clone();
        all.push(fresh);

        let dropped = cap_associations(&mut all, 300, THRESHOLD);
        assert_eq!((all.len(), dropped.len()), (300, 1));
        assert!(all.iter().any(|a| a.id == id && promotable(a, THRESHOLD, false)));
        assert!(!dropped[0].promoted, "a row that made no insight goes before one that did");

        // Once promoted it outlives the older rows, so its rule keeps its source.
        all.iter_mut().find(|a| a.id == id).unwrap().promoted = true;
        let mut next = make_assoc(0.55, true, false);
        next.last_seen = Some(now + chrono::Duration::days(1));
        all.push(next);
        cap_associations(&mut all, 300, THRESHOLD);
        assert!(all.iter().any(|a| a.id == id));
    }

    #[test]
    fn associations_a_full_store_drops_are_not_counted_as_stored() {
        let named = |hypothesis: &str, confidence: f64| {
            // 0.7 and up is worth judging here, so a full store gives way to it.
            let mut a = make_assoc(confidence, confidence >= 0.7, false);
            a.hypothesis = hypothesis.into();
            a
        };
        let full = || (0..300).map(|i| named(&format!("settled link number{i}"), 0.7)).collect::<Vec<_>>();
        let mut all = full();
        assert_eq!(store_associations(&mut all, vec![named("weak one", 0.5), named("weak two", 0.6)], 0.5).0, 0);
        assert_eq!(all.len(), 300);
        let mut all = full();
        let found = vec![named("strong", 0.9), named("strong", 0.8), named("settled link number7", 0.5)];
        assert_eq!(store_associations(&mut all, found, 0.5).0, 2, "a repeat counts once, as the row it joined");
    }

    // ── backfill_occurrence_history ────────────────────────────────────────

    fn make_pattern(last_seen: &str, history: Vec<String>) -> ExtractedPattern {
        ExtractedPattern {
            id: Uuid::new_v4().to_string(),
            pattern: "test pattern".into(),
            valence: "positive".into(),
            confidence: 0.8,
            category: "approach".into(),
            source_sessions: vec![],
            source_projects: vec![],
            occurrences: 1,
            first_seen: last_seen.into(),
            last_seen: last_seen.into(),
            occurrence_history: history,
            strength: uninitialized_strength(),
            ease: default_ease(),
            reactivations: 0,
        }
    }

    #[test]
    fn backfill_skips_patterns_with_existing_history_and_fills_empty_ones() {
        let ts_a = "2026-04-01T00:00:00Z";
        let ts_b = "2026-04-15T00:00:00Z";
        let ts_c = "2026-05-01T00:00:00Z";

        let mut patterns = vec![
            make_pattern(ts_a, vec!["2026-03-01T00:00:00Z".into()]), // already has history
            make_pattern(ts_b, vec![]),                               // needs backfill
            make_pattern(ts_c, vec![]),                               // needs backfill
        ];

        let count = backfill_occurrence_history(&mut patterns);

        assert_eq!(count, 2, "should backfill exactly 2 patterns");
        // pattern[0] untouched — still has the original single entry
        assert_eq!(patterns[0].occurrence_history, vec!["2026-03-01T00:00:00Z"]);
        // pattern[1] seeded with its last_seen
        assert_eq!(patterns[1].occurrence_history.len(), 1);
        assert_eq!(patterns[1].occurrence_history[0], ts_b);
        // pattern[2] seeded with its last_seen
        assert_eq!(patterns[2].occurrence_history.len(), 1);
        assert_eq!(patterns[2].occurrence_history[0], ts_c);
    }

}

#[cfg(test)]
mod wake_feedback_tests {
    use super::*;

    fn assoc(id: &str, conf: f64) -> Association {
        Association {
            id: id.into(),
            patterns_linked: vec![],
            hypothesis: format!("hyp {id}"),
            confidence: conf,
            actionable: true,
            suggested_rule: Some("r".into()),
            promoted: true,
            dismissed: false,
            auto_intention_id: None,
            patterns_linked_stable: vec![],
            last_seen: None,
            covered_by: None,
        }
    }

    const ID: &str = "11111111-2222-3333-4444-555555555555";

    fn row(ts: &str, rating: &str) -> String {
        format!("{{\"insight_id\":\"{ID}\",\"rating\":\"{rating}\",\"ts\":\"{ts}\"}}\n")
    }

    #[test]
    fn history_is_not_replayed_on_first_use() {
        let mut a = vec![assoc(ID, 0.8)];
        let ledger = row("2026-10-01T00:00:00Z", "down");
        let (n, w) = apply_wake_feedback(&mut a, &ledger, None);
        assert_eq!(n, 0);
        assert_eq!(a[0].confidence, 0.8);
        assert!(w.is_some());
    }

    #[test]
    fn a_vote_lands_once_however_many_passes_run() {
        let mut a = vec![assoc(ID, 0.8)];
        let mut ledger = row("2026-10-01T00:00:00Z", "down");
        let (_, w) = apply_wake_feedback(&mut a, &ledger, None);
        ledger.push_str(&row("2026-10-02T00:00:00Z", "down"));
        let mut mark = w;
        for _ in 0..6 {
            let (_, next) = apply_wake_feedback(&mut a, &ledger, mark);
            mark = next;
        }
        assert!((a[0].confidence - 0.7).abs() < 1e-9, "one down-vote, once: {}", a[0].confidence);
        assert!(!a[0].dismissed);
        assert!(!a[0].promoted);
    }
}
