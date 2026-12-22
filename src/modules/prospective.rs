//! Prospective Memory — condition-action intentions for future sessions.
//!
//! Maintains a registry of things Claude should remember to do or mention
//! when certain conditions are met (event-based, time-based, context-based).

use crate::api::ClaudeClient;
use crate::config::Config;
use crate::modules::Module;
use crate::store::Store;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tracing::info;

/// An intention — something to remember for the future.
#[derive(Debug, Serialize, Deserialize)]
pub struct Intention {
    pub id: String,
    pub trigger: Trigger,
    pub action: Action,
    pub created: DateTime<Utc>,
    pub expires: DateTime<Utc>,
    pub fire_count: u64,
    pub max_fires: u64,
    pub last_fired: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Trigger {
    Event {
        condition: String,
        keywords: Vec<String>,
        file_patterns: Vec<String>,
    },
    Time {
        after: DateTime<Utc>,
        keywords: Vec<String>,
    },
    Context {
        keywords: Vec<String>,
        min_keyword_matches: usize,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Action {
    pub message: String,
    pub priority: Priority,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Priority {
    Low,
    Medium,
    High,
}

/// Record of a fired intention.
#[derive(Debug, Serialize, Deserialize)]
pub struct FiredRecord {
    pub intention_id: String,
    pub fired_at: DateTime<Utc>,
    pub session_id: String,
    pub was_relevant: Option<bool>,
}

/// Which live intentions to drop so at most `cap` remain. One that repeats
/// another live rule goes before any that says something on its own. Within
/// each group the lowest priority goes first, then the one that lapses
/// soonest, which is the one dreaming has gone longest without repeating. An
/// intention that has expired or spent its fires is not live and does not count.
fn over_cap_ids(
    registry: &[Intention],
    cap: usize,
    now: DateTime<Utc>,
    repeats: impl Fn(&Intention, &Intention) -> bool,
) -> std::collections::HashSet<String> {
    let mut live: Vec<&Intention> = registry
        .iter()
        .filter(|i| i.expires > now && i.fire_count < i.max_fires)
        .collect();
    let excess = live.len().saturating_sub(cap);
    live.sort_by_key(|i| {
        let rank = match i.action.priority {
            Priority::Low => 0,
            Priority::Medium => 1,
            Priority::High => 2,
        };
        (rank, i.expires)
    });
    let mut dropped = std::collections::HashSet::new();
    for _ in 0..excess {
        let repeat = live.iter().position(|i| live.iter().any(|other| other.id != i.id && repeats(i, other)));
        dropped.insert(live.remove(repeat.unwrap_or(0)).id.clone());
    }
    dropped
}

pub struct ProspectiveModule<'a> {
    config: &'a Config,
    store: &'a Store,
}

impl<'a> ProspectiveModule<'a> {
    pub fn new(config: &'a Config, store: &'a Store) -> Self {
        Self { config, store }
    }

    /// Match incoming session context against active intentions.
    /// Filters by expiry, max-fires, and trigger type (Event, Time, Context).
    /// Returns matching Intention objects for the daemon to fire.
    ///
    /// Wire into the SessionStart handler to check if any intentions match
    /// the session's initial context:
    ///   `let matched = module.match_intentions(user_msg, Some(project_dir))?;`
    ///   Then call `record_fired()` for each match and include the intention
    ///   payload in the session response.
    #[allow(dead_code)] // Used in tests; will be wired to SessionStart hook
    pub fn match_intentions(
        &self,
        message: &str,
        _project_dir: Option<&str>,
    ) -> Result<Vec<Intention>> {
        let now = Utc::now();
        let registry: Vec<Intention> = self
            .store
            .read_jsonl("intentions/registry.jsonl")
            .unwrap_or_default();
        let matched: Vec<Intention> = registry
            .into_iter()
            .filter(|intent| {
                if intent.expires < now {
                    return false;
                }
                if intent.fire_count >= intent.max_fires {
                    return false;
                }
                match &intent.trigger {
                    Trigger::Event {
                        keywords,
                        file_patterns: _,
                        ..
                    } => {
                        let msg_lower = message.to_lowercase();
                        keywords
                            .iter()
                            .any(|k| msg_lower.contains(&k.to_lowercase()))
                    }
                    Trigger::Time { after, keywords } => {
                        if now < *after {
                            return false;
                        }
                        keywords.is_empty()
                            || keywords
                                .iter()
                                .any(|k| message.to_lowercase().contains(&k.to_lowercase()))
                    }
                    Trigger::Context {
                        keywords,
                        min_keyword_matches,
                    } => {
                        let msg_lower = message.to_lowercase();
                        let matches = keywords
                            .iter()
                            .filter(|k| msg_lower.contains(&k.to_lowercase()))
                            .count();
                        matches >= *min_keyword_matches
                    }
                }
            })
            .collect();
        Ok(matched)
    }

    /// Remove expired and max-fired intentions from the registry.
    pub fn cleanup_expired(&self) -> Result<()> {
        let now = Utc::now();
        let registry: Vec<Intention> = self
            .store
            .read_jsonl("intentions/registry.jsonl")
            .unwrap_or_default();

        let (active, expired): (Vec<_>, Vec<_>) = registry
            .into_iter()
            .partition(|intent| intent.expires > now && intent.fire_count < intent.max_fires);

        if !expired.is_empty() {
            info!("Cleaning up {} expired intentions", expired.len());

            // Archive expired
            for intent in &expired {
                self.store
                    .append_jsonl("intentions/expired.jsonl", intent)?;
            }

            self.rewrite_registry(&active)?;
        }

        Ok(())
    }

    /// Replace the registry file in one step, so a reader never sees half of it.
    fn rewrite_registry(&self, intentions: &[Intention]) -> Result<()> {
        let path = self.store.path("intentions/registry.jsonl");
        let tmp_path = path.with_extension("tmp");
        let mut file = std::fs::File::create(&tmp_path)?;
        for intent in intentions {
            let line = serde_json::to_string(intent)?;
            use std::io::Write;
            writeln!(file, "{line}")?;
        }
        std::fs::rename(tmp_path, path)?;
        Ok(())
    }

    /// Give the rules dreaming has just proposed again a fresh term. `origins`
    /// names them as `rule_origin` does.
    pub fn renew(&self, origins: &std::collections::HashSet<&str>, expires: DateTime<Utc>) -> Result<()> {
        let mut registry: Vec<Intention> = self
            .store
            .read_jsonl("intentions/registry.jsonl")
            .unwrap_or_default();
        let mut renewed = false;
        for i in registry.iter_mut() {
            if i.expires < expires && origins.contains(crate::modules::dreaming::rule_origin(i)) {
                i.expires = expires;
                renewed = true;
            }
        }
        if renewed {
            self.rewrite_registry(&registry)?;
        }
        Ok(())
    }

    /// Hold the registry to its configured size, moving what no longer fits
    /// into the archive. Returns how many were moved.
    pub fn enforce_active_cap(&self) -> Result<usize> {
        let registry: Vec<Intention> = self
            .store
            .read_jsonl("intentions/registry.jsonl")
            .unwrap_or_default();
        let cap = self.config.modules.prospective.max_active_intentions as usize;
        if registry.len() <= cap {
            return Ok(0);
        }
        let topics: std::collections::HashMap<&str, _> = registry
            .iter()
            .map(|i| (i.id.as_str(), crate::modules::dreaming::topic_roots(&i.action.message)))
            .collect();
        let scale = crate::modules::dreaming::TopicScale::new(
            &crate::modules::dreaming::standing_rules(),
            registry.iter().map(|i| i.action.message.as_str()),
        );
        let over = over_cap_ids(&registry, cap, Utc::now(), |a, b| {
            scale.same_topic(&topics[a.id.as_str()], &topics[b.id.as_str()])
        });
        if over.is_empty() {
            return Ok(0);
        }
        let (dropped, kept): (Vec<_>, Vec<_>) = registry.into_iter().partition(|i| over.contains(&i.id));
        for intent in &dropped {
            self.store.append_jsonl("intentions/expired.jsonl", intent)?;
        }
        self.rewrite_registry(&kept)?;
        info!("Moved {} intention(s) over the cap of {cap} to the archive", dropped.len());
        Ok(dropped.len())
    }

    /// D8 — auto-promote high-confidence, actionable, already-promoted
    /// associations into Context-triggered intentions. Idempotent via
    /// `Association.auto_intention_id`; re-running does not duplicate.
    ///
    /// Returns (n_created, n_skipped). Caller is responsible for
    /// persisting the mutated associations vector back to disk.
    pub fn auto_promote_associations(
        &self,
        associations: &mut [crate::modules::dreaming::Association],
        patterns: &[crate::modules::dreaming::ExtractedPattern],
        min_confidence: f64,
        dry_run: bool,
    ) -> Result<(usize, usize)> {
        use chrono::Duration as ChronoDuration;
        let now = Utc::now();
        // Pattern lookup so we can pull keywords from linked patterns.
        let pat_by_id: std::collections::HashMap<
            &str,
            &crate::modules::dreaming::ExtractedPattern,
        > = patterns.iter().map(|p| (p.id.as_str(), p)).collect();

        let mut created = 0usize;
        let mut skipped = 0usize;
        let mut new_intentions: Vec<Intention> = Vec::new();

        for a in associations.iter_mut() {
            // Eligibility: actionable, promoted, not dismissed, has a
            // suggested rule, above threshold, not already auto-promoted.
            let eligible = a.actionable
                && a.promoted
                && !a.dismissed
                && a.suggested_rule.is_some()
                && a.confidence >= min_confidence
                && a.auto_intention_id.is_none();
            if !eligible {
                skipped += 1;
                continue;
            }

            // Keyword extraction: combine the linked patterns' text into
            // a stop-word-stripped, deduped, lowercase keyword set. Cap
            // at 8 keywords so the trigger isn't over-specific.
            let mut keywords: Vec<String> = Vec::new();
            let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
            const STOP: &[&str] = &[
                "the", "a", "an", "is", "of", "to", "in", "on", "for", "and", "or", "but", "with",
                "that", "this", "these", "those", "be", "been", "are", "was", "were", "by", "at",
                "as", "it", "its", "from", "into", "when", "while", "then",
            ];
            for pid in &a.patterns_linked {
                let Some(p) = pat_by_id.get(pid.as_str()) else {
                    continue;
                };
                for w in p.pattern.split(|c: char| !c.is_alphanumeric()) {
                    let lw = w.to_lowercase();
                    if lw.len() < 3 || STOP.contains(&lw.as_str()) {
                        continue;
                    }
                    if seen.insert(lw.clone()) {
                        keywords.push(lw);
                        if keywords.len() >= 8 {
                            break;
                        }
                    }
                }
                if keywords.len() >= 8 {
                    break;
                }
            }
            if keywords.is_empty() {
                skipped += 1;
                continue;
            }

            let intention_id = uuid::Uuid::new_v4().to_string();
            let intention = Intention {
                id: intention_id.clone(),
                trigger: Trigger::Context {
                    keywords,
                    min_keyword_matches: 2,
                },
                action: Action {
                    message: a.suggested_rule.clone().unwrap_or_default(),
                    priority: Priority::Medium,
                    source: format!("D8 auto-promote from association {}", a.id),
                },
                created: now,
                expires: now + ChronoDuration::days(90),
                fire_count: 0,
                max_fires: 12,
                last_fired: None,
            };
            new_intentions.push(intention);
            a.auto_intention_id = Some(intention_id);
            created += 1;
        }

        if !dry_run && !new_intentions.is_empty() {
            for i in &new_intentions {
                self.store.append_jsonl("intentions/registry.jsonl", i)?;
            }
            info!(created, "D8 auto-promoted associations to intentions");
            self.enforce_active_cap()?;
        }
        Ok((created, skipped))
    }
}

impl<'a> Module for ProspectiveModule<'a> {
    fn should_run(&self) -> Result<bool> {
        // Prospective module runs at session start (matching) and during
        // cleanup, not as a full analysis cycle
        Ok(false)
    }

    async fn run(&self, _client: &ClaudeClient, _budget: u64) -> Result<u64> {
        // Prospective module doesn't use API tokens
        self.cleanup_expired()?;
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn make_intention(
        id: &str,
        trigger: Trigger,
        expires_in_days: i64,
        fire_count: u64,
        max_fires: u64,
    ) -> Intention {
        Intention {
            id: id.into(),
            trigger,
            action: Action {
                message: format!("Action for {id}"),
                priority: Priority::Medium,
                source: "test".into(),
            },
            created: Utc::now() - Duration::days(1),
            expires: Utc::now() + Duration::days(expires_in_days),
            fire_count,
            max_fires,
            last_fired: None,
        }
    }

    // ── match_intentions: trigger matching ────────────────────
    // Prospective memory fires when the session context matches
    // stored intentions. Wrong matching = important reminders lost
    // or irrelevant reminders annoying the user.

    #[test]
    fn match_event_trigger_by_keyword() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let intention = make_intention(
            "int-1",
            Trigger::Event {
                condition: "keyword match".into(),
                keywords: vec!["migration".into(), "database".into()],
                file_patterns: vec![],
            },
            30,
            0,
            3,
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let config = Config::default();
        let module = ProspectiveModule::new(&config, &store);

        let matched = module
            .match_intentions("Running the database migration", None)
            .unwrap();
        assert_eq!(matched.len(), 1, "Should match on keyword 'database'");
    }

    #[test]
    fn match_event_trigger_case_insensitive() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let intention = make_intention(
            "int-2",
            Trigger::Event {
                condition: "keyword match".into(),
                keywords: vec!["DEPLOY".into()],
                file_patterns: vec![],
            },
            30,
            0,
            3,
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let config = Config::default();
        let module = ProspectiveModule::new(&config, &store);

        let matched = module
            .match_intentions("Starting deploy to production", None)
            .unwrap();
        assert_eq!(
            matched.len(),
            1,
            "Keyword matching should be case-insensitive"
        );
    }

    #[test]
    fn match_skips_expired_intentions() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let intention = make_intention(
            "int-3",
            Trigger::Event {
                condition: "keyword match".into(),
                keywords: vec!["test".into()],
                file_patterns: vec![],
            },
            -1, // expired yesterday
            0,
            3,
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let config = Config::default();
        let module = ProspectiveModule::new(&config, &store);

        let matched = module.match_intentions("test message", None).unwrap();
        assert_eq!(matched.len(), 0, "Expired intentions should never match");
    }

    #[test]
    fn match_skips_maxed_out_intentions() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let intention = make_intention(
            "int-4",
            Trigger::Event {
                condition: "keyword match".into(),
                keywords: vec!["test".into()],
                file_patterns: vec![],
            },
            30,
            3,
            3, // fire_count == max_fires
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let config = Config::default();
        let module = ProspectiveModule::new(&config, &store);

        let matched = module.match_intentions("test message", None).unwrap();
        assert_eq!(
            matched.len(),
            0,
            "Maxed-out intentions should not fire again"
        );
    }

    #[test]
    fn match_time_trigger_respects_after_gate() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        // Intention with time gate in the future
        let intention = make_intention(
            "int-5",
            Trigger::Time {
                after: Utc::now() + Duration::hours(2), // 2 hours from now
                keywords: vec![],
            },
            30,
            0,
            1,
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let config = Config::default();
        let module = ProspectiveModule::new(&config, &store);

        let matched = module.match_intentions("anything", None).unwrap();
        assert_eq!(
            matched.len(),
            0,
            "Time trigger should not fire before 'after' gate"
        );
    }

    #[test]
    fn match_time_trigger_fires_after_gate() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let intention = make_intention(
            "int-6",
            Trigger::Time {
                after: Utc::now() - Duration::hours(1), // 1 hour ago
                keywords: vec![],                       // empty = match any message
            },
            30,
            0,
            1,
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let config = Config::default();
        let module = ProspectiveModule::new(&config, &store);

        let matched = module.match_intentions("anything", None).unwrap();
        assert_eq!(
            matched.len(),
            1,
            "Time trigger should fire after gate with empty keywords"
        );
    }

    #[test]
    fn match_context_trigger_threshold() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let intention = make_intention(
            "int-7",
            Trigger::Context {
                keywords: vec!["auth".into(), "login".into(), "session".into()],
                min_keyword_matches: 2,
            },
            30,
            0,
            3,
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let config = Config::default();
        let module = ProspectiveModule::new(&config, &store);

        // Only 1 match — below threshold
        let matched = module.match_intentions("fix the auth bug", None).unwrap();
        assert_eq!(
            matched.len(),
            0,
            "Should NOT match with only 1 of 2 required keywords"
        );

        // 2 matches — meets threshold
        let matched = module
            .match_intentions("fix the auth login flow", None)
            .unwrap();
        assert_eq!(
            matched.len(),
            1,
            "Should match with 2 of 2 required keywords"
        );
    }

    #[test]
    fn match_empty_registry_returns_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();
        // Don't write any intentions

        let config = Config::default();
        let module = ProspectiveModule::new(&config, &store);

        let matched = module.match_intentions("anything", None).unwrap();
        assert!(matched.is_empty());
    }

    // ── cleanup_expired ────────────────────────────────���──────
    // Prevents unbounded growth of the intention registry.
    // Must: archive expired, rewrite active, preserve ordering.

    #[test]
    fn cleanup_archives_expired_and_keeps_active() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        // One active, one expired
        let active = make_intention(
            "active-1",
            Trigger::Event {
                condition: "kw".into(),
                keywords: vec!["test".into()],
                file_patterns: vec![],
            },
            30,
            0,
            3,
        );
        let expired = make_intention(
            "expired-1",
            Trigger::Event {
                condition: "kw".into(),
                keywords: vec!["old".into()],
                file_patterns: vec![],
            },
            -5, // expired 5 days ago
            0,
            3,
        );
        store
            .append_jsonl("intentions/registry.jsonl", &active)
            .unwrap();
        store
            .append_jsonl("intentions/registry.jsonl", &expired)
            .unwrap();

        let config = Config::default();
        let module = ProspectiveModule::new(&config, &store);
        module.cleanup_expired().unwrap();

        // Registry should only have the active one
        let remaining: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "active-1");

        // Expired one should be archived
        let archived: Vec<Intention> = store.read_jsonl("intentions/expired.jsonl").unwrap();
        assert_eq!(archived.len(), 1);
        assert_eq!(archived[0].id, "expired-1");
    }

    fn context_intention(id: &str, priority: Priority, age_days: i64) -> Intention {
        let mut i = make_intention(
            id,
            Trigger::Context { keywords: vec!["a".into(), "b".into()], min_keyword_matches: 2 },
            30,
            0,
            3,
        );
        i.action.priority = priority;
        i.created = Utc::now() - chrono::Duration::days(age_days);
        i.expires = i.created + chrono::Duration::days(30);
        i
    }

    #[test]
    fn over_the_cap_the_lowest_priority_and_oldest_go_first() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();
        for i in [
            context_intention("high-old", Priority::High, 20),
            context_intention("medium-old", Priority::Medium, 10),
            context_intention("medium-new", Priority::Medium, 1),
            context_intention("low-new", Priority::Low, 1),
        ] {
            store.append_jsonl("intentions/registry.jsonl", &i).unwrap();
        }
        let mut config = Config::default();
        config.modules.prospective.max_active_intentions = 2;
        let moved = ProspectiveModule::new(&config, &store).enforce_active_cap().unwrap();
        assert_eq!(moved, 2);

        let kept: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        let kept: Vec<&str> = kept.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(kept, vec!["high-old", "medium-new"]);
        let archived: Vec<Intention> = store.read_jsonl("intentions/expired.jsonl").unwrap();
        assert_eq!(archived.len(), 2);
    }

    #[test]
    fn over_the_cap_a_repeated_rule_goes_before_an_older_one_nothing_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();
        for (id, age, message) in [
            ("sources", 20, "Always read primary sources before acting on any structural claim"),
            ("consumers-old", 10, "Always audit all consumers of a shared component before modifying it"),
            ("consumers-new", 1, "Audit every consumer of a shared component or surface before modifying it"),
        ] {
            let mut i = context_intention(id, Priority::Medium, age);
            i.action.message = message.into();
            store.append_jsonl("intentions/registry.jsonl", &i).unwrap();
        }
        let mut config = Config::default();
        config.modules.prospective.max_active_intentions = 2;
        ProspectiveModule::new(&config, &store).enforce_active_cap().unwrap();
        let kept: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        let kept: Vec<&str> = kept.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(kept, ["sources", "consumers-new"]);
    }

    #[test]
    fn spent_intentions_do_not_count_against_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();
        let mut spent = context_intention("spent", Priority::Low, 5);
        spent.fire_count = spent.max_fires;
        store.append_jsonl("intentions/registry.jsonl", &spent).unwrap();
        store.append_jsonl("intentions/registry.jsonl", &context_intention("live", Priority::Low, 1)).unwrap();
        let mut config = Config::default();
        config.modules.prospective.max_active_intentions = 1;
        assert_eq!(ProspectiveModule::new(&config, &store).enforce_active_cap().unwrap(), 0);
    }

    #[test]
    fn cleanup_noop_when_nothing_expired() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let active = make_intention(
            "active-2",
            Trigger::Event {
                condition: "kw".into(),
                keywords: vec!["test".into()],
                file_patterns: vec![],
            },
            30,
            0,
            3,
        );
        store
            .append_jsonl("intentions/registry.jsonl", &active)
            .unwrap();

        let config = Config::default();
        let module = ProspectiveModule::new(&config, &store);
        module.cleanup_expired().unwrap();

        let remaining: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "active-2");

        // No expired archive should be created
        assert!(!store.exists("intentions/expired.jsonl"));
    }

    // ── Serde round-trips ──────────────────���──────────────────

    #[test]
    fn intention_event_trigger_serde() {
        let intention = make_intention(
            "serde-1",
            Trigger::Event {
                condition: "keyword match".into(),
                keywords: vec!["deploy".into()],
                file_patterns: vec!["*.rs".into()],
            },
            30,
            0,
            5,
        );
        let json = serde_json::to_string(&intention).unwrap();
        let parsed: Intention = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&parsed).unwrap(), json);
    }

    #[test]
    fn intention_time_trigger_serde() {
        let intention = make_intention(
            "serde-2",
            Trigger::Time {
                after: Utc::now(),
                keywords: vec!["reminder".into()],
            },
            7,
            0,
            1,
        );
        let json = serde_json::to_string(&intention).unwrap();
        let parsed: Intention = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&parsed).unwrap(), json);
    }

    #[test]
    fn intention_context_trigger_serde() {
        let intention = make_intention(
            "serde-3",
            Trigger::Context {
                keywords: vec!["auth".into(), "jwt".into()],
                min_keyword_matches: 2,
            },
            14,
            1,
            3,
        );
        let json = serde_json::to_string(&intention).unwrap();
        let parsed: Intention = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&parsed).unwrap(), json);
    }

    #[test]
    fn priority_variants_serde() {
        for priority in [Priority::Low, Priority::Medium, Priority::High] {
            let json = serde_json::to_string(&priority).unwrap();
            let parsed: Priority = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, priority);
        }
    }

    #[test]
    fn fired_record_serde() {
        let record = FiredRecord {
            intention_id: "int-1".into(),
            fired_at: Utc::now(),
            session_id: "sess-001".into(),
            was_relevant: Some(true),
        };
        let json = serde_json::to_string(&record).unwrap();
        let parsed: FiredRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&parsed).unwrap(), json);
    }
}
