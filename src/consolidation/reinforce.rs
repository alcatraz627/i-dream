//! Reinforcement — the store remembers what it uses and forgets what it doesn't.
//!
//! For months the pattern store only grew: every lesson sat at confidence ~0.9
//! forever, nothing decayed, and the 500-cap evicted by confidence — a value so
//! saturated it could not rank. A lesson the extractor kept rediscovering but
//! nobody ever reused outlived one that proved itself in session after session.
//!
//! This gives each pattern a **strength** that starts at its confidence, fades a
//! little each cycle, and is re-potentiated when the insight it feeds is honored
//! (an up-vote, or a surfaced-and-not-corrected use). Rejection does the reverse:
//! an auto-correction down-vote weakens the source pattern and lowers its
//! **ease**, so a lesson that keeps being wrong forgets itself faster each time.
//! Eviction then removes the genuinely weakest, sparing the anchors a rule has
//! earned by being used — never by raw vote count.
//!
//! Feedback flows from the insight the user reacted to back to the patterns that
//! generated it: `feedback.insight_id` names an association, and the
//! association's `patterns_linked` are the source patterns. Weakening those is
//! what finally stops the store from re-deriving a rejected lesson every cycle
//! (the ~6× re-downvote loop docs/24 measured).
//!
//! docs/24 Wave 2 items 9 + 10. The grounding-resolution gate and the `labile`
//! hand-off marker belong to item 11 (the single decay writer that consumes
//! `resolutions.jsonl`); this pass earns "evidence, not raw votes" through small
//! per-vote steps that must accumulate, plus anchor protection.

use super::views::stable_id;
use crate::modules::dreaming::{Association, ExtractedPattern};
use crate::modules::grounding::{self, Resolution};
use crate::store::Store;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Patterns kept in the episodic store. Eviction trims to this by strength.
pub const MAX_PATTERNS: usize = 500;

/// Where the feedback watermark lives, so each feedback event reinforces its
/// patterns exactly once across cycles.
const STATE_PATH: &str = "dreams/reinforce-state.json";

/// Per-cycle fraction of strength lost at the default ease. Ease scales it, so a
/// well-eased lesson fades slower and a repeatedly-rejected one faster.
const BASE_DECAY: f64 = 0.15;

/// Strength added when an insight is honored, and removed when it is rejected.
/// Small on purpose: one stray vote barely moves a pattern, but a sustained
/// signal accumulates. This is how "evidence, not raw votes" is enforced without
/// a separate gate — a single down-vote cannot demote anything meaningful.
const REACT_BOOST: f64 = 0.20;
const REJECT_PENALTY: f64 = 0.08;

/// Ease bounds and steps (SM-2's range).
const EASE_MIN: f64 = 1.3;
const EASE_MAX: f64 = 3.0;
const EASE_UP: f64 = 0.10;
const EASE_DOWN: f64 = 0.20;

/// A pattern this confident is a load-bearing anchor and is never evicted, even
/// unreinforced. Deliberately high: confidence is saturated at ~0.9, so only the
/// genuine top tier (the graduated corrections — never-push, never-leak-secrets)
/// clears it.
const ANCHOR_CONFIDENCE: f64 = 0.95;

/// Strength a pattern is treated as having when its stored value is the
/// uninitialized sentinel — its confidence. Keeps legacy rows ranking sensibly
/// on the very first pass, before decay has seeded a real value.
fn effective_strength(p: &ExtractedPattern) -> f64 {
    if p.strength < 0.0 {
        p.confidence
    } else {
        p.strength
    }
}

/// Would eviction spare this pattern regardless of how weak it is? True for the
/// high-conviction tier and for anything a use has reinforced — a rule graduates
/// by being honored, not by being loud.
fn is_anchor(p: &ExtractedPattern) -> bool {
    p.confidence >= ANCHOR_CONFIDENCE || p.reactivations > 0
}

/// Fade every pattern's strength one cycle. Seeds the sentinel from confidence on
/// first touch, so legacy rows migrate with no separate migration step.
pub fn decay_cycle(patterns: &mut [ExtractedPattern]) {
    for p in patterns.iter_mut() {
        if p.strength < 0.0 {
            p.strength = p.confidence;
        }
        if p.ease <= 0.0 {
            p.ease = 2.5;
        }
        // Higher ease → gentler fade. A rejected pattern (low ease) fades fast.
        let rate = (BASE_DECAY / p.ease).clamp(0.0, 1.0);
        p.strength = (p.strength * (1.0 - rate)).clamp(0.0, 1.0);
    }
}

/// A reinforcement decision for the trace/telemetry — which pattern moved, why,
/// and how far.
#[derive(Debug, Serialize)]
pub struct Reinforcement {
    pub pattern_id: String,
    pub direction: &'static str,
    pub strength: f64,
    pub reactivations: u32,
}

/// Why a down-vote is treated the way it is — the coarse routed reason from
/// docs/25 item 16, inferred from consolidation-time context and never asked
/// of the human. `Noise` is deliberately absent: no writer has the context to
/// assert it yet (every live down-vote today is a D3 auto-correction).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DownReason {
    /// The insight's claim is already resolved by reality (a grounding
    /// resolution matches its text). Removal is forgetting's job; demoting
    /// first would only pollute the strength distribution.
    Stale,
    /// The insight already ships as a graduated rule. A correction firing
    /// despite the rule indicts the rule's enforcement, not the insight —
    /// eroding the pattern would undo its own graduation evidence.
    Known,
    /// No exonerating context — the ordinary demotion path.
    Wrong,
}

/// One classified feedback event: which insight, honored or not, and when.
#[derive(Debug, Clone)]
pub struct FeedbackEvent {
    pub insight_id: String,
    pub honored: bool,
    pub ts: Option<DateTime<Utc>>,
    /// The writer's `source` tag, verbatim from the ledger — how graduation
    /// marks are recognized.
    pub source: Option<String>,
    /// Routed reason for down-votes, set by `classify_downvotes`. `None`
    /// (unclassified) routes as `Wrong` so an unclassified event keeps the
    /// pre-item-16 demotion behavior.
    pub reason: Option<DownReason>,
}

/// Propagate the feedback lane onto source patterns.
///
/// Each feedback record names an association (`insight_id`); the association's
/// `patterns_linked` are the patterns that generated it. An honored insight
/// reactivates its patterns (strength up, ease up, reactivation counted); a
/// rejected one weakens them. Returns the moves for the trace.
///
/// `feedback` has already been read, classified, and — critically — filtered to
/// events not yet applied, so this is pure over its inputs and idempotent per
/// event across cycles.
pub fn apply_feedback(
    patterns: &mut [ExtractedPattern],
    associations: &[Association],
    feedback: &[FeedbackEvent],
) -> Vec<Reinforcement> {
    // insight_id → the patterns it was built from.
    let assoc_patterns: HashMap<&str, &Vec<String>> = associations
        .iter()
        .map(|a| (a.id.as_str(), &a.patterns_linked))
        .collect();
    // Owned keys: the map must outlive the mutable indexing into `patterns`.
    let by_id: HashMap<String, usize> = patterns
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.clone(), i))
        .collect();
    // Durable identity: the same lookups keyed by text-hash (views::stable_id).
    // Store UUIDs remint on every re-extraction (~2 days measured 2026-07-22 —
    // 95% of historical feedback targeted ids that no longer existed, and no
    // pattern had ever been reactivated), so an event recorded against an
    // earlier store generation can only land through the text identity.
    let assoc_by_stable: HashMap<String, &Vec<String>> = associations
        .iter()
        .map(|a| (stable_id(&a.hypothesis), &a.patterns_linked))
        .collect();
    let pattern_by_stable: HashMap<String, usize> = patterns
        .iter()
        .enumerate()
        .map(|(i, p)| (stable_id(&p.pattern), i))
        .collect();

    let mut moves = Vec::new();
    for ev in feedback {
        // An event names an association (the usual insight shape) or a pattern
        // directly (graduation up-votes and widget pattern votes) — by store
        // UUID from legacy writers, or by stable_id from injection-derived
        // writers. UUIDs resolve first (exact-generation match), then the
        // durable text identity. Unknown ids skip.
        let idxs: Vec<usize> = if let Some(v) = assoc_patterns.get(ev.insight_id.as_str()) {
            v.iter()
                .filter_map(|pid| by_id.get(pid.as_str()).copied())
                .collect()
        } else if let Some(&i) = by_id.get(ev.insight_id.as_str()) {
            vec![i]
        } else if let Some(v) = assoc_by_stable.get(ev.insight_id.as_str()) {
            v.iter()
                .filter_map(|pid| by_id.get(pid.as_str()).copied())
                .collect()
        } else if let Some(&i) = pattern_by_stable.get(ev.insight_id.as_str()) {
            vec![i]
        } else {
            continue;
        };
        for idx in idxs {
            let p = &mut patterns[idx];
            if p.strength < 0.0 {
                p.strength = p.confidence;
            }
            if ev.honored {
                p.strength = (p.strength + REACT_BOOST).clamp(0.0, 1.0);
                p.ease = (p.ease + EASE_UP).min(EASE_MAX);
                p.reactivations += 1;
                moves.push(Reinforcement {
                    pattern_id: p.id.clone(),
                    direction: "reactivate",
                    strength: p.strength,
                    reactivations: p.reactivations,
                });
            } else {
                // Routed down-vote (docs/25 item 16): stale and known downs
                // carry exonerating context, so they are recorded but do not
                // demote. Wrong — and unclassified, to keep pre-item-16
                // behavior for legacy callers — takes the penalty.
                match ev.reason {
                    Some(DownReason::Stale) | Some(DownReason::Known) => {
                        moves.push(Reinforcement {
                            pattern_id: p.id.clone(),
                            direction: if ev.reason == Some(DownReason::Stale) {
                                "skip-stale"
                            } else {
                                "skip-known"
                            },
                            strength: p.strength,
                            reactivations: p.reactivations,
                        });
                        continue;
                    }
                    Some(DownReason::Wrong) | None => {}
                }
                p.strength = (p.strength - REJECT_PENALTY).clamp(0.0, 1.0);
                p.ease = (p.ease - EASE_DOWN).max(EASE_MIN);
                moves.push(Reinforcement {
                    pattern_id: p.id.clone(),
                    direction: "weaken",
                    strength: p.strength,
                    reactivations: p.reactivations,
                });
            }
        }
    }
    moves
}

/// One evicted pattern, kept in the ledger so a forget is auditable and never a
/// silent delete (docs/24: archive before delete).
#[derive(Debug, Serialize)]
pub struct Eviction {
    pub id: String,
    pub text: String,
    pub strength: f64,
    pub confidence: f64,
    pub reason: &'static str,
}

/// Trim the store to `cap` by evicting the weakest non-anchor patterns. Returns
/// the evicted records (for the ledger); `patterns` is left holding the
/// survivors. Anchors are never counted against the cap — a store thick with
/// earned anchors keeps them all rather than dropping a load-bearing rule.
pub fn evict_to_cap(patterns: &mut Vec<ExtractedPattern>, cap: usize) -> Vec<Eviction> {
    let evictable = patterns.iter().filter(|p| !is_anchor(p)).count();
    let anchors = patterns.len() - evictable;
    if patterns.len() <= cap {
        return vec![];
    }
    // How many non-anchors must go for the total to reach the cap.
    let target_evictable = cap.saturating_sub(anchors);
    if evictable <= target_evictable {
        return vec![];
    }
    let to_evict = evictable - target_evictable;

    // Rank non-anchors weakest-first; anchors are never candidates.
    let mut order: Vec<usize> = (0..patterns.len())
        .filter(|&i| !is_anchor(&patterns[i]))
        .collect();
    // Strength near its floor is noise, so ties fall to the less confident
    // pattern rather than to whichever happened to sort first.
    order.sort_by(|&a, &b| {
        effective_strength(&patterns[a])
            .total_cmp(&effective_strength(&patterns[b]))
            .then(patterns[a].confidence.total_cmp(&patterns[b].confidence))
    });
    let doomed: std::collections::HashSet<usize> = order.into_iter().take(to_evict).collect();

    let mut evicted = Vec::with_capacity(doomed.len());
    let mut survivors = Vec::with_capacity(patterns.len() - doomed.len());
    for (i, p) in patterns.drain(..).enumerate() {
        if doomed.contains(&i) {
            let strength = effective_strength(&p);
            evicted.push(Eviction {
                id: p.id,
                text: p.pattern,
                strength,
                confidence: p.confidence,
                reason: "lowest-strength over cap",
            });
        } else {
            survivors.push(p);
        }
    }
    *patterns = survivors;
    evicted
}

/// Run the whole reinforcement pass for one cycle against the store: decay,
/// apply the feedback lane, evict to the cap, and append the eviction ledger.
/// Single writer of `dreams/patterns.json` for the strength dimension. Never
/// fails the cycle — a reinforcement error leaves the store as it was.
pub fn run_cycle(store: &Store) -> Result<ReinforceReport> {
    // An unreadable store is an error, never an empty one: writing back an
    // empty default would wipe every pattern and archive every association.
    let mut patterns: Vec<ExtractedPattern> = if store.exists("dreams/patterns.json") {
        store.read_json("dreams/patterns.json")?
    } else {
        return Ok(ReinforceReport::default());
    };
    let mut associations: Vec<Association> = if store.exists("dreams/associations.json") {
        store.read_json("dreams/associations.json")?
    } else {
        vec![]
    };
    // Reconnect every insight to its patterns by text identity before any vote
    // is applied, so a vote lands on the pattern even after a remint.
    let (links, archived_assocs) = relink(&patterns, &mut associations);
    if links.changed() {
        let now = Utc::now().to_rfc3339();
        for a in &archived_assocs {
            store.append_jsonl(
                ASSOC_ARCHIVE,
                &serde_json::json!({ "archived_at": now, "reason": "evidence gone", "association": a }),
            )?;
        }
        store.write_json("dreams/associations.json", &associations)?;
    }

    // A feedback event must reinforce its patterns exactly once, ever — applying
    // the whole history every cycle would spiral a rejected lesson to zero. The
    // watermark is the cursor: on the first pass (no watermark) the full history
    // is applied as a one-time catch-up, and every pass after touches only newer
    // events.
    let mut state: ReinforceState = if store.exists(STATE_PATH) {
        store.read_json(STATE_PATH).unwrap_or_default()
    } else {
        ReinforceState::default()
    };
    let all_events = read_feedback(store);
    let watermark = state.feedback_watermark;
    let mut fresh: Vec<FeedbackEvent> = all_events
        .iter()
        .filter(|e| match (watermark, e.ts) {
            (Some(w), Some(t)) => t > w,
            (None, _) => true, // first run: apply the backlog once
            (Some(_), None) => false,
        })
        .cloned()
        .collect();
    // Advance the watermark past every event we can date. Undated events can
    // never advance it, so an all-undated ledger would replay each cycle —
    // accepted as latent (every real writer stamps ts; a durable fix needs
    // persistent per-event dedup; validation 2026-07-13).
    let max_ts = all_events.iter().filter_map(|e| e.ts).max();
    if let Some(m) = max_ts {
        state.feedback_watermark = Some(state.feedback_watermark.map_or(m, |w| w.max(m)));
    }

    // Route each fresh down-vote before applying (docs/25 item 16). The
    // resolution list is grounding's; graduation marks come from the ledger
    // itself, so the whole history (not just fresh events) supplies them.
    let resolutions = crate::modules::grounding::load_resolutions(store);
    fold_graduation_marks(
        &mut state.graduation_marks,
        graduation_marked(&all_events),
        &patterns,
        &associations,
    );
    classify_downvotes(
        &mut fresh,
        &patterns,
        &associations,
        &resolutions,
        &state.graduation_marks,
    );

    let now = Utc::now();
    let steps = decay_steps_due(state.last_decay, now);
    for _ in 0..steps {
        decay_cycle(&mut patterns);
    }
    if steps > 0 {
        state.last_decay = Some(state.last_decay.map_or(now, |t| t + chrono::Duration::days(steps)));
    }
    let moves = apply_feedback(&mut patterns, &associations, &fresh);
    let reactivated = moves.iter().filter(|m| m.direction == "reactivate").count();
    let weakened = moves.iter().filter(|m| m.direction == "weaken").count();
    let stale_skipped = moves.iter().filter(|m| m.direction == "skip-stale").count();
    let known_skipped = moves.iter().filter(|m| m.direction == "skip-known").count();

    // Governed forgetting (item 11): drop lessons reality has overtaken before
    // capacity-eviction runs, so a resolved claim leaves even if it was an
    // anchor. grounding owns the resolution list; forgetting is the single
    // writer of the forgotten ledger.
    //
    // Pre-images for the janitor ledger (docs/25 item 12): a removal's
    // autonomous record embeds the full serialized object, so its revert is
    // a mechanical re-insert with no judgment.
    let pre_image: HashMap<String, String> = patterns
        .iter()
        .map(|p| (p.id.clone(), serde_json::to_string(p).unwrap_or_default()))
        .collect();
    let forgotten = super::forgetting::govern(&mut patterns, &resolutions, Utc::now());
    for f in &forgotten {
        store.append_jsonl("dreams/forgotten.jsonl", f)?;
        if f.kind == "pattern" {
            super::autonomous::record_if_live(
                &store.path(""),
                "forget-pattern",
                &f.id,
                pre_image.get(&f.id).map(String::as_str).unwrap_or(""),
                "reinsert:dreams/patterns.json",
                "reinforce::govern",
            );
        }
    }

    // Retention (A0): the ledger is re-read wholesale every cycle and grows
    // fastest during exactly the absences the arc targets. Consumed state
    // (watermark, graduation marks) lives in reinforce-state, so archiving
    // old events loses nothing that still gates behavior. Rotation is
    // housekeeping — a persistent I/O failure here (validation finding 8:
    // _archived existing as a file) must degrade to a warning, never wedge
    // decay/eviction/watermark for every future cycle.
    let archived_feedback = match rotate_feedback_ledger(store, Utc::now(), FEEDBACK_ROTATE_MIN) {
        Ok(n) => n,
        Err(e) => {
            tracing::warn!("feedback rotation skipped: {e:#}");
            0
        }
    };

    let evicted = evict_to_cap(&mut patterns, MAX_PATTERNS);
    for e in &evicted {
        store.append_jsonl("dreams/evicted.jsonl", e)?;
        super::autonomous::record_if_live(
            &store.path(""),
            "evict-pattern",
            &e.id,
            pre_image.get(&e.id).map(String::as_str).unwrap_or(""),
            "reinsert:dreams/patterns.json",
            "reinforce::evict",
        );
    }
    store.write_json("dreams/patterns.json", &patterns)?;
    store.write_json(STATE_PATH, &state)?;

    Ok(ReinforceReport {
        surviving: patterns.len(),
        reactivated,
        weakened,
        stale_skipped,
        known_skipped,
        evicted: evicted.len(),
        forgotten: forgotten.len(),
        archived_feedback,
        links,
    })
}

/// Where associations go when no pattern behind them survives.
pub const ASSOC_ARCHIVE: &str = "dreams/associations-archive.jsonl";

/// What one relink pass did to the insight-to-pattern links.
#[derive(Debug, Default, Clone, Serialize)]
pub struct RelinkReport {
    /// Links that pointed at a stale UUID and now point at the same text's
    /// current pattern.
    pub relinked: usize,
    /// Links whose pattern exists under no UUID and no text identity.
    pub dropped: usize,
    /// Associations left with no live link, moved to the archive.
    pub archived: usize,
    /// Links remaining after the pass, all of which resolve.
    pub live_links: usize,
    /// Links seen before the pass (the denominator for "dangling").
    pub links_before: usize,
    /// Links that resolved nowhere before the pass.
    pub dangling_before: usize,
    /// True when the pass refused to run: no patterns at all while
    /// associations still carry links reads as a broken store, not a world
    /// where every pattern is gone.
    pub refused: bool,
    stable_filled: usize,
}

impl RelinkReport {
    /// Whether the association store needs rewriting.
    pub fn changed(&self) -> bool {
        !self.refused && self.relinked + self.dropped + self.archived + self.stable_filled > 0
    }
}

/// Keep every association pointing at patterns that exist.
///
/// Each link records its pattern's text identity. A link whose UUID was
/// reminted is moved to the current pattern with the same text; a link whose
/// pattern is gone under both identities is dropped. An association with no
/// link left has nothing behind it and is returned for archiving (removed
/// from `associations`). Afterwards every link resolves.
pub fn relink(
    patterns: &[ExtractedPattern],
    associations: &mut Vec<Association>,
) -> (RelinkReport, Vec<Association>) {
    let by_id: HashMap<&str, &ExtractedPattern> =
        patterns.iter().map(|p| (p.id.as_str(), p)).collect();
    let by_stable: HashMap<String, &str> = patterns
        .iter()
        .map(|p| (stable_id(&p.pattern), p.id.as_str()))
        .collect();
    let mut r = RelinkReport::default();
    if patterns.is_empty() && associations.iter().any(|a| !a.patterns_linked.is_empty()) {
        r.refused = true;
        return (r, vec![]);
    }
    let mut archived = Vec::new();
    let mut kept = Vec::with_capacity(associations.len());
    for mut a in associations.drain(..) {
        let had_links = !a.patterns_linked.is_empty();
        let mut ids = Vec::with_capacity(a.patterns_linked.len());
        let mut stables = Vec::with_capacity(a.patterns_linked.len());
        for (i, pid) in a.patterns_linked.iter().enumerate() {
            r.links_before += 1;
            let known_stable = a.patterns_linked_stable.get(i).filter(|s| !s.is_empty());
            if let Some(p) = by_id.get(pid.as_str()) {
                let s = stable_id(&p.pattern);
                if known_stable != Some(&s) {
                    r.stable_filled += 1;
                }
                if ids.contains(pid) {
                    // A second link to the same pattern would count every vote twice.
                    r.stable_filled += 1;
                } else {
                    ids.push(pid.clone());
                    stables.push(s);
                }
                continue;
            }
            r.dangling_before += 1;
            match known_stable.and_then(|s| by_stable.get(s).map(|id| (s, id))) {
                Some((_, id)) if ids.iter().any(|x| x == id) => r.dropped += 1,
                Some((s, id)) => {
                    r.relinked += 1;
                    ids.push((*id).to_string());
                    stables.push(s.clone());
                }
                None => r.dropped += 1,
            }
        }
        a.patterns_linked = ids;
        a.patterns_linked_stable = stables;
        if had_links && a.patterns_linked.is_empty() {
            r.archived += 1;
            archived.push(a);
        } else {
            r.live_links += a.patterns_linked.len();
            kept.push(a);
        }
    }
    *associations = kept;
    (r, archived)
}

/// The reinforcement cursor — how far into the feedback stream we have applied.
#[derive(Debug, Default, Serialize, Deserialize)]
struct ReinforceState {
    #[serde(default)]
    feedback_watermark: Option<DateTime<Utc>>,
    /// Graduation marks folded out of the ledger before retention archives
    /// the events that carried them: insight/pattern id (UUID or stable) →
    /// earliest graduation time. classify_downvotes exonerates from THIS
    /// map, so a rotated ledger keeps its institutional memory.
    #[serde(default)]
    graduation_marks: HashMap<String, DateTime<Utc>>,
    /// When strength last faded. Fading follows the calendar, not the cycle
    /// count, so an idle daemon that cycles often cannot wear the store down.
    #[serde(default)]
    last_decay: Option<DateTime<Utc>>,
}

/// How many daily fades are owed since `last`, capped so a long absence
/// cannot wipe the store in one go. First run counts as one.
fn decay_steps_due(last: Option<DateTime<Utc>>, now: DateTime<Utc>) -> i64 {
    match last {
        None => 1,
        Some(t) => (now - t).num_days().clamp(0, 7),
    }
}

/// Days of feedback kept live in the ledger; older dated lines rotate to a
/// monthly archive. Wide enough for every reader that joins against the
/// current store generation (Brier, confidence-apply) — a line older than
/// this references churned UUIDs or already-applied history.
const FEEDBACK_RETAIN_DAYS: i64 = 30;
/// Rotation is a wholesale rewrite, so it runs only once this many lines are
/// archivable — rare enough that the (accepted, prune_jsonl-class) race with
/// concurrent appenders stays negligible.
const FEEDBACK_ROTATE_MIN: usize = 500;

/// Partition raw ledger lines at a cutoff: dated lines strictly older go to
/// per-month archive buckets; recent, undated, and unparseable lines are
/// kept. Pure — hermetically testable.
fn partition_feedback_lines<'a>(
    lines: &[&'a str],
    cutoff: DateTime<Utc>,
) -> (Vec<&'a str>, HashMap<String, Vec<&'a str>>) {
    let mut kept = Vec::new();
    let mut archived: HashMap<String, Vec<&str>> = HashMap::new();
    for l in lines {
        let ts = serde_json::from_str::<serde_json::Value>(l).ok().and_then(|v| {
            v.get("ts")
                .and_then(|t| t.as_str())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|t| t.with_timezone(&Utc))
        });
        match ts {
            Some(t) if t < cutoff => archived
                .entry(t.format("%Y%m").to_string())
                .or_default()
                .push(*l),
            _ => kept.push(*l),
        }
    }
    (kept, archived)
}

/// Rotate old feedback lines to `dreams/_archived/insight-feedback-<YYYYMM>.jsonl`.
/// Archives are appended before the live ledger is rewritten (tmp+rename), so
/// a crash can duplicate a line but never lose one. `min` gates the rewrite;
/// production passes FEEDBACK_ROTATE_MIN.
fn rotate_feedback_ledger(store: &Store, now: DateTime<Utc>, min: usize) -> Result<usize> {
    // The hook handler appends votes while a cycle runs; rewrite under its lock.
    store.with_lock("dreams/insight-feedback.jsonl", || rotate_feedback_locked(store, now, min))
}

fn rotate_feedback_locked(store: &Store, now: DateTime<Utc>, min: usize) -> Result<usize> {
    let path = store.path("dreams/insight-feedback.jsonl");
    let Ok(content) = std::fs::read_to_string(&path) else {
        return Ok(0);
    };
    let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
    let cutoff = now - chrono::Duration::days(FEEDBACK_RETAIN_DAYS);
    let (kept, archived) = partition_feedback_lines(&lines, cutoff);
    let n: usize = archived.values().map(Vec::len).sum();
    if n < min.max(1) {
        return Ok(0);
    }
    std::fs::create_dir_all(store.path("dreams/_archived"))?;
    for (month, ls) in &archived {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(
            store.path(&format!("dreams/_archived/insight-feedback-{month}.jsonl")),
        )?;
        f.write_all((ls.join("\n") + "\n").as_bytes())?;
    }
    let tmp = path.with_extension("rotate.tmp");
    let body = if kept.is_empty() {
        String::new()
    } else {
        kept.join("\n") + "\n"
    };
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, &path)?;
    Ok(n)
}

/// Fold one read's ledger-derived graduation marks into the persistent map
/// (earliest date wins), aliasing each mark to its lesson's durable text
/// identity while the UUID can still be resolved against the live store.
fn fold_graduation_marks(
    state_marks: &mut HashMap<String, DateTime<Utc>>,
    ledger_marks: HashMap<String, DateTime<Utc>>,
    patterns: &[ExtractedPattern],
    associations: &[Association],
) {
    let pattern_text: HashMap<&str, &str> = patterns
        .iter()
        .map(|p| (p.id.as_str(), p.pattern.as_str()))
        .collect();
    let assoc_text: HashMap<&str, &str> = associations
        .iter()
        .map(|a| (a.id.as_str(), a.hypothesis.as_str()))
        .collect();
    for (id, ts) in ledger_marks {
        if let Some(t) = pattern_text
            .get(id.as_str())
            .or_else(|| assoc_text.get(id.as_str()))
        {
            let s = stable_id(t);
            state_marks
                .entry(s)
                .and_modify(|e| {
                    if ts < *e {
                        *e = ts;
                    }
                })
                .or_insert(ts);
        }
        state_marks
            .entry(id)
            .and_modify(|e| {
                if ts < *e {
                    *e = ts;
                }
            })
            .or_insert(ts);
    }
    // The marks map is persistent and only ever grew (validation finding 6).
    // Graduations are rare, so the cap is generous — when it overflows, the
    // oldest marks (long-churned UUIDs whose aliases already exist) go first.
    const GRADUATION_MARKS_CAP: usize = 2000;
    if state_marks.len() > GRADUATION_MARKS_CAP {
        let mut by_age: Vec<(String, DateTime<Utc>)> =
            state_marks.iter().map(|(k, t)| (k.clone(), *t)).collect();
        by_age.sort_by_key(|(_, t)| *t);
        for (k, _) in by_age
            .into_iter()
            .take(state_marks.len() - GRADUATION_MARKS_CAP)
        {
            state_marks.remove(&k);
        }
    }
}

/// Read `insight-feedback.jsonl` and classify each row as honored (up) or not.
/// Tolerates both the CLI (`insight_id`, `"up"`/`"down"`) and widget
/// (`pattern_id`, numeric rating) shapes, mirroring WAKE's own reader.
fn read_feedback(store: &Store) -> Vec<FeedbackEvent> {
    let path = store.path("dreams/insight-feedback.jsonl");
    let Ok(body) = std::fs::read_to_string(path) else {
        return vec![];
    };
    let mut out = vec![];
    for line in body.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let id = v
            .get("insight_id")
            .or_else(|| v.get("pattern_id"))
            .and_then(|x| x.as_str())
            .unwrap_or("");
        if id.is_empty() {
            continue;
        }
        let honored = match v.get("rating") {
            Some(r) if r.is_string() => r.as_str() == Some("up"),
            Some(r) if r.is_number() => r.as_i64().unwrap_or(0) > 0,
            _ => continue,
        };
        let ts = v
            .get("ts")
            .and_then(|t| t.as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.with_timezone(&Utc));
        let source = v
            .get("source")
            .and_then(|s| s.as_str())
            .map(str::to_string);
        out.push(FeedbackEvent {
            insight_id: id.to_string(),
            honored,
            ts,
            source,
            reason: None,
        });
    }
    out
}

/// The exact feedback sources that mark a graduation. An allowlist, not a
/// prefix match: a typo'd or future source like "graduation-oops" must not
/// silently immunize a pattern's down-votes (validation finding 2026-07-13).
const GRADUATION_SOURCES: [&str; 3] = ["graduation", "graduation-manual", "graduation-backfill"];

/// Pattern ids carrying a graduation mark, each with the EARLIEST time it was
/// graduated. These are the insights the human shipped as rules —
/// institutionalized, not merely observed. The timestamp matters: a down-vote
/// is only exonerated by a graduation that PRECEDED it, so pre-graduation
/// history keeps its honest penalty on catch-up replays. An undated
/// graduation event can't be ordered against anything and grants no mark.
fn graduation_marked(events: &[FeedbackEvent]) -> HashMap<String, DateTime<Utc>> {
    let mut marked: HashMap<String, DateTime<Utc>> = HashMap::new();
    for e in events {
        if !e.honored {
            continue;
        }
        if !e
            .source
            .as_deref()
            .is_some_and(|s| GRADUATION_SOURCES.contains(&s))
        {
            continue;
        }
        let Some(ts) = e.ts else { continue };
        marked
            .entry(e.insight_id.clone())
            .and_modify(|t| {
                if ts < *t {
                    *t = ts;
                }
            })
            .or_insert(ts);
    }
    marked
}

/// Attach the routed reason to each fresh down-vote (docs/25 item 16): a down
/// whose insight text reality has already resolved is `Stale`; one whose
/// patterns graduated into rules is `Known`; everything else is `Wrong`.
/// Stale wins over Known — a resolved claim is leaving the store regardless
/// of its institutional status. Up-votes pass through untouched.
fn classify_downvotes(
    events: &mut [FeedbackEvent],
    patterns: &[ExtractedPattern],
    associations: &[Association],
    resolutions: &[Resolution],
    graduated: &HashMap<String, DateTime<Utc>>,
) {
    let assoc_by_id: HashMap<&str, &Association> =
        associations.iter().map(|a| (a.id.as_str(), a)).collect();
    let assoc_by_stable: HashMap<String, &Association> = associations
        .iter()
        .map(|a| (stable_id(&a.hypothesis), a))
        .collect();
    let pattern_text: HashMap<&str, &str> = patterns
        .iter()
        .map(|p| (p.id.as_str(), p.pattern.as_str()))
        .collect();
    let pattern_by_stable: HashMap<String, &ExtractedPattern> = patterns
        .iter()
        .map(|p| (stable_id(&p.pattern), p))
        .collect();
    for ev in events.iter_mut() {
        if ev.honored {
            continue;
        }
        // The texts this event stands on (association hypothesis + linked
        // pattern texts, or the pattern's own text for a direct id), and the
        // pattern ids it would demote. Resolution mirrors apply_feedback:
        // store UUID first, then the durable text identity (A0).
        let assoc = assoc_by_id
            .get(ev.insight_id.as_str())
            .copied()
            .or_else(|| assoc_by_stable.get(ev.insight_id.as_str()).copied());
        let (texts, linked): (Vec<&str>, Vec<&str>) = match assoc {
            Some(a) => (
                std::iter::once(a.hypothesis.as_str())
                    .chain(
                        a.patterns_linked
                            .iter()
                            .filter_map(|pid| pattern_text.get(pid.as_str()).copied()),
                    )
                    .collect(),
                a.patterns_linked.iter().map(|s| s.as_str()).collect(),
            ),
            None => {
                if let Some(t) = pattern_text.get(ev.insight_id.as_str()) {
                    (vec![*t], vec![ev.insight_id.as_str()])
                } else if let Some(p) = pattern_by_stable.get(ev.insight_id.as_str()) {
                    // Stable-resolved direct pattern: canonicalize to the
                    // current-generation UUID so the graduation lookup below
                    // sees the same id space as apply_feedback.
                    (vec![p.pattern.as_str()], vec![p.id.as_str()])
                } else {
                    (vec![], vec![])
                }
            }
        };
        ev.reason = Some(
            if texts
                .iter()
                .any(|t| grounding::is_resolved(t, resolutions))
            {
                DownReason::Stale
            } else if ev.ts.is_some_and(|down_ts| {
                // Known only when the graduation PRECEDED this down-vote —
                // an undated down can't be ordered, so it takes the penalty.
                // A graduation mark may be keyed by a UUID from an older store
                // generation, so the pattern's text identity is checked too.
                linked.iter().any(|id| {
                    graduated.get(*id).is_some_and(|g| *g <= down_ts)
                        || pattern_text
                            .get(*id)
                            .and_then(|t| graduated.get(&stable_id(t)))
                            .is_some_and(|g| *g <= down_ts)
                })
            }) {
                DownReason::Known
            } else {
                DownReason::Wrong
            },
        );
    }
}

/// What one reinforcement pass did — reported to the daemon log and, in time,
/// the digest header.
#[derive(Debug, Default, Serialize)]
pub struct ReinforceReport {
    pub surviving: usize,
    pub reactivated: usize,
    pub weakened: usize,
    /// Down-votes recorded but not demoted because reality already resolved
    /// the claim (item 16 routing: stale → forgetting's to remove).
    pub stale_skipped: usize,
    /// Down-votes recorded but not demoted because the insight already ships
    /// as a graduated rule (item 16 routing: known → enforcement problem).
    pub known_skipped: usize,
    pub evicted: usize,
    /// Patterns dropped because a resolution overtook their claim (item 11).
    pub forgotten: usize,
    /// Feedback lines rotated to the monthly archive this cycle (A0 retention).
    pub archived_feedback: usize,
    /// Insight-to-pattern link health after this cycle's relink.
    pub links: RelinkReport,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// A fixed July-2026 day, for ordering graduations against down-votes.
    fn day(d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 7, d, 0, 0, 0).unwrap()
    }

    fn pat(id: &str, conf: f64, strength: f64, ease: f64, reacts: u32) -> ExtractedPattern {
        ExtractedPattern {
            id: id.into(),
            pattern: format!("lesson {id}"),
            valence: "negative".into(),
            confidence: conf,
            category: "approach".into(),
            source_sessions: vec![],
            source_projects: vec![],
            occurrences: 1,
            first_seen: "2026-05-01".into(),
            last_seen: "2026-05-01".into(),
            occurrence_history: vec![],
            strength,
            ease,
            reactivations: reacts,
        }
    }

    #[test]
    fn decay_follows_the_calendar_not_the_cycle_count() {
        assert_eq!(decay_steps_due(None, day(10)), 1);
        assert_eq!(decay_steps_due(Some(day(10)), day(10) + chrono::Duration::hours(23)), 0);
        assert_eq!(decay_steps_due(Some(day(10)), day(12)), 2);
        assert_eq!(decay_steps_due(Some(day(1)), day(30)), 7, "long absence is capped");
    }

    #[test]
    fn eviction_breaks_strength_ties_on_confidence() {
        let mut ps = vec![pat("sure", 0.9, 0.0, 2.5, 0), pat("unsure", 0.3, 0.0, 2.5, 0)];
        let evicted = evict_to_cap(&mut ps, 1);
        assert_eq!(evicted.len(), 1);
        assert_eq!(evicted[0].id, "unsure");
        assert_eq!(ps[0].id, "sure");
    }

    fn ev(insight_id: &str, honored: bool) -> FeedbackEvent {
        FeedbackEvent {
            insight_id: insight_id.into(),
            honored,
            ts: None,
            source: None,
            reason: None,
        }
    }

    fn ev_down(insight_id: &str, reason: DownReason) -> FeedbackEvent {
        FeedbackEvent {
            reason: Some(reason),
            ..ev(insight_id, false)
        }
    }

    fn res(pattern: &str) -> Resolution {
        Resolution {
            pattern: pattern.to_string(),
            reason: "test".to_string(),
        }
    }

    fn assoc(id: &str, linked: &[&str]) -> Association {
        Association {
            id: id.into(),
            patterns_linked: linked.iter().map(|s| s.to_string()).collect(),
            hypothesis: format!("hyp {id}"),
            confidence: 0.6,
            actionable: true,
            suggested_rule: None,
            promoted: true,
            dismissed: false,
            auto_intention_id: None,
            patterns_linked_stable: Vec::new(),
            last_seen: None,
            covered_by: None,
        }
    }

    #[test]
    fn decay_seeds_sentinel_from_confidence_then_fades() {
        let mut ps = vec![pat("a", 0.8, -1.0, 2.5, 0)];
        decay_cycle(&mut ps);
        // Seeded from confidence (0.8), then faded by BASE_DECAY/ease.
        let expected = 0.8 * (1.0 - 0.15 / 2.5);
        assert!((ps[0].strength - expected).abs() < 1e-9);
        assert!(ps[0].strength < 0.8, "strength fades");
    }

    #[test]
    fn low_ease_fades_faster_than_high_ease() {
        let mut lazy = vec![pat("a", 0.9, 0.9, EASE_MAX, 0)];
        let mut brittle = vec![pat("b", 0.9, 0.9, EASE_MIN, 0)];
        decay_cycle(&mut lazy);
        decay_cycle(&mut brittle);
        assert!(
            brittle[0].strength < lazy[0].strength,
            "a rejected (low-ease) lesson forgets faster"
        );
    }

    #[test]
    fn honored_feedback_reactivates_source_patterns() {
        let mut ps = vec![pat("p1", 0.6, 0.4, 2.5, 0), pat("p2", 0.6, 0.4, 2.5, 0)];
        let assocs = vec![assoc("i1", &["p1", "p2"])];
        let moves = apply_feedback(&mut ps, &assocs, &[ev("i1", true)]);
        assert_eq!(moves.len(), 2);
        assert!(ps[0].strength > 0.4 && ps[1].strength > 0.4, "strength rises");
        assert_eq!(ps[0].reactivations, 1, "reactivation counted");
        assert!(ps[0].ease > 2.5, "ease rises");
    }

    #[test]
    fn direct_pattern_id_feedback_reactivates_without_association() {
        let mut ps = vec![pat("p1", 0.6, 0.4, 2.5, 0)];
        // No association involved: the event names the pattern itself, the
        // shape graduation up-votes and widget pattern votes use.
        let moves = apply_feedback(&mut ps, &[], &[ev("p1", true)]);
        assert_eq!(moves.len(), 1);
        assert_eq!(ps[0].reactivations, 1, "direct pattern vote lands");
        assert!(ps[0].strength > 0.4, "strength rises");
    }

    #[test]
    fn stale_down_records_but_does_not_demote() {
        let mut ps = vec![pat("p1", 0.6, 0.5, 2.5, 0)];
        let moves = apply_feedback(&mut ps, &[], &[ev_down("p1", DownReason::Stale)]);
        assert_eq!(moves.len(), 1);
        assert_eq!(moves[0].direction, "skip-stale");
        assert_eq!(ps[0].strength, 0.5, "stale down must not demote");
        assert_eq!(ps[0].ease, 2.5, "stale down must not touch ease");
    }

    #[test]
    fn known_down_records_but_does_not_demote() {
        let mut ps = vec![pat("p1", 0.6, 0.5, 2.5, 0)];
        let moves = apply_feedback(&mut ps, &[], &[ev_down("p1", DownReason::Known)]);
        assert_eq!(moves[0].direction, "skip-known");
        assert_eq!(ps[0].strength, 0.5, "known down must not demote");
    }

    #[test]
    fn wrong_and_unclassified_downs_still_weaken() {
        // Wrong (explicit) and None (legacy caller) both take the penalty —
        // the pre-item-16 behavior is the default, not a special case.
        let mut ps = vec![pat("p1", 0.6, 0.5, 2.5, 0), pat("p2", 0.6, 0.5, 2.5, 0)];
        apply_feedback(
            &mut ps,
            &[],
            &[ev_down("p1", DownReason::Wrong), ev("p2", false)],
        );
        assert!(ps[0].strength < 0.5, "wrong down demotes");
        assert!(ps[1].strength < 0.5, "unclassified down demotes");
    }

    #[test]
    fn classify_marks_resolution_matched_down_stale() {
        // Association-linked: the hypothesis text carries the resolved claim.
        let ps = vec![pat("p1", 0.6, 0.5, 2.5, 0)];
        let assocs = vec![assoc("i1", &["p1"])];
        let mut evs = vec![ev("i1", false)];
        classify_downvotes(
            &mut evs,
            &ps,
            &assocs,
            &[res("hyp i1")],
            &HashMap::new(),
        );
        assert_eq!(evs[0].reason, Some(DownReason::Stale));

        // Direct pattern id: the pattern's own text matches the resolution.
        let mut evs = vec![ev("p1", false)];
        classify_downvotes(
            &mut evs,
            &ps,
            &[],
            &[res("lesson p1")],
            &HashMap::new(),
        );
        assert_eq!(evs[0].reason, Some(DownReason::Stale));
    }

    #[test]
    fn classify_marks_graduated_down_known_and_prefers_stale() {
        let ps = vec![pat("p1", 0.6, 0.5, 2.5, 0)];
        let graduated: HashMap<String, DateTime<Utc>> =
            [("p1".to_string(), day(10))].into();

        // Down on day 12, graduated day 10 → Known.
        let mut evs = vec![FeedbackEvent {
            ts: Some(day(12)),
            ..ev("p1", false)
        }];
        classify_downvotes(&mut evs, &ps, &[], &[], &graduated);
        assert_eq!(evs[0].reason, Some(DownReason::Known));

        // Both signals present → Stale wins (the claim is leaving the store
        // regardless of its institutional status).
        let mut evs = vec![FeedbackEvent {
            ts: Some(day(12)),
            ..ev("p1", false)
        }];
        classify_downvotes(&mut evs, &ps, &[], &[res("lesson p1")], &graduated);
        assert_eq!(evs[0].reason, Some(DownReason::Stale));
    }

    #[test]
    fn pre_graduation_down_is_not_exonerated() {
        // The validator's attack (2026-07-13): a down that fired BEFORE its
        // pattern graduated must keep its honest penalty on catch-up replays.
        let ps = vec![pat("p1", 0.6, 0.5, 2.5, 0)];
        let graduated: HashMap<String, DateTime<Utc>> =
            [("p1".to_string(), day(10))].into();

        // Down on day 6, graduation on day 10 → Wrong, not Known.
        let mut evs = vec![FeedbackEvent {
            ts: Some(day(6)),
            ..ev("p1", false)
        }];
        classify_downvotes(&mut evs, &ps, &[], &[], &graduated);
        assert_eq!(evs[0].reason, Some(DownReason::Wrong));

        // An undated down can't be ordered → penalty, not immunity.
        let mut evs = vec![ev("p1", false)];
        classify_downvotes(&mut evs, &ps, &[], &[], &graduated);
        assert_eq!(evs[0].reason, Some(DownReason::Wrong));
    }

    #[test]
    fn classify_defaults_wrong_and_leaves_ups_alone() {
        let ps = vec![pat("p1", 0.6, 0.5, 2.5, 0)];
        let mut evs = vec![ev("p1", false), ev("p1", true)];
        classify_downvotes(&mut evs, &ps, &[], &[], &HashMap::new());
        assert_eq!(evs[0].reason, Some(DownReason::Wrong));
        assert_eq!(evs[1].reason, None, "up-votes are never classified");
    }

    #[test]
    fn graduation_marked_collects_allowlisted_sources_with_earliest_ts() {
        let mk = |id: &str, honored: bool, source: Option<&str>, ts: Option<DateTime<Utc>>| {
            FeedbackEvent {
                source: source.map(str::to_string),
                ts,
                ..ev(id, honored)
            }
        };
        let events = vec![
            mk("a", true, Some("graduation"), Some(day(12))),
            mk("a", true, Some("graduation-manual"), Some(day(9))), // earlier wins
            mk("b", true, Some("graduation-backfill"), Some(day(13))),
            mk("d", true, Some("widget"), Some(day(13))),
            mk("e", true, None, Some(day(13))),
            mk("f", false, Some("graduation"), Some(day(13))), // a down never marks
            mk("g", true, Some("graduation-oops-not-really"), Some(day(13))), // prefix abuse
            mk("h", true, Some("graduation"), None), // undated grants nothing
        ];
        let marked = graduation_marked(&events);
        assert_eq!(
            marked,
            [("a".to_string(), day(9)), ("b".to_string(), day(13))].into()
        );
    }

    #[test]
    fn unknown_feedback_id_is_skipped() {
        let mut ps = vec![pat("p1", 0.6, 0.4, 2.5, 0)];
        let moves = apply_feedback(&mut ps, &[], &[ev("nonexistent", true)]);
        assert!(moves.is_empty());
        assert_eq!(ps[0].reactivations, 0, "unknown id changes nothing");
    }

    /// A pattern with a caller-chosen text — for churn tests where the UUID
    /// changes but the lesson text (the durable identity) does not.
    fn pat_named(id: &str, text: &str) -> ExtractedPattern {
        ExtractedPattern {
            pattern: text.into(),
            ..pat(id, 0.6, 0.5, 2.5, 0)
        }
    }

    #[test]
    fn stable_keyed_pattern_feedback_lands_after_uuid_churn() {
        // A0 keystone: an event keyed by the text-hash (what injections.jsonl
        // carries) reinforces even though the store UUID it was born under no
        // longer exists. Red before A0: unknown id → skipped.
        let mut ps = vec![pat_named("gen2-uuid", "audit sibling pages first")];
        let sid = stable_id("audit sibling pages first");
        let moves = apply_feedback(&mut ps, &[], &[ev(&sid, true)]);
        assert_eq!(moves.len(), 1, "stable-keyed vote resolves");
        assert_eq!(ps[0].reactivations, 1);
        assert!(ps[0].strength > 0.5);
    }

    #[test]
    fn stable_keyed_association_feedback_reactivates_linked_patterns() {
        let mut ps = vec![pat("p1", 0.6, 0.4, 2.5, 0)];
        let a = assoc("assoc-gen2-uuid", &["p1"]);
        let sid = stable_id(&a.hypothesis);
        let moves = apply_feedback(&mut ps, &[a], &[ev(&sid, true)]);
        assert_eq!(moves.len(), 1, "stable assoc id resolves to linked patterns");
        assert_eq!(ps[0].reactivations, 1);
    }

    #[test]
    fn uuid_resolution_wins_over_stable_when_both_exist() {
        // A pathological store where one pattern's UUID equals another's
        // stable_id must resolve by UUID (exact-generation match first).
        let mut ps = vec![pat("p1", 0.6, 0.4, 2.5, 0)];
        let collider = stable_id(&ps[0].pattern);
        ps.push(pat_named(&collider, "a different lesson entirely"));
        apply_feedback(&mut ps, &[], &[ev(&collider, true)]);
        assert_eq!(ps[1].reactivations, 1, "UUID match takes the vote");
        assert_eq!(ps[0].reactivations, 0, "stable fallback never consulted");
    }

    #[test]
    fn classify_resolves_stable_ids_for_stale_routing() {
        // A stable-keyed down on a reality-resolved lesson routes Stale (not
        // Wrong) — classification must see through the text identity too.
        let ps = vec![pat_named("gen9-uuid", "the gate blocks all pushes")];
        let sid = stable_id("the gate blocks all pushes");
        let mut evs = vec![ev(&sid, false)];
        classify_downvotes(
            &mut evs,
            &ps,
            &[],
            &[res("the gate blocks all pushes")],
            &HashMap::new(),
        );
        assert_eq!(evs[0].reason, Some(DownReason::Stale));
    }

    #[test]
    fn graduation_mark_from_older_generation_still_exonerates() {
        // The graduation was recorded under gen-1's UUID; the store has since
        // reminted. A later down resolved to the gen-2 pattern must still
        // route Known via the text identity.
        let ps = vec![pat_named("gen2-uuid", "never push to main unasked")];
        let graduated: HashMap<String, DateTime<Utc>> = [(
            stable_id("never push to main unasked"),
            day(10),
        )]
        .into();
        let mut evs = vec![FeedbackEvent {
            ts: Some(day(12)),
            ..ev("gen2-uuid", false)
        }];
        classify_downvotes(&mut evs, &ps, &[], &[], &graduated);
        assert_eq!(evs[0].reason, Some(DownReason::Known));
    }

    /// The A0 acceptance test: feedback recorded 8 days after its lesson
    /// shipped — after a full store rewrite reminted every UUID — still
    /// potentiates the pattern. This is the exact sequence the 2026-07-22
    /// measurement showed losing 95% of all historical feedback.
    #[test]
    fn run_cycle_feedback_survives_store_rewrite_across_days() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("subconscious")).unwrap();
        store.init_dirs().unwrap();

        let text = "exercise the changed path before declaring done";
        store
            .write_json("dreams/patterns.json", &vec![pat_named("gen1-uuid", text)])
            .unwrap();
        // A dated no-op event pins the watermark era so the later assertion
        // exercises the fresh-events path, not the first-run backlog path.
        store
            .append_jsonl(
                "dreams/insight-feedback.jsonl",
                &serde_json::json!({"insight_id":"bootstrap-noop","rating":"up",
                    "ts": day(1).to_rfc3339()}),
            )
            .unwrap();
        run_cycle(&store).unwrap();

        // The churn: same lesson text, brand-new UUID.
        store
            .write_json("dreams/patterns.json", &vec![pat_named("gen2-uuid", text)])
            .unwrap();
        // Eight days later, a stable-keyed honored use arrives.
        store
            .append_jsonl(
                "dreams/insight-feedback.jsonl",
                &serde_json::json!({"insight_id": stable_id(text), "rating":"up",
                    "source":"fired", "ts": day(9).to_rfc3339()}),
            )
            .unwrap();
        let r2 = run_cycle(&store).unwrap();
        assert_eq!(r2.reactivated, 1, "late, churn-crossing feedback lands");
        let after: Vec<ExtractedPattern> = store.read_json("dreams/patterns.json").unwrap();
        assert_eq!(after[0].reactivations, 1);
        assert!(is_anchor(&after[0]), "a reactivated lesson earns anchor status");
    }

    #[test]
    fn partition_keeps_recent_undated_and_malformed_lines() {
        let old_june = r#"{"insight_id":"a","rating":"down","ts":"2026-06-01T00:00:00+00:00"}"#;
        let old_may = r#"{"insight_id":"b","rating":"down","ts":"2026-05-15T00:00:00+00:00"}"#;
        let recent = r#"{"insight_id":"c","rating":"up","ts":"2026-07-20T00:00:00+00:00"}"#;
        let undated = r#"{"insight_id":"d","rating":"up"}"#;
        let malformed = r#"not json at all"#;
        let lines = vec![old_june, old_may, recent, undated, malformed];
        let (kept, archived) = partition_feedback_lines(&lines, day(1));
        assert_eq!(kept, vec![recent, undated, malformed]);
        assert_eq!(archived.len(), 2, "one bucket per month");
        assert_eq!(archived["202606"], vec![old_june]);
        assert_eq!(archived["202605"], vec![old_may]);
    }

    #[test]
    fn rotation_archives_by_month_and_preserves_every_line() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("subconscious")).unwrap();
        store.init_dirs().unwrap();
        let mk = |id: &str, ts: &str| {
            serde_json::json!({"insight_id": id, "rating": "down", "ts": ts})
        };
        for (id, ts) in [
            ("a", "2026-05-15T00:00:00+00:00"),
            ("b", "2026-06-01T00:00:00+00:00"),
            ("c", "2026-07-20T00:00:00+00:00"),
        ] {
            store
                .append_jsonl("dreams/insight-feedback.jsonl", &mk(id, ts))
                .unwrap();
        }
        // Below the min threshold nothing moves.
        assert_eq!(rotate_feedback_ledger(&store, day(21), 500).unwrap(), 0);
        // At min=1 the two old lines rotate into their month files.
        assert_eq!(rotate_feedback_ledger(&store, day(21), 1).unwrap(), 2);
        let live =
            std::fs::read_to_string(store.path("dreams/insight-feedback.jsonl")).unwrap();
        assert!(live.contains(r#""c""#) && !live.contains(r#""a""#));
        let may = std::fs::read_to_string(
            store.path("dreams/_archived/insight-feedback-202605.jsonl"),
        )
        .unwrap();
        let june = std::fs::read_to_string(
            store.path("dreams/_archived/insight-feedback-202606.jsonl"),
        )
        .unwrap();
        assert!(may.contains(r#""a""#) && june.contains(r#""b""#));
        assert_eq!(
            live.lines().count() + may.lines().count() + june.lines().count(),
            3,
            "every line survives somewhere"
        );
    }

    /// A1's present-unused rows carry no rating on purpose — they exist for
    /// the assay, and the voting reader must skip them entirely.
    #[test]
    fn rating_less_rows_are_invisible_to_reinforce() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("subconscious")).unwrap();
        store.init_dirs().unwrap();
        store
            .write_json("dreams/patterns.json", &vec![pat("p1", 0.6, 0.5, 2.5, 0)])
            .unwrap();
        store
            .append_jsonl(
                "dreams/insight-feedback.jsonl",
                &serde_json::json!({"insight_id":"p1","source":"present-unused",
                    "ts": day(2).to_rfc3339()}),
            )
            .unwrap();
        let r = run_cycle(&store).unwrap();
        assert_eq!(r.reactivated + r.weakened + r.stale_skipped + r.known_skipped, 0);
        let after: Vec<ExtractedPattern> = store.read_json("dreams/patterns.json").unwrap();
        assert_eq!(after[0].reactivations, 0);
    }

    /// Retention must not launder institutional memory: a graduation mark
    /// folded into reinforce-state keeps exonerating down-votes even after
    /// the ledger lines that carried it are gone entirely.
    #[test]
    fn graduation_mark_survives_ledger_loss() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("subconscious")).unwrap();
        store.init_dirs().unwrap();
        store
            .write_json("dreams/patterns.json", &vec![pat("p1", 0.6, 0.5, 2.5, 0)])
            .unwrap();
        store
            .append_jsonl(
                "dreams/insight-feedback.jsonl",
                &serde_json::json!({"insight_id":"p1","rating":"up",
                    "source":"graduation-manual","ts": day(1).to_rfc3339()}),
            )
            .unwrap();
        run_cycle(&store).unwrap();

        // Simulate retention having archived everything the mark rode in on.
        std::fs::remove_file(store.path("dreams/insight-feedback.jsonl")).unwrap();
        store
            .append_jsonl(
                "dreams/insight-feedback.jsonl",
                &serde_json::json!({"insight_id":"p1","rating":"down",
                    "ts": day(20).to_rfc3339()}),
            )
            .unwrap();
        let r2 = run_cycle(&store).unwrap();
        assert_eq!(r2.known_skipped, 1, "mark exonerates from state, not ledger");
        assert_eq!(r2.weakened, 0);
        let after: Vec<ExtractedPattern> = store.read_json("dreams/patterns.json").unwrap();
        assert_eq!(after[0].reactivations, 1, "the graduation up-vote itself landed");
    }

    #[test]
    fn rejected_feedback_weakens_and_lowers_ease() {
        let mut ps = vec![pat("p1", 0.6, 0.5, 2.5, 0)];
        let assocs = vec![assoc("i1", &["p1"])];
        apply_feedback(&mut ps, &assocs, &[ev("i1", false)]);
        assert!(ps[0].strength < 0.5, "strength falls");
        assert!(ps[0].ease < 2.5, "ease falls → faster future decay");
        assert_eq!(ps[0].reactivations, 0, "a rejection is not a reactivation");
    }

    #[test]
    fn one_stray_downvote_barely_moves_a_pattern() {
        // The "evidence, not raw votes" property: a single down-vote is small.
        let mut ps = vec![pat("p1", 0.6, 0.6, 2.5, 0)];
        let assocs = vec![assoc("i1", &["p1"])];
        apply_feedback(&mut ps, &assocs, &[ev("i1", false)]);
        assert!(ps[0].strength >= 0.5, "one vote can't demote; {}", ps[0].strength);
    }

    #[test]
    fn eviction_removes_weakest_and_spares_anchors() {
        let mut ps = vec![
            pat("weak", 0.6, 0.05, 2.5, 0),       // weakest non-anchor → evicted
            pat("mid", 0.6, 0.5, 2.5, 0),         // survives
            pat("conviction", 0.98, 0.05, 2.5, 0), // anchor by confidence → spared
            pat("proven", 0.6, 0.05, 2.5, 3),     // anchor by reactivation → spared
        ];
        let evicted = evict_to_cap(&mut ps, 3);
        assert_eq!(evicted.len(), 1);
        assert_eq!(evicted[0].id, "weak");
        let ids: Vec<&str> = ps.iter().map(|p| p.id.as_str()).collect();
        assert!(ids.contains(&"conviction") && ids.contains(&"proven"));
        assert!(!ids.contains(&"weak"));
    }

    #[test]
    fn eviction_keeps_all_anchors_even_past_cap() {
        // Four anchors, cap 2: none can be evicted, so all four survive.
        let mut ps = vec![
            pat("a1", 0.98, 0.1, 2.5, 0),
            pat("a2", 0.98, 0.1, 2.5, 0),
            pat("a3", 0.6, 0.1, 2.5, 5),
            pat("a4", 0.6, 0.1, 2.5, 5),
        ];
        let evicted = evict_to_cap(&mut ps, 2);
        assert!(evicted.is_empty(), "anchors are never evicted for the cap");
        assert_eq!(ps.len(), 4);
    }

    #[test]
    fn under_cap_evicts_nothing() {
        let mut ps = vec![pat("a", 0.6, 0.1, 2.5, 0), pat("b", 0.6, 0.1, 2.5, 0)];
        assert!(evict_to_cap(&mut ps, 500).is_empty());
        assert_eq!(ps.len(), 2);
    }

    /// Live: run the whole pass against a COPY of the real store (never the live
    /// tree) and print what one cycle would do — the first-cycle catch-up over
    /// 979 historical down-votes plus the strength distribution. Read-only on
    /// live data: it copies patterns/associations/feedback into a temp store.
    /// Run: cargo test reinforce_live_probe -- --ignored --nocapture
    #[test]
    #[ignore]
    fn reinforce_live_probe() {
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        let live = home.join(".claude/subconscious");
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("subconscious")).unwrap();
        store.init_dirs().unwrap();
        for f in [
            "dreams/patterns.json",
            "dreams/associations.json",
            "dreams/insight-feedback.jsonl",
            "dreams/resolutions.jsonl",
        ] {
            let src = live.join(f);
            if src.exists() {
                std::fs::copy(&src, store.path(f)).unwrap();
            }
        }

        let before: Vec<ExtractedPattern> = store.read_json("dreams/patterns.json").unwrap();
        let report = run_cycle(&store).unwrap();
        let after: Vec<ExtractedPattern> = store.read_json("dreams/patterns.json").unwrap();

        let reactivated = after.iter().filter(|p| p.reactivations > 0).count();
        let mut strengths: Vec<f64> = after.iter().map(|p| p.strength).collect();
        strengths.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let median = strengths[strengths.len() / 2];
        println!(
            "\nreinforce first cycle: {} patterns → {} surviving\n  \
             reactivated={} weakened={} stale-skipped={} known-skipped={} evicted={}\n  \
             strength: min {:.3}, median {:.3}, max {:.3}; {} patterns with reactivations>0",
            before.len(),
            report.surviving,
            report.reactivated,
            report.weakened,
            report.stale_skipped,
            report.known_skipped,
            report.evicted,
            strengths.first().unwrap(),
            median,
            strengths.last().unwrap(),
            reactivated
        );
        // Sanity: strength now actually ranks (not all equal like confidence was).
        assert!(
            strengths.last().unwrap() - strengths.first().unwrap() > 0.01,
            "strength must spread, unlike saturated confidence"
        );
    }

    /// The watermark keeps a feedback event from reinforcing forever. Without it,
    /// every cycle would re-apply the whole down-vote history and spiral a
    /// rejected pattern to zero.
    #[test]
    fn run_cycle_applies_each_feedback_event_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("subconscious")).unwrap();
        store.init_dirs().unwrap();

        let patterns = vec![pat("p1", 0.6, 0.6, 2.5, 0)];
        store.write_json("dreams/patterns.json", &patterns).unwrap();
        let assocs = vec![assoc("i1", &["p1"])];
        store
            .write_json("dreams/associations.json", &assocs)
            .unwrap();
        // One dated down-vote in the feedback lane.
        store
            .append_jsonl(
                "dreams/insight-feedback.jsonl",
                &serde_json::json!({"insight_id":"i1","rating":"down","ts":"2026-07-01T00:00:00+00:00"}),
            )
            .unwrap();

        let r1 = run_cycle(&store).unwrap();
        assert_eq!(r1.weakened, 1, "the down-vote applies on the first pass");
        let after1: Vec<ExtractedPattern> =
            store.read_json("dreams/patterns.json").unwrap();
        let s1 = after1[0].strength;

        // A second cycle with NO new feedback must not re-apply the old vote.
        let r2 = run_cycle(&store).unwrap();
        assert_eq!(r2.weakened, 0, "the same event never reinforces twice");
        let after2: Vec<ExtractedPattern> =
            store.read_json("dreams/patterns.json").unwrap();
        // Same day, so no fade is owed and no second rejection applies.
        assert!(
            (after2[0].strength - s1).abs() < 1e-12,
            "a same-day cycle neither fades nor re-rejects"
        );
    }
}

#[cfg(test)]
mod relink_tests {
    use super::*;

    fn p(id: &str, text: &str) -> ExtractedPattern {
        ExtractedPattern {
            id: id.into(),
            pattern: text.into(),
            valence: "negative".into(),
            confidence: 0.6,
            category: "approach".into(),
            source_sessions: vec![],
            source_projects: vec![],
            occurrences: 1,
            first_seen: "2026-05-01".into(),
            last_seen: "2026-05-01".into(),
            occurrence_history: vec![],
            strength: 0.5,
            ease: 2.5,
            reactivations: 0,
        }
    }

    fn a(id: &str, linked: &[&str], stable: &[&str]) -> Association {
        Association {
            id: id.into(),
            patterns_linked: linked.iter().map(|s| s.to_string()).collect(),
            hypothesis: format!("hyp {id}"),
            confidence: 0.6,
            actionable: true,
            suggested_rule: None,
            promoted: true,
            dismissed: false,
            auto_intention_id: None,
            patterns_linked_stable: stable.iter().map(|s| s.to_string()).collect(),
            last_seen: None,
            covered_by: None,
        }
    }

    #[test]
    fn live_links_gain_their_text_identity() {
        let ps = vec![p("u1", "Read before edit")];
        let mut assocs = vec![a("x", &["u1"], &[])];
        let (r, archived) = relink(&ps, &mut assocs);
        assert!(archived.is_empty());
        assert_eq!(r.live_links, 1);
        assert!(r.changed());
        assert_eq!(assocs[0].patterns_linked_stable, vec![stable_id("Read before edit")]);
        let (again, _) = relink(&ps, &mut assocs);
        assert!(!again.changed(), "a second pass over settled links changes nothing");
    }

    #[test]
    fn a_reminted_pattern_is_found_again_by_text() {
        let s = stable_id("Read before edit");
        let ps = vec![p("new-uuid", "read BEFORE edit!")];
        let mut assocs = vec![a("x", &["old-uuid"], &[&s])];
        let (r, _) = relink(&ps, &mut assocs);
        assert_eq!(r.relinked, 1);
        assert_eq!(r.dangling_before, 1);
        assert_eq!(assocs[0].patterns_linked, vec!["new-uuid".to_string()]);
    }

    #[test]
    fn evidence_gone_archives_and_partial_loss_drops_only_the_dead_link() {
        let ps = vec![p("u1", "kept")];
        let mut assocs = vec![a("gone", &["dead1", "dead2"], &[]), a("half", &["u1", "dead3"], &[])];
        let (r, archived) = relink(&ps, &mut assocs);
        assert_eq!(archived.len(), 1);
        assert_eq!(archived[0].id, "gone");
        assert_eq!(r.dropped, 3);
        assert_eq!(assocs.len(), 1);
        assert_eq!(assocs[0].patterns_linked, vec!["u1".to_string()]);
        assert_eq!(r.live_links, 1);
    }

    #[test]
    fn an_association_born_without_links_is_left_alone() {
        let mut assocs = vec![a("bare", &[], &[])];
        let (r, archived) = relink(&[], &mut assocs);
        assert!(archived.is_empty());
        assert_eq!(assocs.len(), 1);
        assert!(!r.changed());
    }
}

#[cfg(test)]
mod relink_guard_tests {
    use super::*;

    fn p(id: &str, text: &str) -> ExtractedPattern {
        ExtractedPattern {
            id: id.into(),
            pattern: text.into(),
            valence: "negative".into(),
            confidence: 0.6,
            category: "approach".into(),
            source_sessions: vec![],
            source_projects: vec![],
            occurrences: 1,
            first_seen: "2026-05-01".into(),
            last_seen: "2026-05-01".into(),
            occurrence_history: vec![],
            strength: 0.5,
            ease: 2.5,
            reactivations: 0,
        }
    }

    fn a(linked: &[&str], stable: &[&str]) -> Association {
        Association {
            id: "x".into(),
            patterns_linked: linked.iter().map(|s| s.to_string()).collect(),
            hypothesis: "h".into(),
            confidence: 0.6,
            actionable: true,
            suggested_rule: None,
            promoted: true,
            dismissed: false,
            auto_intention_id: None,
            patterns_linked_stable: stable.iter().map(|s| s.to_string()).collect(),
            last_seen: None,
            covered_by: None,
        }
    }

    #[test]
    fn an_empty_pattern_store_archives_nothing() {
        let mut assocs = vec![a(&["u1", "u2"], &[])];
        let (r, archived) = relink(&[], &mut assocs);
        assert!(r.refused);
        assert!(!r.changed());
        assert!(archived.is_empty());
        assert_eq!(assocs[0].patterns_linked.len(), 2, "links untouched");
    }

    #[test]
    fn a_reminted_link_beside_its_live_twin_is_kept_once() {
        let s = stable_id("t");
        let ps = vec![p("new", "t")];
        let mut first = vec![a(&["old", "new"], &[&s, ""])];
        relink(&ps, &mut first);
        assert_eq!(first[0].patterns_linked, vec!["new".to_string()]);
        let mut second = vec![a(&["new", "old"], &["", &s])];
        relink(&ps, &mut second);
        assert_eq!(second[0].patterns_linked, vec!["new".to_string()]);
    }
}
