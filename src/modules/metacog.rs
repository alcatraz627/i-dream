//! Metacognitive Monitor — samples and analyzes reasoning quality.
//!
//! Captures execution unit metadata during sessions, runs batch analysis
//! post-session to assess confidence calibration, bias detection, and
//! strategy quality.

use crate::api::ClaudeClient;
use crate::config::{Config, expand_tilde};
use crate::modules::Module;
use crate::store::Store;
use crate::transcript;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use tracing::{info, warn};

/// Per-module ledger of sessions we've already ingested. Stored at
/// `metacog/processed.json` so repeated consolidation cycles don't
/// re-sample the same transcripts. Maps session_id → file size at last
/// processing time — a session is re-queued when its current size exceeds
/// the stored size (new turns appended to a live JSONL file).
#[derive(Debug, Default, Serialize, Deserialize)]
struct ProcessedState {
    sessions: HashMap<String, u64>,
    /// How many times a call over each session came back unusable.
    #[serde(default)]
    refusals: HashMap<String, u32>,
    /// Owner corrections already answered for, by session. They are not sent
    /// again while the rest of a long session waits its turn.
    #[serde(default)]
    read_corrections: HashMap<String, Vec<String>>,
}

impl ProcessedState {
    fn note_corrections<'a>(&mut self, sent: impl IntoIterator<Item = &'a &'a ExecutionUnit>) {
        for u in sent.into_iter().filter(|u| u.input.is_correction) {
            let read = self.read_corrections.entry(u.session_id.clone()).or_default();
            if !read.contains(&u.unit_id) {
                read.push(u.unit_id.clone());
            }
        }
    }
}

/// When metacog looked and no session had anything new. The health check reads
/// it, so a quiet night does not count as metacog having stopped.
pub const QUIET_LEDGER: &str = "metacog/quiet.jsonl";

/// How many unusable answers a session gets before it is given up on, so a
/// batch the model keeps refusing stops costing a call every run.
const MAX_REFUSALS: u32 = 3;

/// Sessions with an owner correction that was left out of the call.
fn unread_corrections<'a>(units: &'a [ExecutionUnit], sent: &[&ExecutionUnit]) -> HashSet<&'a str> {
    let sent_ids: HashSet<&str> = sent.iter().map(|u| u.unit_id.as_str()).collect();
    units
        .iter()
        .filter(|u| u.input.is_correction && !sent_ids.contains(u.unit_id.as_str()))
        .map(|u| u.session_id.as_str())
        .collect()
}

/// The sessions whose every sampled unit went into the call. A session with
/// no sampled units has nothing to read and counts as read; one with a unit
/// left out of the call stays queued for the next run.
///
/// When no session fits whole, the sessions that had any unit in the call
/// count as read instead. Without that, a queue of long sessions never moves:
/// each run re-reads the same sessions and none is ever retired.
///
/// A session with an unsent owner correction is never counted as read.
fn sessions_read(
    seen: &[(String, u64)],
    units: &[ExecutionUnit],
    sent: &[&ExecutionUnit],
) -> Vec<(String, u64)> {
    let sent_ids: HashSet<&str> = sent.iter().map(|u| u.unit_id.as_str()).collect();
    let held = unread_corrections(units, sent);
    // Per session: (units sampled, units sent).
    let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
    for u in units {
        let c = counts.entry(u.session_id.as_str()).or_default();
        c.0 += 1;
        c.1 += usize::from(sent_ids.contains(u.unit_id.as_str()));
    }
    let count = |sid: &str| counts.get(sid).copied().unwrap_or((0, 0));
    let whole_with_units = seen.iter().any(|(sid, _)| {
        let (total, sent_n) = count(sid);
        total > 0 && sent_n == total
    });
    let partial_ok = !whole_with_units && !sent.is_empty();
    seen.iter()
        .filter(|(sid, _)| {
            let (total, sent_n) = count(sid);
            !held.contains(sid.as_str()) && (sent_n == total || (partial_ok && sent_n > 0))
        })
        .cloned()
        .collect()
}

/// Count one unusable answer against each session in the call. Returns the
/// sessions that have now used up their tries and should be retired.
fn record_refusal(state: &mut ProcessedState, seen: &[(String, u64)]) -> Vec<(String, u64)> {
    let mut retired = vec![];
    for (sid, size) in seen {
        let n = state.refusals.entry(sid.clone()).or_insert(0);
        *n += 1;
        if *n >= MAX_REFUSALS {
            state.refusals.remove(sid);
            retired.push((sid.clone(), *size));
        }
    }
    retired
}

#[derive(Deserialize)]
struct LlmCalibration {
    calibration_score: f64,
    overconfident_count: u64,
    underconfident_count: u64,
    well_calibrated_count: u64,
    #[serde(default)]
    biases_detected: Vec<String>,
    #[serde(default)]
    recommendations: Vec<String>,
}

/// Result of a scan+sample pass. Used by [`MetacogModule::run`] and
/// directly unit-testable without a live [`ClaudeClient`].
#[derive(Debug, Default)]
pub struct SampleBatch {
    pub units: Vec<ExecutionUnit>,
    /// Sessions scanned this pass, each paired with the file size at scan
    /// time. Passed to `persist_processed` to update the staleness ledger.
    pub sessions_seen: Vec<(String, u64)>,
    pub sessions_scanned: u64,
    /// New or grown sessions whose file could not be read.
    pub unreadable: u64,
}

/// A sampled unit of execution.
#[derive(Debug, Serialize, Deserialize)]
pub struct ExecutionUnit {
    pub unit_id: String,
    pub session_id: String,
    pub timestamp: DateTime<Utc>,
    pub input: InputMeta,
    pub tools: Vec<ToolUseMeta>,
    pub output: OutputMeta,
    pub outcome: OutcomeMeta,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct InputMeta {
    pub message_hash: String,
    pub message_length: usize,
    pub topic_keywords: Vec<String>,
    pub is_correction: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ToolUseMeta {
    pub name: String,
    pub target: Option<String>,
    pub success: bool,
    pub duration_ms: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct OutputMeta {
    pub message_length: usize,
    pub code_blocks: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct OutcomeMeta {
    pub user_reaction: Reaction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Reaction {
    Accepted,
    Corrected,
    Ignored,
    Unknown,
}

/// Real-time per-tool activity sample, written when a `PostToolUse` hook
/// event arrives at the daemon. This is the *heartbeat* counterpart to
/// [`ExecutionUnit`] — a lightweight ping that lands in
/// `metacog/activity.jsonl` as tool calls happen, separate from the
/// deep post-session sampling that reads full transcripts.
///
/// Downstream use cases:
/// - Consolidation runs can count activity per session to prioritize
///   which transcripts to deep-sample first.
/// - Operational visibility — `status` can show recent tool-call rates.
/// - Cross-correlation with dream cycles — tie a tool spike to a later
///   learning extracted by the dreaming module.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolActivitySample {
    /// Daemon-side receive timestamp.
    pub received_at: DateTime<Utc>,
    /// Tool name as reported by the PostToolUse hook (e.g. "Read", "Edit").
    pub tool: String,
    /// Hook-side timestamp (unix seconds) from the shell script.
    pub hook_ts: i64,
}

/// Per-session calibration record.
#[derive(Debug, Serialize, Deserialize)]
pub struct CalibrationEntry {
    pub date: String,
    pub session_id: String,
    pub units_sampled: u64,
    pub calibration_score: f64,
    pub overconfident_count: u64,
    pub underconfident_count: u64,
    pub well_calibrated_count: u64,
    pub biases_detected: Vec<String>,
    #[serde(default)]
    pub recommendations: Vec<String>,
}

/// Adaptive effort level for metacognitive analysis. Chosen dynamically
/// based on input signals (unit count, novelty, dream insight freshness,
/// correction density, and available budget).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EffortLevel {
    /// Minimal analysis — few units, no novelty, tight budget.
    /// Skips prior calibration history and dream cross-referencing.
    Light,
    /// Default analysis — moderate input, some novelty detected.
    /// Includes recent calibration trend in prompt.
    Standard,
    /// Deep analysis — many units, high novelty/correction density,
    /// or fresh dream insights. Includes full calibration history
    /// and dream insights for cross-referencing.
    Deep,
}

/// Parameters derived from an effort level. Controls every tunable
/// knob in the analysis call so that `run()` has no hardcoded constants.
#[derive(Debug, Clone)]
pub struct EffortParams {
    /// Max chars of serialized execution units to include in the prompt.
    pub sample_budget_chars: usize,
    /// Max tokens for the LLM response.
    pub max_response_tokens: u32,
    /// LLM temperature — lower for precise measurement, higher for
    /// creative insight at Deep level.
    pub temperature: f64,
    /// Include recent calibration history entries in the system prompt.
    pub include_calibration_history: bool,
    /// Include dream insights for cross-referencing.
    pub include_dream_insights: bool,
    /// Number of recent calibration entries to include (when enabled).
    pub calibration_lookback: usize,
}

impl EffortLevel {
    /// Map effort level to concrete analysis parameters.
    pub fn params(&self) -> EffortParams {
        match self {
            EffortLevel::Light => EffortParams {
                sample_budget_chars: 15_000,
                max_response_tokens: 1024,
                temperature: 0.1,
                include_calibration_history: false,
                include_dream_insights: false,
                calibration_lookback: 0,
            },
            EffortLevel::Standard => EffortParams {
                sample_budget_chars: 40_000,
                max_response_tokens: 4096,
                temperature: 0.2,
                include_calibration_history: true,
                include_dream_insights: false,
                calibration_lookback: 3,
            },
            EffortLevel::Deep => EffortParams {
                sample_budget_chars: 80_000,
                max_response_tokens: 8192,
                temperature: 0.4,
                include_calibration_history: true,
                include_dream_insights: true,
                calibration_lookback: 7,
            },
        }
    }
}

/// Input signals used by the effort classifier.
#[derive(Debug, Default)]
pub struct EffortSignals {
    /// Number of sampled execution units available for analysis.
    pub unit_count: usize,
    /// Fraction of sampled units that are corrections (0.0–1.0).
    pub correction_density: f64,
    /// How many biases in the current batch are NOT in recent calibration
    /// history — higher means more novel patterns to investigate.
    pub novelty_score: f64,
    /// Whether new dream insights were promoted since the last metacog run.
    pub fresh_dream_insights: bool,
    /// Token budget allocated by the daemon for this cycle.
    pub budget_tokens: u64,
}

impl EffortSignals {
    /// Classify input signals into an effort level.
    pub fn classify(&self) -> EffortLevel {
        // Budget gate: if the daemon gave us very little budget, cap at Light
        // regardless of other signals. The daemon allocates budget/2 to metacog,
        // and a Light run uses ~1-2k tokens. Standard uses ~4-6k. Deep ~8-12k.
        if self.budget_tokens < 3_000 {
            return EffortLevel::Light;
        }
        if self.budget_tokens < 8_000 {
            // Can't afford Deep — cap at Standard
            return std::cmp::min(self.score_based_level(), EffortLevel::Standard);
        }

        self.score_based_level()
    }

    /// Score-based classification ignoring budget constraints.
    fn score_based_level(&self) -> EffortLevel {
        let mut score: f64 = 0.0;

        // Unit count contribution: few units → low effort needed
        score += match self.unit_count {
            0..=5 => 0.0,
            6..=20 => 1.0,
            _ => 2.0,
        };

        // Correction density: high corrections → deep investigation
        if self.correction_density > 0.3 {
            score += 2.0;
        } else if self.correction_density > 0.1 {
            score += 1.0;
        }

        // Novelty: new patterns warrant deeper analysis
        if self.novelty_score > 0.5 {
            score += 2.0;
        } else if self.novelty_score > 0.2 {
            score += 1.0;
        }

        // Dream insight freshness: cross-reference opportunity
        if self.fresh_dream_insights {
            score += 1.5;
        }

        match score as u32 {
            0..=1 => EffortLevel::Light,
            2..=3 => EffortLevel::Standard,
            _ => EffortLevel::Deep,
        }
    }
}

/// Never send fewer sample chars than this, even on a starved budget.
const MIN_SAMPLE_CHARS: usize = 4_000;

/// How many chars of execution units fit in this cycle's token budget once
/// the call overhead, the system prompt and the response are paid for,
/// capped at the effort level's own ceiling. Same idea as SWS's dump sizing.
fn sample_char_budget(budget: u64, response_tokens: u32, system_chars: usize, max_chars: usize) -> usize {
    let fixed = crate::modules::dreaming::CALL_OVERHEAD_TOKENS
        + response_tokens as u64
        + (system_chars / 4) as u64;
    let chars = (budget.saturating_sub(fixed) * 4) as usize;
    chars.clamp(MIN_SAMPLE_CHARS, max_chars.max(MIN_SAMPLE_CHARS))
}

/// Implement Ord so we can use std::cmp::min for budget capping.
impl PartialOrd for EffortLevel {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for EffortLevel {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let rank = |e: &EffortLevel| match e {
            EffortLevel::Light => 0,
            EffortLevel::Standard => 1,
            EffortLevel::Deep => 2,
        };
        rank(self).cmp(&rank(other))
    }
}

pub struct MetacogModule<'a> {
    config: &'a Config,
    store: &'a Store,
}

/// A turn where something went wrong: the owner corrected Claude, or two tool
/// calls failed in a row. These teach the most, so they are always sampled and
/// are the last to be cut for budget.
fn is_trigger_unit(unit: &ExecutionUnit) -> bool {
    unit.input.is_correction || unit.tools.windows(2).any(|w| !w[0].success && !w[1].success)
}

/// Lowest goes first: the owner's corrections, then other turns that went
/// wrong, then the rest.
fn send_rank(unit: &ExecutionUnit) -> u8 {
    match (unit.input.is_correction, is_trigger_unit(unit)) {
        (true, _) => 0,
        (false, true) => 1,
        _ => 2,
    }
}

/// Cut a correction down so that it fits even the smallest call. One too big
/// to send would hold its session in the queue for good.
fn trim_correction(unit: &mut ExecutionUnit) {
    let cut = |s: &mut String, max: usize| {
        if let Some((end, _)) = s.char_indices().nth(max) {
            s.truncate(end);
        }
    };
    unit.tools.truncate(12);
    for target in unit.tools.iter_mut().filter_map(|t| t.target.as_mut()) {
        cut(target, 100);
    }
    for word in &mut unit.input.topic_keywords {
        cut(word, 40);
    }
}

impl<'a> MetacogModule<'a> {
    pub fn new(config: &'a Config, store: &'a Store) -> Self {
        Self { config, store }
    }

    /// The ids of the units already in the samples log. A damaged row is
    /// passed over.
    fn saved_unit_ids(&self) -> HashSet<String> {
        #[derive(Deserialize)]
        struct Row {
            unit_id: String,
        }
        let Ok(file) = std::fs::File::open(self.store.path("metacog/samples.jsonl")) else {
            return HashSet::new();
        };
        std::io::BufRead::lines(std::io::BufReader::new(file))
            .map_while(std::result::Result::ok)
            .filter_map(|line| serde_json::from_str::<Row>(&line).ok())
            .map(|row| row.unit_id)
            .collect()
    }

    /// Determine if a unit should be sampled based on config and triggers.
    pub fn should_sample(&self, unit: &ExecutionUnit) -> bool {
        if is_trigger_unit(unit) {
            return true;
        }

        // Random sampling
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        unit.unit_id.hash(&mut hasher);
        let hash_val = hasher.finish();
        let sample_threshold = (self.config.modules.metacog.sample_rate * u64::MAX as f64) as u64;
        hash_val < sample_threshold
    }

    /// Scan the configured projects directory, parse any sessions we
    /// haven't seen before, and return the set of execution units
    /// that pass [`should_sample`]. Also appends the sampled units
    /// to `metacog/samples.jsonl` as a durable audit trail.
    ///
    /// Pure w.r.t. the Claude API — no network calls. Extracted from
    /// [`run`] so the scanning/sampling path is testable without a
    /// live [`ClaudeClient`].
    pub fn load_new_samples(&self) -> Result<SampleBatch> {
        let projects_dir = expand_tilde(&self.config.ingestion.projects_dir);
        let files = transcript::scan_interactive(&projects_dir)?;

        // Load ledger of previously-processed sessions.
        let processed: ProcessedState = if self.store.exists("metacog/processed.json") {
            self.store
                .read_json("metacog/processed.json")
                .unwrap_or_default()
        } else {
            ProcessedState::default()
        };

        let max_sessions = self.config.ingestion.max_sessions_per_scan as usize;
        let max_per_session = self.config.modules.metacog.max_samples_per_session as usize;

        let mut batch = SampleBatch::default();
        let mut saved = self.saved_unit_ids();

        for file in &files {
            if batch.sessions_scanned as usize >= max_sessions {
                break;
            }
            // Re-scan only if the file has grown since last processing.
            // A stored size of 0 means we can't stat the file — include it
            // to be safe. This mirrors the dreaming module's staleness check.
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
                    batch.unreadable += 1;
                    continue;
                }
            };

            let units = transcript::into_execution_units(&entries, &file.session_id);
            let read = processed.read_corrections.get(&file.session_id);
            let mut sampled: Vec<ExecutionUnit> = units
                .into_iter()
                .filter(|u| self.should_sample(u))
                .filter(|u| !read.is_some_and(|ids| ids.contains(&u.unit_id)))
                .collect();
            sampled.sort_by_key(send_rank);
            // The per-session cap never cuts a correction.
            let corrections = sampled.iter().filter(|u| u.input.is_correction).count();
            sampled.truncate(max_per_session.max(corrections));
            sampled.iter_mut().filter(|u| u.input.is_correction).for_each(trim_correction);

            // Append each sampled unit to the canonical samples log. A queued
            // session is read again each night, so a saved unit is skipped.
            for unit in sampled.iter().filter(|u| saved.insert(u.unit_id.clone())) {
                if let Err(e) = self.store.append_jsonl("metacog/samples.jsonl", unit) {
                    warn!("failed to persist metacog sample: {e:#}");
                }
            }

            batch.units.extend(sampled);
            batch
                .sessions_seen
                .push((file.session_id.clone(), current_size));
            batch.sessions_scanned += 1;
        }

        Ok(batch)
    }
}

impl<'a> Module for MetacogModule<'a> {
    fn should_run(&self) -> Result<bool> {
        if !self.config.modules.metacog.enabled {
            return Ok(false);
        }

        // Check if there are unanalyzed samples
        // TODO: Compare sample count vs audit count
        Ok(true)
    }

    async fn run(&self, client: &ClaudeClient, budget: u64) -> Result<u64> {
        info!("Running metacognitive analysis on recent session samples");

        let batch = self.load_new_samples()?;

        if batch.units.is_empty() {
            info!(
                "Metacog: no new samples (scanned {} sessions), skipping API call",
                batch.sessions_scanned
            );
            // Sessions that were read but gave no units, or could not be read,
            // are not a quiet night: a broken sampler looks the same.
            if batch.sessions_scanned == 0 && batch.unreadable == 0 {
                self.store.append_jsonl(QUIET_LEDGER, &serde_json::json!({ "ts": Utc::now() }))?;
            }
            // Still record that we looked at these sessions so we don't
            // rescan empty ones forever.
            self.persist_processed(&batch.sessions_seen, &[])?;
            return Ok(0);
        }

        info!(
            "Metacog: sampled {} units from {} new sessions",
            batch.units.len(),
            batch.sessions_scanned
        );

        // ── Adaptive effort classification ──────────────────────
        let signals = self.compute_effort_signals(&batch, budget);
        let effort = signals.classify();
        let params = effort.params();

        info!(
            "Metacog effort: {:?} (units={}, corrections={:.0}%, novelty={:.2}, dream_fresh={}, budget={})",
            effort,
            signals.unit_count,
            signals.correction_density * 100.0,
            signals.novelty_score,
            signals.fresh_dream_insights,
            budget,
        );

        // ── Build system prompt, enriched at higher effort levels ──
        let mut system_prompt = r#"You are a background analysis subprocess. Output ONLY raw JSON — no markdown, no code fences, no decorative formatting, no "★ Insight" blocks or similar stylistic elements.

You are analyzing execution units from Claude Code sessions
for metacognitive assessment. For each unit, assess:

1. Confidence calibration: Was expressed confidence appropriate for the outcome?
   Score: -1.0 (overconfident+wrong) to +1.0 (well-calibrated)
2. Strategy quality: Was the approach efficient? Score 0-1.
3. Bias indicators: List any detected biases (anchoring, sunk cost, authority)
4. Error pattern match: Does this match known error patterns?

Then provide session-level assessment:
- Overall calibration score (-1.0 to +1.0)
- Dominant biases detected
- Recommended adjustments

Output as JSON matching this shape:
{
  "calibration_score": number,
  "overconfident_count": integer,
  "underconfident_count": integer,
  "well_calibrated_count": integer,
  "biases_detected": [string],
  "recommendations": [string]
}"#
        .to_string();

        // Enrich prompt with calibration history at Standard+Deep
        if params.include_calibration_history
            && let Some(history) = self.format_calibration_history(params.calibration_lookback)
        {
            system_prompt.push_str("\n\n--- CALIBRATION HISTORY ---\n");
            system_prompt.push_str(&history);
            system_prompt.push_str("\n\nCompare current findings against this history. Flag biases that are NEW (not seen before) vs RECURRING. For recurring biases, note if the situation has improved or worsened. Deprioritize recommending fixes for issues already flagged in prior cycles unless they show no improvement.");
        }

        // Enrich prompt with dream insights at Deep level
        if params.include_dream_insights
            && let Some(insights) = self.load_dream_insights_context()
        {
            system_prompt.push_str("\n\n--- DREAM INSIGHTS (cross-reference) ---\n");
            system_prompt.push_str(&insights);
            system_prompt.push_str("\n\nCross-reference the execution patterns above against these dream-synthesized insights. Note any execution units where an existing insight was violated or confirmed. Add a 'cross_references' array to your output with brief notes.");
        }

        // Compact JSON (not pretty) to keep token cost down. Fit as many
        // complete units as possible within the effort-level's char budget
        // instead of raw-truncating (which would send malformed JSON).
        // The owner's corrections go first, then other turns that went wrong,
        // then newer sessions before older ones.
        let sample_budget = sample_char_budget(
            budget,
            params.max_response_tokens,
            system_prompt.len(),
            params.sample_budget_chars,
        );
        let total_units = batch.units.len();
        let budget_units = units_within_budget(&batch.units, sample_budget);
        let analyzed_count = budget_units.len();
        if analyzed_count == 0 {
            // Every unit is bigger than the budget, so they can never be sent.
            // Mark the sessions done and spend nothing.
            warn!(
                "Metacog: none of {total_units} units fits the {}k-char budget, skipping the call",
                sample_budget / 1000
            );
            self.persist_processed(&batch.sessions_seen, &[])?;
            return Ok(0);
        }
        let serialized = serde_json::to_string(&budget_units)?;

        if analyzed_count < total_units {
            info!(
                "Metacog: analyzing {}/{} units (budget-limited to {}k chars)",
                analyzed_count,
                total_units,
                sample_budget / 1000,
            );
        }

        // The instruction lives in the system prompt; the user message is
        // only the data, so the transcript text cannot pose as the task.
        system_prompt.push_str("\n\nThe user message is a JSON array of the execution units to analyze.");
        let prompt = serialized;

        let response = client
            .analyze(
                &system_prompt,
                &prompt,
                &self.config.budget.model,
                params.max_response_tokens,
                params.temperature,
            )
            .await?;

        // Strip markdown fences from LLM response (same issue as REM/introspection).
        let cleaned = super::parse_json_codeblock(&response.content)
            .unwrap_or_else(|| response.content.trim().to_string());

        // Persist the audit response. Store the cleaned JSON as a parsed value
        // (not double-encoded string) when possible.
        let audit_name = Store::timestamped_name("audit", "json");
        let audit_path = format!("metacog/audits/{audit_name}");
        let response_value = serde_json::from_str::<serde_json::Value>(&cleaned)
            .unwrap_or_else(|_| serde_json::Value::String(cleaned.clone()));
        if let Err(e) = self.store.write_json(
            &audit_path,
            &serde_json::json!({
                "timestamp": Utc::now(),
                "sessions": batch.sessions_seen,
                "units_analyzed": analyzed_count,
                "units_total": total_units,
                "tokens_used": response.tokens_used,
                "effort_level": effort,
                "effort_signals": {
                    "unit_count": signals.unit_count,
                    "correction_density": signals.correction_density,
                    "novelty_score": signals.novelty_score,
                    "fresh_dream_insights": signals.fresh_dream_insights,
                    "budget_tokens": signals.budget_tokens,
                },
                "response": response_value,
            }),
        ) {
            warn!("failed to persist metacog audit: {e:#}");
        }

        // Parse the LLM response and append to calibration.jsonl.
        match serde_json::from_str::<LlmCalibration>(&cleaned) {
            Ok(llm) => {
                let entry = CalibrationEntry {
                    date: Utc::now().format("%Y-%m-%d").to_string(),
                    // The session of the first unit sent: a corrected one
                    // when the call holds any correction.
                    session_id: budget_units.first().map(|u| u.session_id.clone()).unwrap_or_default(),
                    units_sampled: analyzed_count as u64,
                    calibration_score: llm.calibration_score,
                    overconfident_count: llm.overconfident_count,
                    underconfident_count: llm.underconfident_count,
                    well_calibrated_count: llm.well_calibrated_count,
                    biases_detected: llm.biases_detected,
                    recommendations: llm.recommendations,
                };
                if let Err(e) = self.store.append_jsonl("metacog/calibration.jsonl", &entry) {
                    warn!("failed to persist calibration entry: {e:#}");
                }
                // Only a usable answer retires sessions, and only those whose
                // units were all in the call; the rest wait for the next run.
                self.persist_processed(
                    &sessions_read(&batch.sessions_seen, &batch.units, &budget_units),
                    &budget_units,
                )?;
            }
            Err(e) => {
                warn!("metacog: failed to parse LLM calibration response, sessions stay queued: {e:#}");
                self.note_refusal(&batch.sessions_seen, &batch.units, &budget_units)?;
            }
        }

        // Prune samples.jsonl — keep only entries from the last 30 days.
        // Without this the file grows without bound; 8k+ entries → 21 MB
        // seen in practice, and the truncation warning fires every cycle.
        if let Err(e) = self.trim_old_samples(30) {
            warn!("metacog sample pruning failed (non-fatal): {e:#}");
        }

        info!(
            "Metacog analysis complete ({} tokens)",
            response.tokens_used
        );
        Ok(response.tokens_used)
    }
}

/// The units that fit in `budget_chars` once serialized as a JSON array,
/// newest first. A unit too big on its own is skipped, not a stopping point,
/// so one huge session cannot starve the rest.
fn units_within_budget(units: &[ExecutionUnit], budget_chars: usize) -> Vec<&ExecutionUnit> {
    let mut picked = Vec::new();
    let mut running_len = 2usize; // the "[]" wrapper
    let mut ordered: Vec<&ExecutionUnit> = units.iter().collect();
    ordered.sort_by_key(|u| send_rank(u));
    for unit in ordered {
        let Ok(json) = serde_json::to_string(unit) else { continue };
        let sep = usize::from(!picked.is_empty());
        if running_len + sep + json.len() > budget_chars {
            continue;
        }
        running_len += sep + json.len();
        picked.push(unit);
    }
    picked
}

impl<'a> MetacogModule<'a> {
    /// Build effort signals from the current batch and persisted state.
    /// This is the bridge between raw data and the effort classifier.
    fn compute_effort_signals(&self, batch: &SampleBatch, budget_tokens: u64) -> EffortSignals {
        let unit_count = batch.units.len();

        // Correction density
        let correction_count = batch.units.iter().filter(|u| u.input.is_correction).count();
        let correction_density = if unit_count > 0 {
            correction_count as f64 / unit_count as f64
        } else {
            0.0
        };

        // Novelty: compare current batch's bias signals against recent calibration
        let novelty_score = self.compute_novelty_score(batch);

        // Dream insight freshness: check if insights.md was modified since
        // the last metacog audit timestamp
        let fresh_dream_insights = self.check_dream_freshness();

        EffortSignals {
            unit_count,
            correction_density,
            novelty_score,
            fresh_dream_insights,
            budget_tokens,
        }
    }

    /// Estimate novelty by checking how many recent calibration entries
    /// reported the same biases. If the last N entries all found the same
    /// biases, novelty is low. If corrections or multi-failure triggers
    /// are present (which indicate new problem types), novelty is higher.
    fn compute_novelty_score(&self, batch: &SampleBatch) -> f64 {
        // Load recent calibration entries
        let entries = self.load_recent_calibrations(5);
        if entries.is_empty() {
            // No history → everything is novel
            return 1.0;
        }

        // Collect all biases seen in recent history
        let mut historical_biases: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for entry in &entries {
            for bias in &entry.biases_detected {
                // Normalize: lowercase, trim
                historical_biases.insert(bias.to_lowercase().trim().to_string());
            }
        }

        // Check what fraction of the current batch has trigger-based samples
        // (corrections, consecutive failures) — these indicate new problem types
        let trigger_count = batch
            .units
            .iter()
            .filter(|u| {
                is_trigger_unit(u)
            })
            .count();

        let trigger_ratio = if batch.units.is_empty() {
            0.0
        } else {
            trigger_count as f64 / batch.units.len() as f64
        };

        // Score: high trigger ratio = novel problems; also boost if calibration
        // scores have been trending (variance indicates instability worth investigating)
        let score_variance = if entries.len() >= 2 {
            let mean =
                entries.iter().map(|e| e.calibration_score).sum::<f64>() / entries.len() as f64;
            let var = entries
                .iter()
                .map(|e| (e.calibration_score - mean).powi(2))
                .sum::<f64>()
                / entries.len() as f64;
            var.sqrt() // standard deviation
        } else {
            0.0
        };

        // Combine: trigger ratio (0-1) + stddev contribution (0-0.5)
        // Clamp to 0-1 range
        (trigger_ratio + score_variance.min(0.5)).min(1.0)
    }

    /// Load the N most recent calibration entries from calibration.jsonl.
    fn load_recent_calibrations(&self, n: usize) -> Vec<CalibrationEntry> {
        let path = self.store.path("metacog/calibration.jsonl");
        if !path.exists() {
            return Vec::new();
        }
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => return Vec::new(),
        };

        let mut entries: Vec<CalibrationEntry> = content
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();

        // Take the last N entries (most recent)
        if entries.len() > n {
            entries.drain(..entries.len() - n);
        }
        entries
    }

    /// Check if dream insights have been updated since the last metacog audit.
    fn check_dream_freshness(&self) -> bool {
        let insights_path = self.store.path("dreams/insights.md");
        let audits_dir = self.store.path("metacog/audits");

        let insights_mtime = std::fs::metadata(&insights_path)
            .and_then(|m| m.modified())
            .ok();
        let latest_audit_mtime = std::fs::read_dir(&audits_dir).ok().and_then(|entries| {
            entries
                .filter_map(|e| e.ok())
                .filter_map(|e| e.metadata().ok().and_then(|m| m.modified().ok()))
                .max()
        });

        match (insights_mtime, latest_audit_mtime) {
            (Some(insight_t), Some(audit_t)) => insight_t > audit_t,
            (Some(_), None) => true, // insights exist but no audits yet
            _ => false,
        }
    }

    /// Load recent dream insights text for inclusion in the Deep analysis prompt.
    fn load_dream_insights_context(&self) -> Option<String> {
        let path = self.store.path("dreams/insights.md");
        let content = std::fs::read_to_string(&path).ok()?;
        // Take first ~4000 chars to avoid bloating the prompt
        if content.len() > 4000 {
            Some(content[..4000].to_string())
        } else {
            Some(content)
        }
    }

    /// Build the calibration history context string for enriched prompts.
    fn format_calibration_history(&self, lookback: usize) -> Option<String> {
        let entries = self.load_recent_calibrations(lookback);
        if entries.is_empty() {
            return None;
        }

        let mut lines = vec!["Recent calibration history (newest first):".to_string()];
        for entry in entries.iter().rev() {
            lines.push(format!(
                "- {} | score={:.2} | overconfident={} underconfident={} calibrated={} | biases: {}",
                entry.date,
                entry.calibration_score,
                entry.overconfident_count,
                entry.underconfident_count,
                entry.well_calibrated_count,
                entry.biases_detected.join(", "),
            ));
        }
        Some(lines.join("\n"))
    }

    /// Remove samples older than `keep_days` from `metacog/samples.jsonl`.
    /// Rewrites the file in-place. No-ops if the file doesn't exist or is
    /// already within the retention window.
    fn trim_old_samples(&self, keep_days: i64) -> Result<()> {
        let path = self.store.path("metacog/samples.jsonl");
        if !path.exists() {
            return Ok(());
        }

        let content = std::fs::read_to_string(&path)?;
        let cutoff = Utc::now() - chrono::Duration::days(keep_days);

        let kept: Vec<&str> = content
            .lines()
            .filter(|line| {
                // Keep lines whose timestamp field is on or after the cutoff.
                // Lines that don't parse (e.g. blank lines, corrupt entries)
                // are kept rather than silently discarded.
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(line)
                    && let Some(ts_str) = val.get("timestamp").and_then(|v| v.as_str())
                    && let Ok(ts) = ts_str.parse::<DateTime<Utc>>()
                {
                    return ts >= cutoff;
                }
                true
            })
            .collect();

        let original_count = content.lines().count();
        let kept_count = kept.len();
        if kept_count < original_count {
            let new_content = kept.join("\n") + if kept.is_empty() { "" } else { "\n" };
            std::fs::write(&path, new_content)?;
            info!(
                "Metacog samples pruned: {original_count} → {kept_count} entries \
                 (removed {} entries older than {keep_days} days)",
                original_count - kept_count
            );
        }

        Ok(())
    }

    /// Record an unusable answer for these sessions, retiring any that have
    /// used up their tries.
    fn note_refusal(
        &self,
        seen: &[(String, u64)],
        units: &[ExecutionUnit],
        sent: &[&ExecutionUnit],
    ) -> Result<()> {
        let mut state: ProcessedState = self.store.read_json("metacog/processed.json").unwrap_or_default();
        let held = unread_corrections(units, sent);
        for (sid, size) in record_refusal(&mut state, seen) {
            warn!("metacog: giving up on session {sid} after {MAX_REFUSALS} unusable answers");
            // What was asked about is given up; a correction never asked about
            // keeps the session queued.
            state.note_corrections(sent.iter().filter(|u| u.session_id == sid));
            if !held.contains(sid.as_str()) {
                state.sessions.insert(sid, size);
            }
        }
        self.store.write_json("metacog/processed.json", &state)?;
        Ok(())
    }

    /// Add newly-processed sessions (with their file sizes) to the ledger
    /// and persist. Storing the file size at scan time enables the staleness
    /// check in `load_new_samples` — a session is re-queued when its JSONL
    /// file has grown, meaning new turns have been appended.
    fn persist_processed(&self, sessions: &[(String, u64)], sent: &[&ExecutionUnit]) -> Result<()> {
        if sessions.is_empty() && sent.is_empty() {
            return Ok(());
        }
        let mut state: ProcessedState = if self.store.exists("metacog/processed.json") {
            self.store
                .read_json("metacog/processed.json")
                .unwrap_or_default()
        } else {
            ProcessedState::default()
        };
        state.note_corrections(sent);
        for (sid, size) in sessions {
            state.sessions.insert(sid.clone(), *size);
        }
        self.store.write_json("metacog/processed.json", &state)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_unit(id: &str, is_correction: bool, tools: Vec<ToolUseMeta>) -> ExecutionUnit {
        ExecutionUnit {
            unit_id: id.into(),
            session_id: "sess-001".into(),
            timestamp: Utc::now(),
            input: InputMeta {
                message_hash: "abc123".into(),
                message_length: 100,
                topic_keywords: vec!["test".into()],
                is_correction,
            },
            tools,
            output: OutputMeta {
                message_length: 200,
                code_blocks: 1,
            },
            outcome: OutcomeMeta {
                user_reaction: Reaction::Accepted,
            },
        }
    }

    fn tool(name: &str, success: bool) -> ToolUseMeta {
        ToolUseMeta {
            name: name.into(),
            target: None,
            success,
            duration_ms: 100,
        }
    }

    // ── should_sample: trigger-based sampling ─────────────────
    // The metacog monitor can't analyze every execution unit (too
    // expensive). Sampling strategy: always capture corrections and
    // failures (high signal), randomly sample the rest. This directly
    // controls the cost/insight tradeoff of the entire metacog module.

    #[test]
    fn sample_always_on_correction() {
        let config = Config::default();
        let store = Store::new(std::env::temp_dir().join("idream-test-metacog-corr")).unwrap();
        let module = MetacogModule::new(&config, &store);

        let unit = make_unit("unit-1", true, vec![tool("Read", true)]);
        assert!(
            module.should_sample(&unit),
            "Corrections must ALWAYS be sampled — they're the highest-signal events"
        );
    }

    #[test]
    fn sample_always_on_consecutive_failures() {
        let config = Config::default();
        let store = Store::new(std::env::temp_dir().join("idream-test-metacog-fail")).unwrap();
        let module = MetacogModule::new(&config, &store);

        let unit = make_unit(
            "unit-2",
            false,
            vec![
                tool("Edit", false),
                tool("Edit", false), // consecutive failures
            ],
        );
        assert!(
            module.should_sample(&unit),
            "Consecutive tool failures indicate a struggling strategy — must sample"
        );
    }

    #[test]
    fn sample_not_triggered_on_single_failure() {
        let config = Config::default();
        let store = Store::new(std::env::temp_dir().join("idream-test-metacog-single")).unwrap();
        let _module = MetacogModule::new(&config, &store);

        // Failure followed by success — not consecutive
        let unit = make_unit(
            "unit-3",
            false,
            vec![tool("Edit", false), tool("Edit", true)],
        );
        // This might or might not sample based on hash — we can't assert
        // it's definitely NOT sampled (hash might land in the 25% window).
        // But we CAN verify the consecutive failure path isn't triggered:
        let consecutive = unit
            .tools
            .windows(2)
            .filter(|w| !w[0].success && !w[1].success)
            .count();
        assert_eq!(
            consecutive, 0,
            "Single failure + success should not trigger consecutive failure path"
        );
    }

    #[test]
    fn sample_deterministic_for_same_unit_id() {
        let config = Config::default();
        let store = Store::new(std::env::temp_dir().join("idream-test-metacog-det")).unwrap();
        let module = MetacogModule::new(&config, &store);

        let unit = make_unit("deterministic-id", false, vec![tool("Read", true)]);
        let result1 = module.should_sample(&unit);
        let result2 = module.should_sample(&unit);
        assert_eq!(
            result1, result2,
            "Same unit_id must produce the same sampling decision (hash-based)"
        );
    }

    #[test]
    fn sample_rate_zero_never_samples_normal_units() {
        let mut config = Config::default();
        config.modules.metacog.sample_rate = 0.0;
        let store = Store::new(std::env::temp_dir().join("idream-test-metacog-zero")).unwrap();
        let module = MetacogModule::new(&config, &store);

        // Test 100 different unit IDs — none should be sampled
        for i in 0..100 {
            let unit = make_unit(&format!("unit-{i}"), false, vec![tool("Read", true)]);
            assert!(
                !module.should_sample(&unit),
                "With sample_rate=0, non-triggered units should never be sampled"
            );
        }
    }

    #[test]
    fn sample_rate_one_always_samples() {
        let mut config = Config::default();
        config.modules.metacog.sample_rate = 1.0;
        let store = Store::new(std::env::temp_dir().join("idream-test-metacog-one")).unwrap();
        let module = MetacogModule::new(&config, &store);

        for i in 0..100 {
            let unit = make_unit(&format!("unit-{i}"), false, vec![tool("Read", true)]);
            assert!(
                module.should_sample(&unit),
                "With sample_rate=1.0, all units should be sampled"
            );
        }
    }

    // ── Serde round-trips ─────────────────────────────────────

    #[test]
    fn execution_unit_serde_roundtrip() {
        let unit = make_unit("u-1", false, vec![tool("Read", true), tool("Edit", false)]);
        let json = serde_json::to_string(&unit).unwrap();
        let parsed: ExecutionUnit = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&parsed).unwrap(), json);
    }

    #[test]
    fn calibration_entry_serde_roundtrip() {
        let entry = CalibrationEntry {
            date: "2026-04-11".into(),
            session_id: "sess-001".into(),
            units_sampled: 12,
            calibration_score: 0.72,
            overconfident_count: 2,
            underconfident_count: 1,
            well_calibrated_count: 9,
            biases_detected: vec!["anchoring".into()],
            recommendations: vec!["slow down".into()],
        };
        let json = serde_json::to_string(&entry).unwrap();
        let parsed: CalibrationEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&parsed).unwrap(), json);
    }

    #[test]
    fn tool_activity_sample_serde_roundtrip() {
        let sample = ToolActivitySample {
            received_at: Utc::now(),
            tool: "Read".into(),
            hook_ts: 1712345679,
        };
        let json = serde_json::to_string(&sample).unwrap();
        let parsed: ToolActivitySample = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, sample);
    }

    #[test]
    fn reaction_variants_serde() {
        for reaction in [
            Reaction::Accepted,
            Reaction::Corrected,
            Reaction::Ignored,
            Reaction::Unknown,
        ] {
            let json = serde_json::to_string(&reaction).unwrap();
            let parsed: Reaction = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, reaction);
        }
    }

    // ── Effort classification ────────────────────────────────
    // The adaptive effort system prevents wasting expensive LLM tokens
    // on low-signal inputs while enabling deeper analysis when novel
    // patterns or high correction density warrant it.

    #[test]
    fn effort_light_for_few_units_no_novelty() {
        let signals = EffortSignals {
            unit_count: 3,
            correction_density: 0.0,
            novelty_score: 0.0,
            fresh_dream_insights: false,
            budget_tokens: 25_000,
        };
        assert_eq!(signals.classify(), EffortLevel::Light);
    }

    #[test]
    fn effort_standard_for_moderate_input() {
        let signals = EffortSignals {
            unit_count: 12,
            correction_density: 0.05,
            novelty_score: 0.3,
            fresh_dream_insights: false,
            budget_tokens: 25_000,
        };
        assert_eq!(signals.classify(), EffortLevel::Standard);
    }

    #[test]
    fn effort_deep_for_high_corrections_and_novelty() {
        let signals = EffortSignals {
            unit_count: 25,
            correction_density: 0.4,
            novelty_score: 0.6,
            fresh_dream_insights: true,
            budget_tokens: 25_000,
        };
        assert_eq!(signals.classify(), EffortLevel::Deep);
    }

    #[test]
    fn samples_shrink_to_fit_the_cycle_budget() {
        // 2026-10-20: a 22k budget picked Deep's 80k-char ceiling and spent 31k.
        let chars = sample_char_budget(22_284, 8_192, 8_000, 80_000);
        let spend = crate::modules::dreaming::CALL_OVERHEAD_TOKENS + 8_192 + 2_000 + (chars / 4) as u64;
        assert!(spend <= 22_284, "estimated spend {spend} fits the budget");
        assert_eq!(sample_char_budget(1_000_000, 8_192, 8_000, 80_000), 80_000, "ceiling holds");
        assert_eq!(sample_char_budget(0, 8_192, 8_000, 80_000), MIN_SAMPLE_CHARS, "floor holds");
    }

    #[test]
    fn effort_capped_by_low_budget() {
        // Even with high-signal inputs, a tiny budget forces Light
        let signals = EffortSignals {
            unit_count: 50,
            correction_density: 0.5,
            novelty_score: 0.9,
            fresh_dream_insights: true,
            budget_tokens: 2_000,
        };
        assert_eq!(
            signals.classify(),
            EffortLevel::Light,
            "Budget < 3000 must cap at Light regardless of other signals"
        );
    }

    #[test]
    fn effort_capped_at_standard_for_medium_budget() {
        let signals = EffortSignals {
            unit_count: 50,
            correction_density: 0.5,
            novelty_score: 0.9,
            fresh_dream_insights: true,
            budget_tokens: 5_000,
        };
        assert!(
            signals.classify() <= EffortLevel::Standard,
            "Budget 3000-8000 must cap at Standard"
        );
    }

    #[test]
    fn effort_dream_freshness_boosts_level() {
        // Without dream insights: Light
        let base = EffortSignals {
            unit_count: 8,
            correction_density: 0.0,
            novelty_score: 0.1,
            fresh_dream_insights: false,
            budget_tokens: 25_000,
        };
        // With dream insights: should be higher
        let boosted = EffortSignals {
            fresh_dream_insights: true,
            ..base
        };
        assert!(
            boosted.classify() >= base.classify(),
            "Fresh dream insights should raise or maintain effort level"
        );
    }

    #[test]
    fn effort_params_light_cheaper_than_deep() {
        let light = EffortLevel::Light.params();
        let deep = EffortLevel::Deep.params();
        assert!(light.sample_budget_chars < deep.sample_budget_chars);
        assert!(light.max_response_tokens < deep.max_response_tokens);
        assert!(light.temperature < deep.temperature);
        assert!(!light.include_calibration_history);
        assert!(!light.include_dream_insights);
        assert!(deep.include_calibration_history);
        assert!(deep.include_dream_insights);
    }

    #[test]
    fn effort_level_ordering() {
        assert!(EffortLevel::Light < EffortLevel::Standard);
        assert!(EffortLevel::Standard < EffortLevel::Deep);
        assert_eq!(
            std::cmp::min(EffortLevel::Deep, EffortLevel::Standard),
            EffortLevel::Standard
        );
    }

    #[test]
    fn effort_level_serde_roundtrip() {
        for level in [EffortLevel::Light, EffortLevel::Standard, EffortLevel::Deep] {
            let json = serde_json::to_string(&level).unwrap();
            let parsed: EffortLevel = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, level);
        }
    }

    #[test]
    fn compute_novelty_no_history_returns_one() {
        let config = Config::default();
        let store = Store::new(std::env::temp_dir().join("idream-test-metacog-novelty")).unwrap();
        let module = MetacogModule::new(&config, &store);

        let batch = SampleBatch {
            units: vec![make_unit("u-1", false, vec![tool("Read", true)])],
            sessions_seen: vec![("s1".into(), 100)],
            sessions_scanned: 1,
            unreadable: 0,
        };
        let score = module.compute_novelty_score(&batch);
        assert!(
            (score - 1.0).abs() < f64::EPSILON,
            "No calibration history → full novelty (1.0)"
        );
    }

    #[test]
    fn an_oversize_unit_is_skipped_not_a_wall_for_the_rest() {
        let big = make_unit("u-big", false, (0..40).map(|_| tool("Read", true)).collect());
        let small = make_unit("u-small", false, vec![tool("Read", true)]);
        let small_len = serde_json::to_string(&small).unwrap().len();
        assert!(serde_json::to_string(&big).unwrap().len() > small_len + 2);
        let units = vec![big, small];
        // The newest unit alone exceeds the budget; the next one fits.
        let picked = units_within_budget(&units, small_len + 2);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].unit_id, "u-small");
        let none = units_within_budget(&units, 1);
        assert!(none.is_empty(), "nothing fits, nothing is sent");
    }

    #[test]
    fn a_tight_budget_keeps_what_went_wrong_before_newer_routine_turns() {
        let routine = make_unit("u-routine", false, vec![tool("Read", true)]);
        let corrected = make_unit("u-corrected", true, vec![tool("Read", true)]);
        let failed = make_unit("u-failed", false, vec![tool("Bash", false), tool("Bash", false)]);
        let one = serde_json::to_string(&corrected).unwrap().len();
        let units = vec![routine, corrected, failed];
        let picked = units_within_budget(&units, one + 2);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].unit_id, "u-corrected", "the routine turn came first but was cut");
    }

    fn unit_in(session: &str, id: &str) -> ExecutionUnit {
        let mut u = make_unit(id, false, vec![tool("Read", true)]);
        u.session_id = session.into();
        u
    }

    #[test]
    fn an_oversize_batch_leaves_the_unsent_sessions_queued() {
        let units = vec![unit_in("s-new", "n1"), unit_in("s-old", "o1"), unit_in("s-old", "o2")];
        let seen = vec![("s-new".to_string(), 10), ("s-old".to_string(), 20), ("s-empty".to_string(), 30)];
        // Only the newest session's unit and one of s-old's two fit.
        let sent = vec![&units[0], &units[1]];
        let read = sessions_read(&seen, &units, &sent);
        let ids: Vec<&str> = read.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(ids, vec!["s-new", "s-empty"], "s-old had a unit left out, so it stays queued");
    }

    #[test]
    fn a_queue_of_sessions_too_long_to_send_whole_still_moves() {
        let units = vec![
            unit_in("s-a", "a1"),
            unit_in("s-a", "a2"),
            unit_in("s-b", "b1"),
            unit_in("s-b", "b2"),
            unit_in("s-c", "c1"),
            unit_in("s-c", "c2"),
        ];
        let seen = vec![("s-a".to_string(), 1), ("s-b".to_string(), 2), ("s-c".to_string(), 3)];
        // One unit from each of s-a and s-b fits; no session fits whole.
        let sent = vec![&units[0], &units[2]];
        let read = sessions_read(&seen, &units, &sent);
        let ids: Vec<&str> = read.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(ids, vec!["s-a", "s-b"], "the sessions read in part retire; s-c waits");
    }

    #[test]
    fn a_refused_batch_is_tried_a_bounded_number_of_times() {
        let seen = vec![("s1".to_string(), 7)];
        let mut state = ProcessedState::default();
        for _ in 1..MAX_REFUSALS {
            assert!(record_refusal(&mut state, &seen).is_empty());
        }
        let retired = record_refusal(&mut state, &seen);
        assert_eq!(retired, seen, "the last allowed refusal retires the session");
        assert!(!state.refusals.contains_key("s1"), "the counter is cleared once retired");
    }

    #[test]
    fn a_refusal_is_not_a_calibration_and_a_good_answer_is() {
        let refusal = "I can't help with analysing these sessions.";
        assert!(serde_json::from_str::<LlmCalibration>(refusal).is_err());
        let empty_json = "{}";
        assert!(serde_json::from_str::<LlmCalibration>(empty_json).is_err(), "an empty object is not an answer");
        let good = r#"{"calibration_score":0.4,"overconfident_count":1,"underconfident_count":0,"well_calibrated_count":3}"#;
        assert!(serde_json::from_str::<LlmCalibration>(good).is_ok());
    }

    #[tokio::test]
    async fn only_a_night_with_no_new_session_is_recorded_as_quiet() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("store")).unwrap();
        let projects = dir.path().join("projects");
        std::fs::create_dir_all(projects.join("p")).unwrap();
        let mut config = Config::default();
        config.ingestion.projects_dir = projects.clone();
        config.modules.metacog.sample_rate = 0.0;
        let client = ClaudeClient::new_subprocess("/usr/bin/false");
        let module = MetacogModule::new(&config, &store);

        // A session that was read and gave no units.
        let line = r#"{"type":"user","sessionId":"s1","timestamp":"2026-12-22T01:00:00Z","message":{"role":"user","content":"add a login page"}}"#;
        std::fs::write(projects.join("p/s1.jsonl"), format!("{line}\n")).unwrap();
        assert_eq!(module.load_new_samples().unwrap().sessions_scanned, 1);
        assert_eq!(module.run(&client, 10_000).await.unwrap(), 0);
        assert!(!store.exists(QUIET_LEDGER), "a read session is not a quiet night");

        // The same session again, with nothing new in it.
        assert_eq!(module.run(&client, 10_000).await.unwrap(), 0);
        let quiet: Vec<serde_json::Value> = store.read_jsonl(QUIET_LEDGER).unwrap();
        assert_eq!(quiet.len(), 1);
    }

    /// A transcript with one turn per prompt, last written `age_secs` ago.
    fn write_session(projects: &std::path::Path, folder: &str, sid: &str, prompts: &[&str], age_secs: u64) {
        let dir = projects.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        let body: String = prompts
            .iter()
            .map(|p| {
                serde_json::json!({
                    "type": "user", "uuid": "u", "sessionId": sid, "timestamp": Utc::now(),
                    "message": { "role": "user", "content": p },
                })
                .to_string()
                    + "\n"
            })
            .collect();
        let path = dir.join(format!("{sid}.jsonl"));
        std::fs::write(&path, body).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(age_secs)).unwrap();
    }

    #[test]
    fn the_scan_window_goes_to_the_newest_session() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("store")).unwrap();
        let projects = dir.path().join("projects");
        write_session(&projects, "a-proj", "s-new", &["add a login page"], 0);
        write_session(&projects, "z-proj", "s-old", &["add a logout page"], 3600);
        let mut config = Config::default();
        config.ingestion.projects_dir = projects;
        config.ingestion.max_sessions_per_scan = 1;
        let batch = MetacogModule::new(&config, &store).load_new_samples().unwrap();
        let ids: Vec<&str> = batch.sessions_seen.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(ids, vec!["s-new"]);
    }

    #[test]
    fn a_session_with_an_unsent_correction_is_not_retired() {
        let mut units = vec![unit_in("s-a", "a1"), unit_in("s-a", "a2"), unit_in("s-b", "b1"), unit_in("s-b", "b2")];
        units[1].input.is_correction = true;
        let seen = vec![("s-a".to_string(), 1), ("s-b".to_string(), 2)];
        // No session fits whole, and s-a's correction is the part left out.
        let sent = vec![&units[0], &units[2]];
        let read = sessions_read(&seen, &units, &sent);
        let ids: Vec<&str> = read.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(ids, vec!["s-b"]);
    }

    /// A stand-in for the CLI that always returns a usable answer.
    fn answering_client(dir: &std::path::Path) -> ClaudeClient {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("claude.sh");
        let answer = r#"{"calibration_score":0.5,"overconfident_count":0,"underconfident_count":0,"well_calibrated_count":1}"#;
        std::fs::write(&path, format!("#!/bin/sh\ncat >/dev/null\nprintf '%s' '{answer}'\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        ClaudeClient::new_subprocess(path.to_string_lossy().into_owned())
    }

    #[tokio::test]
    async fn long_sessions_are_retired_only_after_every_correction_was_sent() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("store")).unwrap();
        let projects = dir.path().join("projects");
        let prompts = vec!["no, that is wrong"; 30];
        write_session(&projects, "p", "s-a", &prompts, 0);
        write_session(&projects, "p", "s-b", &prompts, 60);
        // One correction followed by far more tool calls than any budget holds.
        let calls: Vec<serde_json::Value> = (0..200)
            .map(|i| serde_json::json!({"type": "tool_use", "id": format!("t{i}"), "name": "Bash",
                "input": {"command": "x".repeat(500)}}))
            .collect();
        let reply = serde_json::json!({"type": "assistant", "uuid": "a", "timestamp": Utc::now(),
            "message": {"role": "assistant", "content": calls}});
        let path = projects.join("p/s-b.jsonl");
        let body = std::fs::read_to_string(&path).unwrap() + &reply.to_string() + "\n";
        std::fs::write(&path, body).unwrap();
        let mut config = Config::default();
        config.ingestion.projects_dir = projects;
        let client = answering_client(dir.path());
        let module = MetacogModule::new(&config, &store);

        let mut sent = 0;
        for _ in 0..20 {
            module.run(&client, 0).await.unwrap();
            let state: serde_json::Value = store.read_json("metacog/processed.json").unwrap();
            if state["sessions"].as_object().unwrap().len() == 2 {
                break;
            }
        }
        for entry in store.read_jsonl::<CalibrationEntry>("metacog/calibration.jsonl").unwrap() {
            sent += entry.units_sampled;
        }
        let state: serde_json::Value = store.read_json("metacog/processed.json").unwrap();
        assert_eq!(state["sessions"].as_object().unwrap().len(), 2, "the queue moves");
        assert_eq!(sent, 60, "every correction was sent once");
    }

    #[test]
    fn giving_up_on_a_batch_keeps_a_session_whose_correction_was_never_sent() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("store")).unwrap();
        let config = Config::default();
        let mut units = vec![unit_in("s1", "c1"), unit_in("s1", "c2")];
        units.iter_mut().for_each(|u| u.input.is_correction = true);
        let seen = vec![("s1".to_string(), 7)];
        for _ in 0..MAX_REFUSALS {
            MetacogModule::new(&config, &store).note_refusal(&seen, &units, &[&units[0]]).unwrap();
        }
        let state: ProcessedState = store.read_json("metacog/processed.json").unwrap();
        assert!(!state.sessions.contains_key("s1"));
        assert_eq!(state.read_corrections["s1"], vec!["c1"], "the one asked about is not asked again");
    }

    #[test]
    fn a_session_still_queued_is_not_saved_to_the_samples_log_twice() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("store")).unwrap();
        let projects = dir.path().join("projects");
        write_session(&projects, "p", "s1", &["no, not that", "stop"], 0);
        let mut config = Config::default();
        config.ingestion.projects_dir = projects;
        // A damaged row in the log must not stop the check.
        std::fs::create_dir_all(store.path("metacog")).unwrap();
        std::fs::write(store.path("metacog/samples.jsonl"), "not json\n{}\n").unwrap();
        let module = MetacogModule::new(&config, &store);
        assert_eq!(module.load_new_samples().unwrap().units.len(), 2);
        assert_eq!(module.load_new_samples().unwrap().units.len(), 2, "still queued, still read");
        let log = std::fs::read_to_string(store.path("metacog/samples.jsonl")).unwrap();
        assert_eq!(log.matches("\"unit_id\":\"s1-").count(), 2);
    }

    #[test]
    fn effort_signals_default_is_zero() {
        let signals = EffortSignals::default();
        assert_eq!(signals.unit_count, 0);
        assert_eq!(signals.correction_density, 0.0);
        assert_eq!(signals.novelty_score, 0.0);
        assert!(!signals.fresh_dream_insights);
        assert_eq!(signals.budget_tokens, 0);
        // Zero budget → Light
        assert_eq!(signals.classify(), EffortLevel::Light);
    }
}
