//! What a session is shown, and how its reaction is counted.
//!
//! The hook scripts send the daemon one event each: a session began, a prompt
//! was sent, a tool ran. This answers them with the briefing or the rules that
//! apply, records only what was delivered, and turns the owner's correction or
//! praise into a vote on the rules that session saw.

use crate::config::Config;
use crate::events::{HookEvent, HookEventRecord};
use crate::modules::{
    introspection::ReasoningPatterns,
    metacog::ToolActivitySample,
    prospective::{FiredRecord, Intention, Priority, Trigger},
};
use crate::store::Store;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tracing::{debug, info, warn};

/// Relative path (under the data dir) of the hook-event log.
const EVENTS_LOG: &str = "logs/events.jsonl";

/// Dedicated log for UserSignal events from the UserPromptSubmit hook.
/// Separate from EVENTS_LOG so the dreaming module can scan sentiment
/// trends without filtering the general event stream.
const SIGNALS_LOG: &str = "logs/signals.jsonl";

/// Relative path of the metacog real-time tool-activity log. Written on
/// each `ToolUse` hook event as a lightweight heartbeat — counterpart to
/// the deep-sampling batch file `metacog/samples.jsonl`.
const METACOG_ACTIVITY_LOG: &str = "metacog/activity.jsonl";

/// Handle a single hook-script connection.
///
/// Protocol: the client writes one JSON line and closes the write half.
/// We parse it into a `HookEvent`, append to `logs/events.jsonl`, touch
/// the activity signal via the `last_activity` field (task #6 will wire
/// this into state.json), and write an empty response.
///
/// Task #4 (SessionStart response injection) will populate the response
/// body with matched intuitions/intentions for `SessionStart` events.
pub(crate) async fn handle_hook_connection(stream: UnixStream, store: &Store, settings: MatchSettings) -> Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);

    // Read a single line — the hook scripts send exactly one JSON object,
    // newline-terminated. The timeout bounds a client that connects and
    // then neither terminates its line nor closes (each such connection
    // would otherwise pin a task indefinitely).
    let mut line = String::new();
    let bytes_read = match tokio::time::timeout(
        Duration::from_secs(10),
        reader.read_line(&mut line),
    )
    .await
    {
        Ok(read) => read?,
        Err(_) => {
            debug!("Hook connection sent no complete line within 10s, dropping");
            return Ok(());
        }
    };
    if bytes_read == 0 {
        debug!("Empty hook connection, ignoring");
        return Ok(());
    }

    let trimmed = line.trim();
    let event: HookEvent = serde_json::from_str(trimmed)
        .with_context(|| format!("Invalid hook event payload: {trimmed}"))?;
    debug!("Received hook event: {event:?}");

    let record = HookEventRecord::new(event.clone());
    store.append_jsonl(EVENTS_LOG, &record)?;

    // Per-event side effects. `ToolUse` gets a lightweight realtime
    // sample written to metacog/activity.jsonl — the per-tool heartbeat
    // that complements the deep batch sampling done during consolidation.
    // Best-effort: a failed activity write must not drop the event ack.
    if let HookEvent::ToolUse { tool, ts } = &event {
        let sample = ToolActivitySample {
            received_at: record.received_at,
            tool: tool.clone(),
            hook_ts: *ts,
        };
        if let Err(e) = store.append_jsonl(METACOG_ACTIVITY_LOG, &sample) {
            warn!("Failed to write metacog activity sample: {e:#}");
        }
    }

    // `UserSignal` gets a secondary write to logs/signals.jsonl so the
    // dreaming module can query sentiment trends independently of the
    // general event stream. Best-effort like the metacog activity write.
    if let HookEvent::UserSignal { .. } = &event
        && let Err(e) = store.append_jsonl(SIGNALS_LOG, &record)
    {
        warn!("Failed to write user signal to signals log: {e:#}");
    }

    // D3 v2 (2026-05-01): if this user prompt is a correction and any
    // dream-spawned intention fired in the recent past, infer that the
    // surfaced intention was unhelpful and write an auto-downvote into
    // insight-feedback.jsonl. The next Wake cycle will apply it; per D3 v1,
    // confidence dropping below 0.2 then marks the source association
    // dismissed permanently.
    if let HookEvent::UserSignal {
        correction,
        positive,
        session_id,
        entrypoint,
        prompt_words,
        ..
    } = &event
    {
        // A prompt that both corrects and praises says nothing clear.
        let rating = match (*correction, *positive) {
            (true, false) => Some(("down", "auto-correction")),
            (false, true) => Some(("up", "auto-positive")),
            _ => None,
        };
        if let Some((rating, source)) = rating
            && let Err(e) = vote_on_surfaced_intentions(
                store,
                session_id.as_deref(),
                entrypoint.as_deref(),
                rating,
                source,
                prompt_words,
            )
        {
            warn!("feedback vote failed: {e:#}");
        }
    }

    // SessionStart is the only event that gets a non-empty response —
    // the hook script echoes whatever we write back into Claude's context.
    // For all other events we just ack with an empty body.
    let build_started = std::time::Instant::now();
    let (response, shown, shown_to) = match &event {
        HookEvent::SessionStart {
            cwd, entrypoint, ..
        } if crate::transcript::classify_fields(entrypoint.as_deref(), cwd.as_deref())
            != crate::transcript::TranscriptKind::Interactive =>
        {
            // A headless run (juror, linter, reviewer) or an agent seat in a
            // scratch or worktree directory gets no briefing, so it spends no
            // intention budget and can cast no vote. Same classifier as the
            // learning modules use.
            (String::new(), vec![], None)
        }
        HookEvent::SessionStart { cwd, session_id, .. } => {
            let (text, ids, _has_introspection) = build_session_start_response_for(
                store,
                cwd.as_deref(),
                session_id.as_deref(),
                false,
            );
            (text, ids, session_id.clone())
        }
        HookEvent::PromptRules { cwd, entrypoint, .. }
            if crate::transcript::classify_fields(entrypoint.as_deref(), cwd.as_deref())
                != crate::transcript::TranscriptKind::Interactive =>
        {
            (String::new(), vec![], None)
        }
        HookEvent::PromptRules { session_id, prompt_words, asks, .. } => {
            let (text, ids) = rules_for_prompt(store, session_id.as_deref(), prompt_words, asks.as_deref(), settings);
            (text, ids, session_id.clone())
        }
        _ => (String::new(), vec![], None),
    };
    if !response.is_empty() {
        // A hung-up client (its recv timeout beat our build) is a delivery
        // miss, not a malfunction — log it as such, with the latency that
        // caused it, instead of the generic handler-failed warn.
        let write_result = async {
            writer.write_all(response.as_bytes()).await?;
            writer.shutdown().await
        }
        .await;
        if let Err(e) = write_result {
            if e.kind() == std::io::ErrorKind::BrokenPipe {
                debug!(
                    "SessionStart briefing undeliverable — client hung up first \
                     (briefing {} bytes, built in {}ms)",
                    response.len(),
                    build_started.elapsed().as_millis()
                );
                return Ok(());
            }
            return Err(e.into());
        }
        // Delivered: only now do the shown rules count as surfaced, spend a
        // fire, and become what a later correction or praise votes on.
        record_surfacings(store, &shown, shown_to.as_deref());
    }

    Ok(())
}

/// When the owner corrects or praises Claude, vote on the dream-made rules that
/// session was shown.
///
/// A fire is recorded only once a rule's text was handed over, so the session's
/// own fired records are exactly what it saw; there is no time window. Each
/// (session, intention, rating) is voted once, however many times the owner
/// repeats themselves. Only interactive sessions vote: a known headless
/// entrypoint never does, and an absent one (an older hook) can only match
/// fires from a session that passed SessionStart's own filter.
/// Words that carry no topic in a chat prompt, on top of the rule-order words.
const PROMPT_FILLER_WORDS: &[&str] = &[
    "please", "again", "like", "want", "need", "okay", "thanks", "going", "doing", "think",
    "know", "said", "wrong", "right", "something", "thing", "still", "really", "because",
    "were", "been", "much", "some", "back", "work", "works", "good", "same", "does", "didn",
];

/// The most votes one correction or praise may cast.
const MAX_VOTES_PER_SIGNAL: usize = 3;

fn is_topic_word(w: &str) -> bool {
    w.len() >= 4
        && !crate::modules::dreaming::GENERIC_RULE_WORDS.contains(&w)
        && !PROMPT_FILLER_WORDS.contains(&w)
}

/// Is this prompt machine input (a sub-agent's task notification) rather than
/// the owner speaking? Its words arrive with the hook event.
fn is_machine_prompt(prompt_words: &[String]) -> bool {
    prompt_words.iter().any(|w| w == "task-notification")
}

/// Does a rule share two topic words (four letters or more, not filler) with
/// the prompt that corrected or praised the session? One shared word is
/// chance, and no words means no relevance.
fn touches_prompt(message: &str, prompt_words: &[String]) -> bool {
    let words: std::collections::HashSet<&str> = prompt_words.iter().map(String::as_str).collect();
    let shared: std::collections::HashSet<String> = message
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| is_topic_word(w) && words.contains(w.as_str()))
        .collect();
    shared.len() >= 2
}

fn vote_on_surfaced_intentions(
    store: &Store,
    session_id: Option<&str>,
    entrypoint: Option<&str>,
    rating: &str,
    source: &str,
    prompt_words: &[String],
) -> Result<usize> {
    use serde_json::json;

    let Some(session_id) = session_id.filter(|s| !s.is_empty()) else {
        return Ok(0);
    };
    if entrypoint.is_some_and(|ep| !crate::events::is_interactive_entrypoint(ep)) {
        return Ok(0);
    }
    if is_machine_prompt(prompt_words) {
        return Ok(0);
    }
    let fired: Vec<FiredRecord> = store
        .read_jsonl("intentions/fired.jsonl")
        .unwrap_or_default();
    let shown: Vec<&str> = {
        let mut v: Vec<&str> = fired
            .iter()
            .filter(|r| r.session_id == session_id)
            .map(|r| r.intention_id.as_str())
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    if shown.is_empty() {
        return Ok(0);
    }

    let registry: Vec<Intention> = store
        .read_jsonl("intentions/registry.jsonl")
        .unwrap_or_default();
    let intention_by_id: std::collections::HashMap<&str, &Intention> =
        registry.iter().map(|i| (i.id.as_str(), i)).collect();

    // Votes already cast by this session, so a repeat signal is a no-op.
    let already: std::collections::HashSet<(String, String)> = store
        .read_jsonl::<serde_json::Value>("dreams/insight-feedback.jsonl")
        .unwrap_or_default()
        .into_iter()
        .filter(|v| v.get("sid").and_then(|s| s.as_str()) == Some(session_id))
        .filter_map(|v| {
            Some((
                v.get("intention_id")?.as_str()?.to_string(),
                v.get("rating")?.as_str()?.to_string(),
            ))
        })
        .collect();

    let mut voted = 0usize;
    for intention_id in shown {
        if voted >= MAX_VOTES_PER_SIGNAL {
            break;
        }
        if already.contains(&(intention_id.to_string(), rating.to_string())) {
            continue;
        }
        let Some(intent) = intention_by_id.get(intention_id) else {
            continue;
        };
        // A correction about something else says nothing about this rule.
        if !touches_prompt(&intent.action.message, prompt_words) {
            continue;
        }
        let Some(assoc_id) = intent.action.source.strip_prefix("dream-wake:") else {
            continue;
        };
        let entry = json!({
            "insight_id": assoc_id,
            "rating": rating,
            "source": source,
            "ts": Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
            "intention_id": intention_id,
            "sid": session_id,
        });
        store.append_jsonl("dreams/insight-feedback.jsonl", &entry)?;
        voted += 1;
    }
    if voted > 0 {
        info!("feedback: {rating}-voted {voted} intention(s) shown to session {session_id}");
    }
    Ok(voted)
}

/// Compose the markdown briefing the hook echoes into Claude's context
/// at session start.
///
/// SessionStart carries no message text (only a timestamp), so we can
/// only surface context-free signal:
///   1. Broadcast intentions — `Trigger::Time` entries where the
///      `after` gate has passed and `keywords` is empty. Context-gated
///      intentions (Event/Context triggers) need the first user prompt
///      to match against and are deferred until we can hook
///      UserPromptSubmit.
///   2. Reasoning patterns from the latest introspection report —
///      recent strengths, weaknesses, and common assumptions.
///
/// Returns an empty string when nothing is worth surfacing. An empty
/// body is the correct no-op signal for the shell hook — it writes
/// nothing into Claude's context.
#[cfg(test)]
fn build_session_start_response(store: &Store, cwd: Option<&str>) -> (String, Vec<String>, bool) {
    build_session_start_response_for(store, cwd, None, true)
}

/// The session-start briefing. With `record`, the shown intentions are
/// counted as surfaced at once; the hook path passes false and records only
/// after delivery.

fn build_session_start_response_for(
    store: &Store,
    cwd: Option<&str>,
    session_id: Option<&str>,
    record: bool,
) -> (String, Vec<String>, bool) {
    let mut sections: Vec<String> = Vec::new();
    let mut surfaced_ids: Vec<String> = Vec::new();
    let mut has_introspection = false;

    // ── 0. D6 — per-project brief if cwd provided and brief exists ──
    if let Some(cwd_str) = cwd {
        // We don't have a Config here, so build the module without one —
        // generation needs config but read_for_cwd doesn't. Construct a
        // minimal stand-in: pass the same Store; the read path doesn't
        // touch config.
        let id = crate::modules::project_briefs::ProjectBriefsModule::encode_cwd(cwd_str);
        let path = store.path(&format!("dreams/project-briefs/{id}.md"));
        // A brief goes stale as the project moves; past two weeks it misleads.
        let fresh = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age <= std::time::Duration::from_secs(14 * 86_400));
        if fresh && let Ok(brief) = std::fs::read_to_string(&path) {
            let trimmed = brief.trim();
            if !trimmed.is_empty() {
                sections.push(format!("## Project brief\n\n{trimmed}"));
            }
        }
    }

    // ── 1. Broadcast intentions ─────────────────────────────
    if let Some((section, ids)) = broadcast_intentions_section_for(store, session_id, record) {
        sections.push(section);
        surfaced_ids = ids;
    }

    // ── 2. Introspection patterns ───────────────────────────
    if let Some(section) = introspection_patterns_section(store) {
        sections.push(section);
        has_introspection = true;
    }

    if sections.is_empty() {
        return (String::new(), Vec::new(), false);
    }

    let mut out = String::from("# i-dream briefing\n\n");
    out.push_str(&sections.join("\n\n"));
    out.push('\n');
    (out, surfaced_ids, has_introspection)
}

/// Surface active intentions from the registry into the session briefing.
///
/// Includes both broadcast-ready (Time triggers with no keywords) and
/// Context-trigger intentions. Context triggers are behavioral rules
/// derived from dream insights — they don't need keyword matching against
/// a specific message because they apply broadly to session behavior.
/// Surfacing them here closes the dream→session feedback loop.
///
/// Each surfaced intention gets its fire_count incremented and a
/// FiredRecord logged so we can track engagement.
/// Serializes the registry read-modify-write below. Each socket connection
/// runs on its own task, so simultaneous session starts used to race on
/// one shared tmp file and lose fire counts.
static REGISTRY_REWRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Count one surfacing of each id: bump its fire count in the registry and
/// log a fired record for the session. Caller holds `REGISTRY_REWRITE`.
fn persist_fires(
    store: &Store,
    registry: &mut [Intention],
    ids: &[String],
    session_id: Option<&str>,
    now: DateTime<Utc>,
) {
    for intent in registry.iter_mut() {
        if ids.contains(&intent.id) {
            intent.fire_count += 1;
            intent.last_fired = Some(now);
        }
    }
    let registry_path = store.path("intentions/registry.jsonl");
    let tmp_path = registry_path.with_extension("tmp");
    let lines: String = registry
        .iter()
        .filter_map(|i| serde_json::to_string(i).ok())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    if let Err(e) =
        std::fs::write(&tmp_path, &lines).and_then(|_| std::fs::rename(&tmp_path, &registry_path))
    {
        warn!("Failed to update intention fire counts: {e:#}");
    }
    for id in ids {
        let record = FiredRecord {
            intention_id: id.clone(),
            fired_at: now,
            session_id: session_id.unwrap_or_default().to_string(),
            was_relevant: None,
        };
        let _ = store.append_jsonl("intentions/fired.jsonl", &record);
    }
}

/// Record that `ids` reached a session's context. Called only after the
/// briefing was written, so a briefing the client gave up on spends no fire
/// and attracts no vote.
///
/// Claude Code sends SessionStart twice for one session, so a rule this
/// session already counted is skipped: one session spends one fire.
fn record_surfacings(store: &Store, ids: &[String], session_id: Option<&str>) {
    if ids.is_empty() {
        return;
    }
    let _guard = REGISTRY_REWRITE.lock().unwrap_or_else(|p| p.into_inner());
    let fresh: Vec<String> = match session_id.filter(|s| !s.is_empty()) {
        Some(sid) => {
            let seen: std::collections::HashSet<String> = store
                .read_jsonl::<FiredRecord>("intentions/fired.jsonl")
                .unwrap_or_default()
                .into_iter()
                .filter(|r| r.session_id == sid)
                .map(|r| r.intention_id)
                .collect();
            ids.iter().filter(|id| !seen.contains(*id)).cloned().collect()
        }
        None => ids.to_vec(),
    };
    if fresh.is_empty() {
        return;
    }
    let mut registry: Vec<Intention> = store
        .read_jsonl("intentions/registry.jsonl")
        .unwrap_or_default();
    persist_fires(store, &mut registry, &fresh, session_id, Utc::now());
}

/// The most rules one prompt may bring into context.
const MAX_RULES_PER_PROMPT: usize = 2;

/// A prompt word in the form rule keywords are stored in: a plural folded to
/// its singular, and nothing at all for a word that carries no topic.
fn topic_word(word: &str) -> Option<String> {
    let mut w = word.to_lowercase();
    if !is_topic_word(&w) {
        return None;
    }
    if w.len() > 4 && w.ends_with('s') && !w.ends_with("ss") {
        w.pop();
    }
    is_topic_word(&w).then_some(w)
}

/// How rules are matched to prompts, from the owner's config.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MatchSettings {
    /// The score a rule must reach to be shown (see `match_score`).
    threshold: f64,
    /// Hours before a rule shown in one session may appear in another.
    priming_hours: f64,
}

impl MatchSettings {
    pub(crate) fn from_config(config: &Config) -> Self {
        Self {
            threshold: config.modules.prospective.match_threshold,
            priming_hours: config.modules.intuition.priming_decay_hours,
        }
    }
}

#[cfg(test)]
impl Default for MatchSettings {
    /// Lenient, because a test registry of two or three rules makes every word
    /// look common. No priming window, so tests see per-session behaviour alone.
    fn default() -> Self {
        Self { threshold: 0.4, priming_hours: 0.0 }
    }
}

/// A word cut down to a rough root, so "merging", "merged" and "merge" count
/// as the same word. Only the common English endings are handled, and a root
/// must keep four letters, so short words pass through unchanged.
pub(crate) fn word_root(word: &str) -> String {
    const ENDINGS: [&str; 19] = [
        "ications", "ication", "ations", "ation", "ings", "ates", "ions", "ing", "ate", "ion",
        "ied", "ies", "ers", "ed", "er", "es", "e", "s", "y",
    ];
    ENDINGS
        .iter()
        .find_map(|ending| word.strip_suffix(ending).filter(|root| root.len() >= 4))
        .unwrap_or(word)
        .to_string()
}

/// The roots of a rule's keywords, without the words that carry no topic.
fn keyword_roots(keywords: &[String]) -> std::collections::HashSet<String> {
    keywords.iter().filter_map(|k| topic_root(k)).collect()
}

/// The root of a word that carries a topic, before and after the cut.
fn topic_root(word: &str) -> Option<String> {
    topic_word(word).map(|w| word_root(&w)).filter(|root| is_topic_word(root))
}

/// How strongly a prompt matches a rule, from 0 to 1.
///
/// Each shared word adds evidence, and a word few rules use adds more than one
/// most rules use. A long prompt shares words with almost anything by chance,
/// so each word counts for less once a prompt passes `FOCUSED_PROMPT_WORDS`.
/// This compares word forms, not meaning: an embedding model cannot answer
/// inside the hook's one-second limit when it is cold.
fn match_score<'a>(
    shared: impl Iterator<Item = &'a String>,
    rules_using: &std::collections::HashMap<String, usize>,
    rule_count: usize,
    prompt_topic_words: usize,
) -> f64 {
    let spread = rule_count.saturating_sub(1).max(1) as f64;
    let focus = (FOCUSED_PROMPT_WORDS / prompt_topic_words.max(1) as f64).min(1.0).sqrt();
    let unexplained: f64 = shared
        .map(|root| {
            let others = rules_using.get(root).copied().unwrap_or(1).saturating_sub(1) as f64;
            1.0 - (0.25 + 0.30 * (1.0 - others / spread)) * focus
        })
        .product();
    1.0 - unexplained
}

/// The prompt length, in topic words, up to which every word counts in full.
const FOCUSED_PROMPT_WORDS: f64 = 25.0;

/// The behavioural rules this prompt is about, for the hook to put into context.
///
/// A rule's keywords describe behaviour, so the owner's words are what can match
/// them. Two shared topic words are always needed, because one is chance, and
/// together they must reach the configured score. The rule must also be about the
/// kind of thing the prompt asks for (`asks`). A session sees a rule once, a
/// rule just shown elsewhere waits out the priming window, and the strongest
/// matches win the two places. Spending a fire is left to the caller, once the
/// text has been handed over.
fn rules_for_prompt(
    store: &Store,
    session_id: Option<&str>,
    prompt_words: &[String],
    asks: Option<&[String]>,
    settings: MatchSettings,
) -> (String, Vec<String>) {
    let said: std::collections::HashSet<String> =
        prompt_words.iter().filter_map(|w| topic_root(w)).collect();
    if said.len() < 2 {
        return (String::new(), vec![]);
    }
    let _guard = REGISTRY_REWRITE.lock().unwrap_or_else(|p| p.into_inner());
    let registry: Vec<Intention> = store
        .read_jsonl("intentions/registry.jsonl")
        .unwrap_or_default();
    let seen: std::collections::HashSet<String> = match session_id.filter(|s| !s.is_empty()) {
        Some(sid) => store
            .read_jsonl::<FiredRecord>("intentions/fired.jsonl")
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.session_id == sid)
            .map(|r| r.intention_id)
            .collect(),
        None => Default::default(),
    };
    let now = Utc::now();
    let standing = std::cell::LazyCell::new(crate::modules::dreaming::standing_rules);
    let priming_window = chrono::Duration::minutes((settings.priming_hours * 60.0) as i64);
    let candidates: Vec<(&Intention, std::collections::HashSet<String>, usize)> = registry
        .iter()
        .filter(|i| i.expires > now && i.fire_count < i.max_fires)
        .filter_map(|i| {
            let Trigger::Context { keywords, min_keyword_matches } = &i.trigger else {
                return None;
            };
            Some((i, keyword_roots(keywords), *min_keyword_matches))
        })
        .collect();
    let mut rules_using: std::collections::HashMap<String, usize> = Default::default();
    for root in candidates.iter().flat_map(|(_, roots, _)| roots) {
        *rules_using.entry(root.clone()).or_default() += 1;
    }
    let mut matched: Vec<(f64, &Intention)> = candidates
        .iter()
        .filter(|(i, _, _)| !seen.contains(&i.id))
        .filter(|(i, _, _)| asks.is_none_or(|asked| crate::asks::rule_answers(&i.action.message, asked)))
        .filter(|(i, _, _)| i.last_fired.is_none_or(|fired| now - fired >= priming_window))
        .filter_map(|(i, roots, min_matches)| {
            let shared: Vec<&String> = roots.intersection(&said).collect();
            let score = match_score(shared.iter().copied(), &rules_using, candidates.len(), said.len());
            (shared.len() >= (*min_matches).max(2) && score >= settings.threshold).then_some((score, *i))
        })
        .filter(|(_, i)| {
            !(i.action.source.starts_with("dream-wake:")
                && crate::modules::dreaming::restates_standing_rule(&i.action.message, &standing))
        })
        .collect();
    matched.sort_by(|(score_a, a), (score_b, b)| {
        let rank = |i: &Intention| match i.action.priority {
            Priority::High => 0,
            Priority::Medium => 1,
            Priority::Low => 2,
        };
        score_b.total_cmp(score_a).then_with(|| rank(a).cmp(&rank(b)))
    });
    matched.truncate(MAX_RULES_PER_PROMPT);
    let lines: Vec<String> = matched
        .iter()
        .map(|(_, i)| format!("[i-dream rule] {} {}", i.action.message, crate::firings::intention_tag(&i.id)))
        .collect();
    let ids = matched.iter().map(|(_, i)| i.id.clone()).collect();
    (lines.join("\n"), ids)
}

fn broadcast_intentions_section_for(
    store: &Store,
    session_id: Option<&str>,
    record: bool,
) -> Option<(String, Vec<String>)> {
    let _guard = REGISTRY_REWRITE.lock().unwrap_or_else(|p| p.into_inner());
    let mut registry: Vec<Intention> = store
        .read_jsonl("intentions/registry.jsonl")
        .unwrap_or_default();
    if registry.is_empty() {
        return None;
    }

    let now = Utc::now();
    let standing = std::cell::LazyCell::new(crate::modules::dreaming::standing_rules);
    let surfaced_ids: Vec<String> = registry
        .iter()
        .filter(|intent| intent.expires > now)
        // A rule Claude already loads from its standing rules is not worth a fire.
        .filter(|intent| {
            !(intent.action.source.starts_with("dream-wake:")
                && crate::modules::dreaming::restates_standing_rule(&intent.action.message, &standing))
        })
        .filter(|intent| intent.fire_count < intent.max_fires)
        .filter(|intent| match &intent.trigger {
            // Broadcast Time triggers (original behavior)
            Trigger::Time { after, keywords } => *after <= now && keywords.is_empty(),
            // Behavioural rules arrive with the prompt they are about, where
            // the briefing's size cap cannot drop them.
            Trigger::Context { .. } => false,
            // Event triggers need keyword matching — skip at session start
            Trigger::Event { .. } => false,
        })
        .map(|i| i.id.clone())
        .collect();

    if surfaced_ids.is_empty() {
        return None;
    }

    if record {
        persist_fires(store, &mut registry, &surfaced_ids, session_id, now);
    }

    // Build the output section, sorted by priority.
    let mut to_surface: Vec<&Intention> = registry
        .iter()
        .filter(|i| surfaced_ids.contains(&i.id))
        .collect();
    to_surface.sort_by_key(|i| match i.action.priority {
        Priority::High => 0,
        Priority::Medium => 1,
        Priority::Low => 2,
    });

    let mut s = format!(
        "## Behavioral rules ({})\nWhen a rule changes what you do, cite its tag (e.g. {}) in your reply.",
        to_surface.len(),
        crate::firings::intention_tag("0a1b2c3d")
    );
    for intent in to_surface {
        let tag = match intent.action.priority {
            Priority::High => "high",
            Priority::Medium => "medium",
            Priority::Low => "low",
        };
        s.push_str(&format!(
            "\n- [{tag}] {} {}",
            intent.action.message,
            crate::firings::intention_tag(&intent.id)
        ));
    }
    Some((s, surfaced_ids))
}

/// Surface strengths/weaknesses/assumptions from the latest
/// introspection report, if one exists.
fn introspection_patterns_section(store: &Store) -> Option<String> {
    if !store.exists("introspection/patterns.json") {
        return None;
    }
    let patterns: ReasoningPatterns = store.read_json("introspection/patterns.json").ok()?;

    let strengths = patterns.strength_patterns.join(", ");
    let weaknesses = patterns.weakness_patterns.join(", ");
    let assumptions = patterns.common_assumptions.join(", ");

    // If every field is empty there's nothing worth surfacing.
    if strengths.is_empty() && weaknesses.is_empty() && assumptions.is_empty() {
        return None;
    }

    let mut s = String::from("## Self-awareness");
    if !strengths.is_empty() {
        s.push_str(&format!("\nRecent strengths: {strengths}"));
    }
    if !weaknesses.is_empty() {
        s.push_str(&format!("\nWatch for: {weaknesses}"));
    }
    if !assumptions.is_empty() {
        s.push_str(&format!("\nCommon assumptions: {assumptions}"));
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::introspection::Trend;
    use crate::modules::prospective::Action;
    use tempfile::TempDir;
    use tokio::io::AsyncReadExt;
    use tokio::net::UnixListener;

    // ── Socket listener end-to-end ────────────────────────────
    // This is the only test in the project that actually spins up
    // a real Unix socket. It verifies the full round-trip of the
    // hook-script protocol:
    //   client writes a JSON line → daemon parses → event lands
    //   in logs/events.jsonl with a daemon-side timestamp.
    //
    // If this breaks, hook-to-daemon communication is dead even
    // though the event schema tests still pass.

    #[tokio::test]
    async fn handle_hook_connection_persists_event_to_jsonl() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        // Bind a throwaway socket inside the tempdir
        let socket_path = dir.path().join("test.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();

        // Client task: connect and write a real session_start payload.
        // We read the response to EOF as the sync point — explicit
        // shutdown() races with the server's close on macOS.
        let client_path = socket_path.clone();
        let client = tokio::spawn(async move {
            let mut stream = UnixStream::connect(&client_path).await.unwrap();
            let payload = r#"{"event":"session_start","ts":42}"#;
            stream.write_all(payload.as_bytes()).await.unwrap();
            stream.write_all(b"\n").await.unwrap();
            let mut buf = Vec::new();
            let _ = stream.read_to_end(&mut buf).await;
        });

        // Server side: accept + handle
        let (stream, _) = listener.accept().await.unwrap();
        handle_hook_connection(stream, &store, MatchSettings::default()).await.unwrap();
        client.await.unwrap();

        // Verify persistence
        let records: Vec<HookEventRecord> = store.read_jsonl(EVENTS_LOG).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(
            records[0].event,
            HookEvent::SessionStart { ts: 42, cwd: None, session_id: None, entrypoint: None }
        );
    }

    #[tokio::test]
    async fn handle_hook_connection_rejects_malformed_payload() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let socket_path = dir.path().join("bad.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();

        let client_path = socket_path.clone();
        let client = tokio::spawn(async move {
            let mut stream = UnixStream::connect(&client_path).await.unwrap();
            // Not valid JSON for any HookEvent variant
            stream.write_all(b"not json\n").await.unwrap();
            let mut buf = Vec::new();
            let _ = stream.read_to_end(&mut buf).await;
        });

        let (stream, _) = listener.accept().await.unwrap();
        let result = handle_hook_connection(stream, &store, MatchSettings::default()).await;
        client.await.unwrap();

        assert!(result.is_err(), "Bad payload should produce an error");
        // And nothing should have been written
        assert_eq!(store.count_jsonl(EVENTS_LOG).unwrap(), 0);
    }

    #[tokio::test]
    async fn handle_hook_connection_handles_multiple_events_in_sequence() {
        // The listener calls handle_hook_connection once per accept.
        // This test verifies that multiple sequential events all land
        // in order — the order guarantee is what lets the metacog
        // module correlate tool_use events with their session bounds.
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let socket_path = dir.path().join("seq.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();

        let payloads = [
            r#"{"event":"session_start","ts":100}"#,
            r#"{"event":"tool_use","tool":"Read","ts":101}"#,
            r#"{"event":"tool_use","tool":"Edit","ts":102}"#,
            r#"{"event":"session_end","ts":103}"#,
        ];

        for payload in payloads {
            let client_path = socket_path.clone();
            let payload_owned = payload.to_string();
            let client = tokio::spawn(async move {
                let mut stream = UnixStream::connect(&client_path).await.unwrap();
                stream.write_all(payload_owned.as_bytes()).await.unwrap();
                stream.write_all(b"\n").await.unwrap();
                let mut buf = Vec::new();
                let _ = stream.read_to_end(&mut buf).await;
            });
            let (stream, _) = listener.accept().await.unwrap();
            handle_hook_connection(stream, &store, MatchSettings::default()).await.unwrap();
            client.await.unwrap();
        }

        let records: Vec<HookEventRecord> = store.read_jsonl(EVENTS_LOG).unwrap();
        assert_eq!(records.len(), 4);
        assert_eq!(
            records[0].event,
            HookEvent::SessionStart { ts: 100, cwd: None, session_id: None, entrypoint: None }
        );
        assert_eq!(
            records[1].event,
            HookEvent::ToolUse {
                tool: "Read".into(),
                ts: 101
            }
        );
        assert_eq!(
            records[2].event,
            HookEvent::ToolUse {
                tool: "Edit".into(),
                ts: 102
            }
        );
        assert_eq!(records[3].event, HookEvent::SessionEnd { ts: 103 });

        // Task #6: the two tool_use events should ALSO have been sampled
        // to metacog/activity.jsonl as real-time heartbeat records. The
        // session_start/session_end events must NOT appear there.
        let activity: Vec<ToolActivitySample> = store.read_jsonl(METACOG_ACTIVITY_LOG).unwrap();
        assert_eq!(
            activity.len(),
            2,
            "Only the two tool_use events should land in the activity log"
        );
        assert_eq!(activity[0].tool, "Read");
        assert_eq!(activity[0].hook_ts, 101);
        assert_eq!(activity[1].tool, "Edit");
        assert_eq!(activity[1].hook_ts, 102);
    }

    // ── PostToolUse → metacog activity sampling (Task #6) ─────
    // Every tool_use event from the shell hook must land in
    // metacog/activity.jsonl as a lightweight heartbeat sample.
    // This is the realtime counterpart to the deep post-session
    // sampling that happens during consolidation. If this breaks,
    // metacog loses its per-tool heartbeat signal and the daemon
    // has no way to prioritize which sessions to deep-sample.

    #[tokio::test]
    async fn tool_use_writes_metacog_activity_sample() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let socket_path = dir.path().join("tool.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();

        let client_path = socket_path.clone();
        let client = tokio::spawn(async move {
            let mut stream = UnixStream::connect(&client_path).await.unwrap();
            let payload = r#"{"event":"tool_use","tool":"Grep","ts":777}"#;
            stream.write_all(payload.as_bytes()).await.unwrap();
            stream.write_all(b"\n").await.unwrap();
            let mut buf = Vec::new();
            let _ = stream.read_to_end(&mut buf).await;
        });

        let (stream, _) = listener.accept().await.unwrap();
        let before = Utc::now();
        handle_hook_connection(stream, &store, MatchSettings::default()).await.unwrap();
        let after = Utc::now();
        client.await.unwrap();

        let samples: Vec<ToolActivitySample> = store.read_jsonl(METACOG_ACTIVITY_LOG).unwrap();
        assert_eq!(samples.len(), 1, "tool_use must produce exactly one sample");
        assert_eq!(samples[0].tool, "Grep");
        assert_eq!(samples[0].hook_ts, 777);
        assert!(
            samples[0].received_at >= before && samples[0].received_at <= after,
            "received_at must be set to the daemon-side receive time"
        );
    }

    #[tokio::test]
    async fn session_start_does_not_write_activity_sample() {
        // Only tool_use events produce activity samples. SessionStart
        // and SessionEnd must not pollute the activity log — they're
        // not tool heartbeats.
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let socket_path = dir.path().join("start.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();

        let client_path = socket_path.clone();
        let client = tokio::spawn(async move {
            let mut stream = UnixStream::connect(&client_path).await.unwrap();
            stream
                .write_all(b"{\"event\":\"session_start\",\"ts\":1}\n")
                .await
                .unwrap();
            let mut buf = Vec::new();
            let _ = stream.read_to_end(&mut buf).await;
        });

        let (stream, _) = listener.accept().await.unwrap();
        handle_hook_connection(stream, &store, MatchSettings::default()).await.unwrap();
        client.await.unwrap();

        // The events log should have the session_start event…
        assert_eq!(store.count_jsonl(EVENTS_LOG).unwrap(), 1);
        // …but the activity log should be empty / nonexistent.
        assert_eq!(store.count_jsonl(METACOG_ACTIVITY_LOG).unwrap(), 0);
    }

    // ── SessionStart briefing composer ────────────────────────
    // build_session_start_response is what the hook script echoes
    // into Claude's context at session start. It has to:
    //   1. Return empty when there's nothing worth saying
    //   2. Surface time-unlocked broadcast intentions only
    //   3. Ignore keyword-gated intentions (they need a prompt to
    //      match against — SessionStart has no text)
    //   4. Surface introspection strengths/weaknesses when present
    //
    // These tests lock the minimum-signal contract: we don't want
    // the daemon injecting noise into every new session.

    fn mk_store() -> (TempDir, Store) {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();
        (dir, store)
    }

    fn broadcast_intention(
        id: &str,
        message: &str,
        priority: Priority,
        after_offset: chrono::Duration,
    ) -> Intention {
        Intention {
            id: id.into(),
            trigger: Trigger::Time {
                after: Utc::now() + after_offset,
                keywords: vec![],
            },
            action: Action {
                message: message.into(),
                priority,
                source: "test".into(),
            },
            created: Utc::now() - chrono::Duration::days(1),
            expires: Utc::now() + chrono::Duration::days(7),
            fire_count: 0,
            max_fires: 5,
            last_fired: None,
        }
    }

    #[test]
    fn session_start_response_empty_when_no_data() {
        let (_dir, store) = mk_store();
        let (out, _, _) = build_session_start_response(&store, None);
        assert!(
            out.is_empty(),
            "Empty store should yield empty response, got: {out:?}"
        );
    }

    #[test]
    fn session_start_response_surfaces_broadcast_intention() {
        let (_dir, store) = mk_store();
        // after = 1 hour ago, keywords empty → broadcastable
        let intention = broadcast_intention(
            "b-1",
            "Update CHANGELOG for v0.5.0",
            Priority::High,
            chrono::Duration::hours(-1),
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(out.contains("# i-dream briefing"), "missing header: {out}");
        assert!(
            out.contains("## Behavioral rules (1)"),
            "missing section: {out}"
        );
        assert!(out.contains("[high]"), "missing priority tag: {out}");
        assert!(
            out.contains("Update CHANGELOG for v0.5.0"),
            "missing message: {out}"
        );
    }

    #[test]
    fn session_start_response_skips_future_gated_intention() {
        let (_dir, store) = mk_store();
        // after is 1 hour in the future → NOT broadcastable yet
        let intention = broadcast_intention(
            "future-1",
            "Scheduled reminder",
            Priority::Medium,
            chrono::Duration::hours(1),
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(
            out.is_empty(),
            "Future-gated time intentions should not fire at session start: {out:?}"
        );
    }

    #[test]
    fn session_start_response_skips_keyword_gated_triggers() {
        let (_dir, store) = mk_store();
        // Event trigger with keywords — can't match SessionStart (no text)
        let event_intention = Intention {
            id: "evt-1".into(),
            trigger: Trigger::Event {
                condition: "kw".into(),
                keywords: vec!["deploy".into()],
                file_patterns: vec![],
            },
            action: Action {
                message: "Check deploy config".into(),
                priority: Priority::High,
                source: "test".into(),
            },
            created: Utc::now(),
            expires: Utc::now() + chrono::Duration::days(7),
            fire_count: 0,
            max_fires: 3,
            last_fired: None,
        };
        store
            .append_jsonl("intentions/registry.jsonl", &event_intention)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(
            out.is_empty(),
            "Keyword-gated intentions need a prompt to match — must not surface at session start: {out:?}"
        );
    }

    #[test]
    fn session_start_response_sorts_intentions_by_priority() {
        let (_dir, store) = mk_store();
        // Insert in low → high → medium order; expected order in
        // output is high, medium, low.
        let ago = chrono::Duration::hours(-1);
        store
            .append_jsonl(
                "intentions/registry.jsonl",
                &broadcast_intention("low-1", "Low thing", Priority::Low, ago),
            )
            .unwrap();
        store
            .append_jsonl(
                "intentions/registry.jsonl",
                &broadcast_intention("high-1", "High thing", Priority::High, ago),
            )
            .unwrap();
        store
            .append_jsonl(
                "intentions/registry.jsonl",
                &broadcast_intention("med-1", "Medium thing", Priority::Medium, ago),
            )
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        let high_pos = out.find("High thing").expect("high missing");
        let med_pos = out.find("Medium thing").expect("medium missing");
        let low_pos = out.find("Low thing").expect("low missing");
        assert!(high_pos < med_pos, "High should precede Medium");
        assert!(med_pos < low_pos, "Medium should precede Low");
    }

    #[test]
    fn session_start_response_skips_expired_and_maxed_intentions() {
        let (_dir, store) = mk_store();
        // Expired
        let mut expired = broadcast_intention(
            "exp-1",
            "Expired broadcast",
            Priority::High,
            chrono::Duration::hours(-1),
        );
        expired.expires = Utc::now() - chrono::Duration::days(1);
        store
            .append_jsonl("intentions/registry.jsonl", &expired)
            .unwrap();

        // Max-fired
        let mut maxed = broadcast_intention(
            "max-1",
            "Already fired out",
            Priority::High,
            chrono::Duration::hours(-1),
        );
        maxed.fire_count = 5;
        maxed.max_fires = 5;
        store
            .append_jsonl("intentions/registry.jsonl", &maxed)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(
            out.is_empty(),
            "Expired and maxed intentions must not surface: {out:?}"
        );
    }

    #[test]
    fn session_start_response_surfaces_introspection_patterns() {
        let (_dir, store) = mk_store();
        let patterns = ReasoningPatterns {
            last_updated: Utc::now(),
            average_depth: 4.0,
            average_breadth: 2.5,
            fixation_rate: 0.1,
            assumption_rate: 0.2,
            overconfidence_rate: 0.15,
            common_assumptions: vec!["file exists".into(), "API is stable".into()],
            strength_patterns: vec!["methodical search".into()],
            weakness_patterns: vec!["premature optimization".into()],
            trend: Trend {
                calibration_improving: true,
                depth_trend: "stable".into(),
                breadth_trend: "stable".into(),
            },
        };
        store
            .write_json("introspection/patterns.json", &patterns)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(out.contains("## Self-awareness"), "missing section: {out}");
        assert!(out.contains("methodical search"), "missing strength: {out}");
        assert!(
            out.contains("premature optimization"),
            "missing weakness: {out}"
        );
        assert!(out.contains("file exists"), "missing assumption: {out}");
    }

    #[test]
    fn session_start_response_combines_all_sections() {
        let (_dir, store) = mk_store();
        // One broadcast intention + a patterns file
        let intention = broadcast_intention(
            "combo-1",
            "Weekly review",
            Priority::Medium,
            chrono::Duration::hours(-1),
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let patterns = ReasoningPatterns {
            last_updated: Utc::now(),
            average_depth: 3.0,
            average_breadth: 2.0,
            fixation_rate: 0.0,
            assumption_rate: 0.0,
            overconfidence_rate: 0.0,
            common_assumptions: vec![],
            strength_patterns: vec!["incremental verification".into()],
            weakness_patterns: vec![],
            trend: Trend {
                calibration_improving: true,
                depth_trend: "stable".into(),
                breadth_trend: "stable".into(),
            },
        };
        store
            .write_json("introspection/patterns.json", &patterns)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(
            out.contains("## Behavioral rules"),
            "missing behavioral rules: {out}"
        );
        assert!(
            out.contains("## Self-awareness"),
            "missing self-awareness: {out}"
        );
        assert!(out.contains("Weekly review"));
        assert!(out.contains("incremental verification"));
    }

    fn votes(store: &Store) -> Vec<serde_json::Value> {
        store
            .read_jsonl("dreams/insight-feedback.jsonl")
            .unwrap_or_default()
    }

    #[test]
    fn a_session_spends_one_fire_per_rule_however_many_starts_arrive() {
        let (_dir, store) = mk_store();
        let rule = broadcast_intention("dw-1", "Rule", Priority::High, chrono::Duration::hours(-1));
        store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        let ids = vec!["dw-1".to_string()];
        record_surfacings(&store, &ids, Some("sess-A"));
        record_surfacings(&store, &ids, Some("sess-A"));
        let reg: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        assert_eq!(reg[0].fire_count, 1, "Claude Code sends SessionStart twice per session");
        record_surfacings(&store, &ids, Some("sess-B"));
        let reg: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        assert_eq!(reg[0].fire_count, 2);
    }

    #[test]
    fn a_correction_votes_only_on_rules_its_words_touch() {
        let (_dir, store) = mk_store();
        for (i, msg) in ["Read the file before claiming what it holds", "Put a word after a file path, never a period"]
            .iter()
            .enumerate()
        {
            let mut rule = broadcast_intention(&format!("dw-{i}"), msg, Priority::High, chrono::Duration::hours(-1));
            rule.action.source = format!("dream-wake:assoc-{i}");
            store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        }
        build_session_start_response_for(&store, None, Some("sess-A"), true);
        let words: Vec<String> = ["slack", "titles", "block", "claiming", "holds"].iter().map(|s| s.to_string()).collect();
        let n = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &words).unwrap();
        assert_eq!(n, 1, "only the rule about claiming what a file holds");
        assert_eq!(votes(&store)[0]["intention_id"], "dw-0");
        let none = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "up", "auto-positive", &[]).unwrap();
        assert_eq!(none, 0, "no words, no relevance, no vote");
    }

    #[test]
    fn a_wake_rule_that_restates_a_standing_rule_is_not_shown_at_session_start() {
        let (_dir, store) = mk_store();
        for (i, msg) in ["Read the file before claiming what it holds", "Put a word after a file path, never a period"]
            .iter()
            .enumerate()
        {
            let mut rule = broadcast_intention(&format!("dw-{i}"), msg, Priority::High, chrono::Duration::hours(-1));
            rule.action.source = format!("dream-wake:assoc-{i}");
            store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        }
        crate::modules::dreaming::TEST_STANDING_RULES
            .with(|r| *r.borrow_mut() = vec!["Read the file before claiming what it holds".to_string()]);
        let (_, shown, _) = build_session_start_response_for(&store, None, Some("sess-A"), true);
        assert_eq!(shown, vec!["dw-1".to_string()], "the restated rule is held back, the other is shown");
    }

    /// Registers `n` wake rules with the given message and shows them to sess-A.
    fn show_rules(store: &Store, n: usize, msg: &str) {
        for i in 0..n {
            let mut rule = broadcast_intention(&format!("dw-{i}"), msg, Priority::High, chrono::Duration::hours(-1));
            rule.action.source = format!("dream-wake:assoc-{i}");
            store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        }
        build_session_start_response_for(store, None, Some("sess-A"), true);
    }

    fn words(w: &[&str]) -> Vec<String> {
        w.iter().map(|s| s.to_string()).collect()
    }

    fn add_context_rule(store: &Store, id: &str, msg: &str, keywords: &[&str]) {
        let mut rule = broadcast_intention(id, msg, Priority::High, chrono::Duration::hours(-1));
        rule.trigger = Trigger::Context {
            keywords: keywords.iter().map(|s| s.to_string()).collect(),
            min_keyword_matches: 2,
        };
        store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
    }

    /// The matcher with its default settings: no priming window, so these
    /// tests see per-session behaviour alone.
    fn rules_for_prompt(store: &Store, sid: Option<&str>, said: &[String]) -> (String, Vec<String>) {
        super::rules_for_prompt(store, sid, said, None, MatchSettings::default())
    }

    #[test]
    fn word_forms_of_a_keyword_count_as_the_same_word() {
        for (a, b) in [("merging", "merge"), ("dashes", "dashe"), ("merged", "merge"), ("reconciling", "reconcile")] {
            assert_eq!(word_root(a), word_root(b), "{a} / {b}");
        }
        assert_ne!(word_root("gate"), word_root("gather"));
    }

    #[test]
    fn a_rare_shared_word_scores_above_a_common_one() {
        let using: std::collections::HashMap<String, usize> =
            [("rare".to_string(), 1), ("common".to_string(), 9)].into_iter().collect();
        let (rare, common) = ("rare".to_string(), "common".to_string());
        let two_rare = match_score([&rare, &rare].into_iter(), &using, 10, 5);
        let two_common = match_score([&common, &common].into_iter(), &using, 10, 5);
        assert!(two_rare > two_common, "{two_rare} vs {two_common}");
        assert!((0.79..0.81).contains(&two_rare), "{two_rare}");
        assert_eq!(match_score(std::iter::empty(), &using, 10, 5), 0.0);
    }

    #[test]
    fn the_same_words_count_for_less_in_a_long_prompt() {
        let using: std::collections::HashMap<String, usize> = [("rare".to_string(), 1)].into_iter().collect();
        let rare = "rare".to_string();
        let focused = match_score([&rare, &rare].into_iter(), &using, 10, 10);
        let pasted = match_score([&rare, &rare].into_iter(), &using, 10, 250);
        assert!(focused > 0.7 && pasted < 0.5, "{focused} vs {pasted}");
    }

    #[test]
    fn a_different_form_of_the_words_still_matches() {
        let (_dir, store) = mk_store();
        add_context_rule(&store, "dw-1", "Reconcile before merging", &["merge", "reconcile"]);
        let (_, ids) = rules_for_prompt(&store, Some("sess-A"), &words(&["merging", "reconciling"]));
        assert_eq!(ids, vec!["dw-1".to_string()]);
    }

    #[test]
    fn a_high_threshold_keeps_a_weak_match_out() {
        let (_dir, store) = mk_store();
        add_context_rule(&store, "dw-1", "Reconcile ledger exports", &["ledger", "export"]);
        let strict = MatchSettings { threshold: 0.99, priming_hours: 0.0 };
        let (_, ids) = super::rules_for_prompt(&store, Some("sess-A"), &words(&["ledger", "exports"]), None, strict);
        assert!(ids.is_empty(), "{ids:?}");
    }

    #[test]
    fn a_rule_just_shown_waits_out_the_priming_window_in_other_sessions() {
        let (_dir, store) = mk_store();
        add_context_rule(&store, "dw-1", "Reconcile ledger exports", &["ledger", "export"]);
        let said = words(&["ledger", "exports"]);
        let primed = MatchSettings { priming_hours: 4.0, ..MatchSettings::default() };
        let (_, first) = super::rules_for_prompt(&store, Some("sess-A"), &said, None, primed);
        assert_eq!(first.len(), 1);
        record_surfacings(&store, &first, Some("sess-A"));
        let (_, other) = super::rules_for_prompt(&store, Some("sess-B"), &said, None, primed);
        assert!(other.is_empty(), "inside the window: {other:?}");

        let mut reg: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        reg[0].last_fired = Some(Utc::now() - chrono::Duration::hours(5));
        std::fs::write(
            store.path("intentions/registry.jsonl"),
            format!("{}\n", serde_json::to_string(&reg[0]).unwrap()),
        )
        .unwrap();
        let (_, later) = super::rules_for_prompt(&store, Some("sess-C"), &said, None, primed);
        assert_eq!(later.len(), 1, "after the window it may return");
    }

    #[test]
    fn behavioural_rules_are_not_spent_on_the_session_briefing() {
        let (_dir, store) = mk_store();
        add_context_rule(&store, "dw-1", "Run the migration dry-run first", &["migration", "dry-run"]);
        let (out, shown, _) = build_session_start_response_for(&store, Some("/Users/me/Code/migration-dry-run"), Some("sess-A"), true);
        assert!(shown.is_empty(), "the briefing's cap drops rules, so none may fire: {out}");
    }

    #[test]
    fn a_prompt_gets_only_the_rules_it_is_about() {
        let (_dir, store) = mk_store();
        add_context_rule(&store, "dw-hit", "Run the migration dry-run first", &["migration", "dry-run"]);
        add_context_rule(&store, "dw-miss", "Name the slack channel in full", &["slack", "channel"]);
        // The live case: "alway" and "user" were stored as keywords, and neither
        // may match the owner saying "always" or "users".
        add_context_rule(&store, "dw-generic", "Distinguish user deferred work", &["alway", "user"]);

        let (text, ids) = rules_for_prompt(&store, Some("sess-A"), &words(&["migrations", "dry-run", "please"]));
        assert_eq!(ids, vec!["dw-hit".to_string()], "{text}");
        assert!(text.contains("Run the migration dry-run first"), "{text}");

        let (_, ids) = rules_for_prompt(&store, Some("sess-A"), &words(&["migration", "please"]));
        assert!(ids.is_empty(), "one topic word is chance: {ids:?}");
        let (_, ids) = rules_for_prompt(&store, Some("sess-A"), &words(&["always", "users"]));
        assert!(ids.is_empty(), "a generic word is no match: {ids:?}");
    }

    #[test]
    fn two_shared_words_are_not_enough_when_the_prompt_asks_for_something_else() {
        let (_dir, store) = mk_store();
        // Real text: this rule arrived with a question on cloud permissions.
        let rule = "Always ask 'can the reader see and understand this without access to my internal state?' before treating \
                    any recorded artifact as communicated";
        add_context_rule(&store, "dw-1", rule, &["access", "internal", "reader"]);
        let said = words(&["access", "internal", "deploy"]);
        let asked = |kinds: &[&str]| {
            super::rules_for_prompt(&store, Some("sess-A"), &said, Some(&words(kinds)), MatchSettings::default()).1
        };
        assert!(asked(&[]).is_empty());
        assert!(asked(&["change", "status"]).is_empty());
        assert_eq!(asked(&["writing"]), ["dw-1"]);
    }

    #[test]
    fn a_session_sees_a_rule_once_and_at_most_two_per_prompt() {
        let (_dir, store) = mk_store();
        for id in ["dw-1", "dw-2", "dw-3"] {
            add_context_rule(&store, id, "Reconcile ledger exports", &["ledger", "export"]);
        }
        let said = words(&["ledger", "exports"]);
        let (_, first) = rules_for_prompt(&store, Some("sess-A"), &said);
        assert_eq!(first.len(), 2, "two places per prompt");
        record_surfacings(&store, &first, Some("sess-A"));
        let (_, second) = rules_for_prompt(&store, Some("sess-A"), &said);
        assert_eq!(second, vec!["dw-3".to_string()], "the ones already shown do not repeat");
        let (_, other) = rules_for_prompt(&store, Some("sess-B"), &said);
        assert_eq!(other.len(), 2, "another session still gets them");
    }

    #[tokio::test]
    async fn a_prompt_rule_spends_a_fire_only_when_it_is_handed_over() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();
        add_context_rule(&store, "dw-1", "Reconcile ledger exports", &["ledger", "export"]);
        let socket_path = dir.path().join("test.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();
        let client_path = socket_path.clone();
        let client = tokio::spawn(async move {
            let mut stream = UnixStream::connect(&client_path).await.unwrap();
            let payload = r#"{"event":"prompt_rules","session_id":"sess-A","cwd":"/Users/me/Code/x","entrypoint":"cli","prompt_words":["ledger","exports"]}"#;
            stream.write_all(payload.as_bytes()).await.unwrap();
            stream.write_all(b"\n").await.unwrap();
            let mut buf = String::new();
            stream.read_to_string(&mut buf).await.unwrap();
            buf
        });
        let (stream, _) = listener.accept().await.unwrap();
        handle_hook_connection(stream, &store, MatchSettings::default()).await.unwrap();
        let reply = client.await.unwrap();
        assert!(reply.contains("Reconcile ledger exports"), "{reply}");
        let fired: Vec<FiredRecord> = store.read_jsonl("intentions/fired.jsonl").unwrap();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].session_id, "sess-A");
    }

    #[test]
    fn a_brief_older_than_fourteen_days_is_not_injected() {
        let (_dir, store) = mk_store();
        let cwd = "/Users/me/Code/aged";
        let id = crate::modules::project_briefs::ProjectBriefsModule::encode_cwd(cwd);
        let path = store.path(&format!("dreams/project-briefs/{id}.md"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "## What this project is about\nA stale brief.").unwrap();
        let set_age = |days: u64| {
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400)).unwrap();
        };
        set_age(125);
        let (out, _, _) = build_session_start_response_for(&store, Some(cwd), None, false);
        assert!(!out.contains("stale brief"), "the 1 May brief was 125 days old: {out}");
        set_age(3);
        let (out, _, _) = build_session_start_response_for(&store, Some(cwd), None, false);
        assert!(out.contains("stale brief"), "{out}");
    }

    #[test]
    fn a_task_notification_prompt_never_votes() {
        let (_dir, store) = mk_store();
        show_rules(&store, 2, "Read the file before claiming what it holds");
        // Words of the 27 Oct burst: a sub-agent's notification quoting "try again".
        let w = words(&["task-notification", "claiming", "holds", "again"]);
        let n = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &w).unwrap();
        assert_eq!(n, 0, "machine input is not the owner correcting");
    }

    #[test]
    fn one_shared_word_or_only_stop_words_is_not_relevance() {
        let (_dir, store) = mk_store();
        show_rules(&store, 2, "Reconcile ledger exports against the quarterly totals");
        let one = words(&["ledger"]);
        assert_eq!(vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &one).unwrap(), 0);
        let filler = words(&["that", "what", "check", "against"]);
        assert_eq!(vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &filler).unwrap(), 0);
        let two = words(&["ledger", "exports"]);
        assert_eq!(vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &two).unwrap(), 2);
    }

    #[test]
    fn one_correction_casts_at_most_three_votes() {
        let (_dir, store) = mk_store();
        show_rules(&store, 9, "Rule about quality");
        let w = words(&["rule", "quality"]);
        let n = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &w).unwrap();
        assert_eq!(n, 3, "35 down-votes in a day came from uncapped bursts");
    }

    #[test]
    fn votes_land_on_exactly_what_the_session_was_shown() {
        let (_dir, store) = mk_store();
        for i in 1..=3 {
            let mut rule = broadcast_intention(
                &format!("dw-{i}"),
                "Rule about quality",
                Priority::High,
                chrono::Duration::hours(-1),
            );
            rule.action.source = format!("dream-wake:assoc-{i}");
            store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        }

        // Session A sees the three rules; session B starts later and sees them too.
        build_session_start_response_for(&store, None, Some("sess-A"), true);
        build_session_start_response_for(&store, None, Some("sess-B"), true);

        // The correcting prompt's words touch all three rules ("Rule", "quality").
        let rule_words = vec!["rule".to_string(), "quality".to_string()];
        // "no that's wrong" in A: exactly A's three, nothing for B.
        let n = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &rule_words).unwrap();
        assert_eq!(n, 3);
        let v = votes(&store);
        assert_eq!(v.len(), 3);
        assert!(v.iter().all(|r| r["sid"] == "sess-A" && r["rating"] == "down"));

        // Saying it again is not a second vote.
        let n = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &rule_words).unwrap();
        assert_eq!(n, 0);

        // "perfect, that works": up-votes the same three.
        let n = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "up", "auto-positive", &rule_words).unwrap();
        assert_eq!(n, 3);
        assert_eq!(votes(&store).iter().filter(|r| r["rating"] == "up").count(), 3);

        // A headless session and a session with no id vote on nothing.
        assert_eq!(vote_on_surfaced_intentions(&store, Some("sess-B"), Some("sdk-cli"), "down", "auto-correction", &rule_words).unwrap(), 0);
        assert_eq!(vote_on_surfaced_intentions(&store, None, Some("cli"), "down", "auto-correction", &rule_words).unwrap(), 0);
        assert_eq!(votes(&store).len(), 6);
    }

    /// Send one payload through the real hook handler and return the reply.
    async fn handler_reply(store: &Store, dir: &std::path::Path, payload: &str) -> String {
        let socket_path = dir.join(format!("h{}.sock", rand_suffix()));
        let listener = UnixListener::bind(&socket_path).unwrap();
        let p = payload.to_string();
        let client_path = socket_path.clone();
        let client = tokio::spawn(async move {
            let mut stream = UnixStream::connect(&client_path).await.unwrap();
            stream.write_all(p.as_bytes()).await.unwrap();
            stream.write_all(b"\n").await.unwrap();
            let mut buf = Vec::new();
            let _ = stream.read_to_end(&mut buf).await;
            String::from_utf8_lossy(&buf).into_owned()
        });
        let (stream, _) = listener.accept().await.unwrap();
        handle_hook_connection(stream, store, MatchSettings::default()).await.unwrap();
        client.await.unwrap()
    }

    fn rand_suffix() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        N.fetch_add(1, Ordering::SeqCst)
    }

    #[tokio::test]
    async fn a_headless_session_start_gets_no_briefing_and_spends_no_fire() {
        let (dir, store) = mk_store();
        let rule = broadcast_intention("dw-1", "Rule", Priority::High, chrono::Duration::hours(-1));
        store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        let reply = handler_reply(
            &store,
            dir.path(),
            r#"{"event":"session_start","ts":1,"cwd":"/Users/me/Code/x","session_id":"h1","entrypoint":"sdk-cli"}"#,
        )
        .await;
        assert!(reply.is_empty(), "headless got a briefing: {reply}");
        let fired: Vec<FiredRecord> = store.read_jsonl("intentions/fired.jsonl").unwrap_or_default();
        assert!(fired.is_empty());
    }

    #[tokio::test]
    async fn an_interactive_start_is_briefed_and_its_fires_are_recorded_after_delivery() {
        let (dir, store) = mk_store();
        let rule = broadcast_intention("dw-1", "Rule", Priority::High, chrono::Duration::hours(-1));
        store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        let reply = handler_reply(
            &store,
            dir.path(),
            r#"{"event":"session_start","ts":1,"cwd":"/Users/me/Code/x","session_id":"i1","entrypoint":"cli"}"#,
        )
        .await;
        assert!(reply.contains("Behavioral rules"), "no rules in: {reply}");
        let fired: Vec<FiredRecord> = store.read_jsonl("intentions/fired.jsonl").unwrap();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].session_id, "i1");
        let reg: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        assert_eq!(reg[0].fire_count, 1);
    }

    const CORRECTION: &str = r#"{"event":"user_signal","ts":1,"uppercase_words":0,"swear_count":0,"correction":true,"positive":PRAISED,"frustration_score":0.5,"session_id":"i1","entrypoint":"cli","prompt_words":["ledger","exports","reconcile"]}"#;

    #[tokio::test]
    async fn a_correction_is_logged_for_the_dreams_and_votes_unless_it_also_praises() {
        let (dir, store) = mk_store();
        let mut rule = broadcast_intention("dw-1", "Reconcile ledger exports", Priority::High, chrono::Duration::hours(-1));
        rule.action.source = "dream-wake:assoc-1".into();
        store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        record_surfacings(&store, &["dw-1".to_string()], Some("i1"));

        handler_reply(&store, dir.path(), &CORRECTION.replace("PRAISED", "true")).await;
        assert_eq!(votes(&store).len(), 0, "a prompt that corrects and praises says nothing clear");
        handler_reply(&store, dir.path(), &CORRECTION.replace("PRAISED", "false")).await;
        assert_eq!(votes(&store).len(), 1);
        let logged: Vec<HookEventRecord> = store.read_jsonl(SIGNALS_LOG).unwrap_or_default();
        assert_eq!(logged.len(), 2, "both reach the log the dreams read");
    }

    #[tokio::test]
    async fn a_headless_prompt_gets_no_rules() {
        let (dir, store) = mk_store();
        add_context_rule(&store, "dw-1", "Reconcile ledger exports", &["ledger", "export"]);
        let ask = |entrypoint: &str| {
            format!(r#"{{"event":"prompt_rules","session_id":"{entrypoint}","cwd":"/Users/me/Code/x","entrypoint":"{entrypoint}","prompt_words":["ledger","exports"]}}"#)
        };
        assert!(handler_reply(&store, dir.path(), &ask("sdk-cli")).await.is_empty());
        assert!(handler_reply(&store, dir.path(), &ask("cli")).await.contains("Reconcile"));
    }

    #[tokio::test]
    async fn a_briefing_nobody_received_spends_no_fire() {
        let (dir, store) = mk_store();
        let rule = broadcast_intention("dw-1", "Rule", Priority::High, chrono::Duration::hours(-1));
        store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        let socket_path = dir.path().join("gone.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();
        let mut client = UnixStream::connect(&socket_path).await.unwrap();
        client
            .write_all(b"{\"event\":\"session_start\",\"ts\":1,\"cwd\":\"/Users/me/Code/x\",\"session_id\":\"i1\",\"entrypoint\":\"cli\"}\n")
            .await
            .unwrap();
        drop(client);
        let (stream, _) = listener.accept().await.unwrap();
        handle_hook_connection(stream, &store, MatchSettings::default()).await.unwrap();
        let fired: Vec<FiredRecord> = store.read_jsonl("intentions/fired.jsonl").unwrap_or_default();
        assert!(fired.is_empty(), "the session had hung up before the briefing was written");
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_never_finishes_its_line_is_dropped() {
        let (dir, store) = mk_store();
        let socket_path = dir.path().join("slow.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();
        let mut client = UnixStream::connect(&socket_path).await.unwrap();
        client.write_all(b"{\"event\":").await.unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let handled = handle_hook_connection(stream, &store, MatchSettings::default());
        tokio::time::timeout(Duration::from_secs(60), handled).await.expect("still waiting after a minute").unwrap();
    }

    #[test]
    fn an_expired_rule_is_not_matched_and_the_higher_priority_wins_a_tie() {
        let (_dir, store) = mk_store();
        for (id, priority, days) in [("low", Priority::Low, 7), ("old", Priority::High, -1), ("medium", Priority::Medium, 7), ("high", Priority::High, 7)] {
            let mut rule = broadcast_intention(id, "Reconcile ledger exports", priority, chrono::Duration::hours(-1));
            rule.trigger = Trigger::Context { keywords: words(&["ledger", "export"]), min_keyword_matches: 2 };
            rule.expires = Utc::now() + chrono::Duration::days(days);
            store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        }
        let lenient = MatchSettings { threshold: 0.0, priming_hours: 0.0 };
        let (_, ids) = super::rules_for_prompt(&store, Some("s"), &words(&["ledger", "exports"]), None, lenient);
        assert_eq!(ids, vec!["high", "medium"]);
    }

    #[test]
    fn session_start_response_returns_surfaced_intention_ids() {
        let (_dir, store) = mk_store();
        let ago = chrono::Duration::hours(-1);
        store
            .append_jsonl(
                "intentions/registry.jsonl",
                &broadcast_intention("surf-a", "Rule A", Priority::High, ago),
            )
            .unwrap();
        store
            .append_jsonl(
                "intentions/registry.jsonl",
                &broadcast_intention("surf-b", "Rule B", Priority::Low, ago),
            )
            .unwrap();

        let (out, ids, has_intro) = build_session_start_response(&store, None);
        assert!(!out.is_empty());
        assert_eq!(ids.len(), 2, "expected 2 surfaced IDs, got: {ids:?}");
        assert!(ids.contains(&"surf-a".to_string()));
        assert!(ids.contains(&"surf-b".to_string()));
        assert!(!has_intro, "no introspection patterns → false");
    }

    #[test]
    fn session_start_response_flags_introspection() {
        let (_dir, store) = mk_store();
        let patterns = ReasoningPatterns {
            last_updated: Utc::now(),
            average_depth: 3.0,
            average_breadth: 2.0,
            fixation_rate: 0.0,
            assumption_rate: 0.0,
            overconfidence_rate: 0.0,
            common_assumptions: vec!["X".into()],
            strength_patterns: vec![],
            weakness_patterns: vec![],
            trend: Trend {
                calibration_improving: true,
                depth_trend: "stable".into(),
                breadth_trend: "stable".into(),
            },
        };
        store
            .write_json("introspection/patterns.json", &patterns)
            .unwrap();

        let (_out, ids, has_intro) = build_session_start_response(&store, None);
        assert!(ids.is_empty(), "no intentions → empty ids");
        assert!(has_intro, "introspection patterns present → true");
    }

    #[test]
    fn session_start_response_empty_patterns_contribute_nothing() {
        let (_dir, store) = mk_store();
        // Patterns file exists but every surfaceable field is empty
        let patterns = ReasoningPatterns {
            last_updated: Utc::now(),
            average_depth: 3.0,
            average_breadth: 2.0,
            fixation_rate: 0.0,
            assumption_rate: 0.0,
            overconfidence_rate: 0.0,
            common_assumptions: vec![],
            strength_patterns: vec![],
            weakness_patterns: vec![],
            trend: Trend {
                calibration_improving: true,
                depth_trend: "stable".into(),
                breadth_trend: "stable".into(),
            },
        };
        store
            .write_json("introspection/patterns.json", &patterns)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(
            out.is_empty(),
            "Patterns with no surfaceable content should not produce a section: {out:?}"
        );
    }
}
