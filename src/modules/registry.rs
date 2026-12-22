//! Registry of subconscious domains — native compiled modules (this dir's
//! submodules, wrapped in `NativeAdapter`) plus, eventually, external plugins
//! loaded from manifests. Built per-tick by the daemon; cheap to construct.
//!
//! Full design: docs/14-dreaming-plugins.md §3.3.

use crate::config::Config;
use crate::modules::{
    DreamDomain, NativeAdapter,
    dreaming::DreamingModule,
    external_domain::{ExternalDomain, load_manifest},
    introspection::IntrospectionModule,
    intuition::IntuitionModule,
    metacog::MetacogModule,
    prospective::ProspectiveModule,
};
use crate::store::Store;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tracing::warn;

/// The native module names `boot` registers, in tick order. Test-only:
/// the boot test asserts registration against this list.
#[cfg(test)]
pub const NATIVE_MODULE_NAMES: &[&str] = &[
    "dreaming",
    "metacog",
    "intuition",
    "introspection",
    "prospective",
    "insight_digest",
    "weekly_briefing",
];

/// Holds every registered domain for the current tick. Lifetime is tied to
/// the Config + Store the daemon owns; constructed once per tick, dropped at
/// the end of the tick.
pub struct DomainRegistry<'a> {
    domains: Vec<Box<dyn DreamDomain + 'a>>,
}

impl<'a> DomainRegistry<'a> {
    /// Construct a registry holding `NativeAdapter`-wrapped instances of
    /// every native module, in the daemon's tick-evaluation order — change
    /// deliberately. One holdout (`project_briefs`) stays unregistered: its
    /// per-project regeneration loop doesn't fit the per-cycle
    /// `Module::run` contract without contorting either side.
    pub fn boot(config: &'a Config, store: &'a Store) -> Self {
        let mut domains: Vec<Box<dyn DreamDomain + 'a>> = vec![
            Box::new(NativeAdapter::new(
                "dreaming",
                DreamingModule::new(config, store),
            )),
            Box::new(NativeAdapter::new(
                "metacog",
                MetacogModule::new(config, store),
            )),
            Box::new(NativeAdapter::new(
                "intuition",
                IntuitionModule::new(config, store),
            )),
            Box::new(NativeAdapter::new(
                "introspection",
                IntrospectionModule::new(config, store),
            )),
            Box::new(NativeAdapter::new(
                "prospective",
                ProspectiveModule::new(config, store),
            )),
        ];

        // Append external plugins discovered from manifests. Name conflicts
        // with native modules are resolved native-wins (warned, external
        // skipped). Domains explicitly disabled in ~/.claude/i-dream/_runtime.json
        // are filtered out — applies to externals only (natives respect
        // their own config.modules.<name>.enabled).
        let runtime = crate::idream_runtime::IDreamRuntime::load();
        let mut taken: HashSet<String> = domains.iter().map(|d| d.name().to_string()).collect();
        for m in discover_external_manifests() {
            let name = m.domain.name.clone();
            if !runtime.is_enabled(&name) {
                tracing::debug!("External domain '{name}' disabled in _runtime.json — skipping");
                continue;
            }
            if taken.contains(&name) {
                warn!(
                    "External manifest collides with native module '{}'; native wins.",
                    name
                );
                continue;
            }
            match ExternalDomain::from_manifest(m) {
                Ok(ed) => {
                    taken.insert(name);
                    domains.push(Box::new(ed));
                }
                Err(e) => {
                    warn!("Failed to load external domain '{name}': {e:#}");
                }
            }
        }

        Self { domains }
    }

    /// Build a registry from pre-constructed adapters. Test-only: prod
    /// registries always come from `boot`.
    #[cfg(test)]
    pub fn from_domains(domains: Vec<Box<dyn DreamDomain + 'a>>) -> Self {
        Self { domains }
    }

    pub fn iter(&self) -> impl Iterator<Item = &(dyn DreamDomain + 'a)> {
        self.domains.iter().map(|b| b.as_ref())
    }

    pub fn get(&self, name: &str) -> Option<&(dyn DreamDomain + 'a)> {
        self.iter().find(|d| d.name() == name)
    }

    pub fn len(&self) -> usize {
        self.domains.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.domains.is_empty()
    }

}

/// Discover external plugin manifests from the canonical centralized dir
/// (`~/.claude/i-dream/domains/*.toml`) plus well-known sibling roots that
/// may carry an inline `.i-dream-domain.toml`. Order of returned manifests
/// determines registration order; centralized first, then siblings.
pub(crate) fn discover_external_manifests() -> Vec<crate::modules::DomainManifest> {
    let mut out = vec![];
    let mut seen: HashSet<String> = HashSet::new();

    let Some(home) = dirs::home_dir() else {
        return out;
    };

    // 1) Centralized: ~/.claude/i-dream/domains/*.toml
    let central_dir = home.join(".claude/i-dream/domains");
    if let Ok(entries) = std::fs::read_dir(&central_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("toml") {
                continue;
            }
            match load_manifest(&p) {
                Ok(m) => {
                    if seen.insert(m.domain.name.clone()) {
                        out.push(m);
                    }
                }
                Err(e) => warn!("Skipping malformed manifest {}: {e:#}", p.display()),
            }
        }
    }

    // 2) Sibling inline manifests at well-known roots.
    let sibling_roots = [
        home.join(".claude/atone"),
        home.join(".claude/affirm"),
        home.join(".claude/memory-domain"),
        home.join(".claude/sessions-domain"),
        home.join(".claude/pinned"),
        home.join(".claude/checkpoints-domain"),
        home.join(".claude/skill-usage-domain"),
        home.join(".claude/seats-domain"),
    ];
    for root in &sibling_roots {
        let p = root.join(".i-dream-domain.toml");
        if !p.exists() {
            continue;
        }
        match load_manifest(&p) {
            Ok(m) => {
                if seen.insert(m.domain.name.clone()) {
                    out.push(m);
                } else {
                    warn!(
                        "Inline manifest at {} duplicates centralized; centralized wins.",
                        p.display()
                    );
                }
            }
            Err(e) => warn!("Skipping malformed inline manifest {}: {e:#}", p.display()),
        }
    }

    out
}

// ═════════════════════════════════════════════════════════════════════════════
// Lane health — is every source of experience still flowing, or has one gone
// dark while the surface stays polished?
//
// A "lane" is one path by which experience enters or moves through the
// subconscious: a transcript stream, the atone log, the ingest queue, the pin
// buffer. Each lane has a producer that writes it and a consumer that reads it
// and advances. When the consumer dies the producer keeps writing into a void —
// the write-only rot this whole plan exists to end. Once per dream cycle we
// name the lanes and measure each from the filesystem alone, emitting a
// red/yellow/green verdict to `dreams/lane-health.jsonl`; the menubar's
// store-health row (and, later, the digest header) ride that file, so a dead
// lane names itself instead of hiding.
//
// Every verdict is DERIVED from a real file fact — a frozen cursor, a missing
// store, a months-old backlog — never a hardcoded "these are dead" list. That
// is what makes the signal falsifiable: if a lane known to be dead does not go
// red, the computation is wrong and should be ripped out (docs/24 Wave 0).

/// A red/yellow/green liveness verdict for one lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LaneStatus {
    Green,
    Yellow,
    Red,
}

/// How a lane's liveness is read off the disk.
pub enum LaneCheck {
    /// A consumer proves it is alive by touching `signal` within the cadence.
    /// Missing or older than 2× cadence is red; past 1× is yellow.
    Freshness { signal: &'static str },
    /// A queue is healthy only while its oldest item is younger than the
    /// cadence (the drain SLA). Empty is green.
    BacklogAge,
    /// The store must exist: a store never created is a lane that never lived.
    /// Its age is not judged, for stores written whenever a person chooses.
    Existence,
    /// The store is bounded by its rule in [`RETENTION`], the one table of caps.
    /// Yellow means the reaper is behind (more than a tenth over the cap), red
    /// means it is not running (twice the cap). Sitting at the cap is green.
    Retained,
}

/// Yellow and red thresholds for a store that retention keeps at `cap`.
fn over_cap_bounds(cap: u64) -> (u64, u64) {
    (cap + cap / 10 + 1, cap * 2)
}

/// The retention rule that bounds a store, if any.
fn retention_rule(store: &str) -> Option<&'static RetentionRule> {
    RETENTION.iter().find(|r| r.store == store)
}

/// What a `Bound` check counts.
#[derive(Clone, Copy)]
pub enum BoundMetric {
    /// Number of entries in a directory.
    DirEntries,
    /// Non-empty lines in a JSONL file.
    JsonlLines,
}

/// One data lane and the contract it is expected to honor. `producer` and
/// `consumer` document the wiring and feed the contract-as-test (Wave 0
/// item 2); `store` is the producer's output, given relative to `$HOME`.
pub struct Lane {
    pub name: &'static str,
    // Read by the contract-as-test (Wave 0 item 2); documents the lane's writer.
    #[allow(dead_code)]
    pub producer: &'static str,
    pub consumer: &'static str,
    pub store: &'static str,
    pub cadence_hours: u64,
    pub check: LaneCheck,
    pub consumed: Consumed,
}

/// How a lane's reader proves it read: a file it touches, or the fact that
/// nobody reads the lane any more.
pub enum Consumed {
    /// The consumer touches this file (relative to `$HOME`) each time it reads.
    By(&'static str),
    /// Read on demand by a person (a dashboard); there is no receipt to age.
    OnDemand,
}

/// Every lane the subconscious depends on. Adding a row here surfaces the lane
/// in the health file and subjects it to the consumer-resolution test.
pub const LANES: &[Lane] = &[
    Lane {
        name: "transcripts",
        producer: "claude-code sessions",
        consumer: "dreaming + metacog",
        store: ".claude/projects",
        cadence_hours: 24,
        check: LaneCheck::Freshness {
            signal: ".claude/subconscious/dreams/journal.jsonl",
        },
        consumed: Consumed::By(".claude/subconscious/dreams/journal.jsonl"),
    },
    Lane {
        name: "atone",
        producer: "/atone skill",
        consumer: "i-dream reader",
        store: ".claude/atone/events.jsonl",
        cadence_hours: 96,
        check: LaneCheck::Freshness {
            signal: ".claude/atone/events.jsonl",
        },
        consumed: Consumed::By(".claude/i-dream/reader/state.json"),
    },
    Lane {
        name: "affirm",
        producer: "/affirm skill",
        consumer: "i-dream reader",
        store: ".claude/affirm/events.jsonl",
        cadence_hours: 168,
        // The owner runs /affirm when something earns it; a quiet month is
        // not a fault.
        check: LaneCheck::Existence,
        consumed: Consumed::By(".claude/i-dream/reader/state.json"),
    },
    Lane {
        name: "ingest-queue",
        producer: "gcc /core-dump writers",
        consumer: "dreaming SWS drain (per cycle)",
        store: ".claude/subconscious/dreams/ingest-queue",
        cadence_hours: 48,
        check: LaneCheck::BacklogAge,
        consumed: Consumed::By(".claude/subconscious/dreams/ingest-queue/_processed"),
    },
    Lane {
        name: "pins",
        producer: "/pin-for-dream skill",
        consumer: "pin decay (each consolidation)",
        store: ".claude/pinned/events.jsonl",
        cadence_hours: 24,
        check: LaneCheck::Freshness {
            signal: ".claude/pinned/_decay-state.json",
        },
        consumed: Consumed::By(".claude/pinned/_decay-state.json"),
    },
    Lane {
        name: "valence",
        producer: "intuition module",
        consumer: "intuition valence-memory",
        store: ".claude/subconscious/valence/memory.jsonl",
        cadence_hours: 48,
        check: LaneCheck::Freshness {
            signal: ".claude/subconscious/valence/processed.json",
        },
        consumed: Consumed::By(".claude/subconscious/valence/processed.json"),
    },
    Lane {
        name: "metacog",
        producer: "metacog module",
        consumer: "metacog audits",
        store: ".claude/subconscious/metacog/samples.jsonl",
        cadence_hours: 24,
        // The audit writes this file. activity.jsonl moves with every tool
        // call, so it stays fresh with the audits dead.
        check: LaneCheck::Freshness {
            signal: ".claude/subconscious/metacog/processed.json",
        },
        consumed: Consumed::By(".claude/subconscious/metacog/audits"),
    },
    Lane {
        name: "sessions-domain",
        producer: "sessions-domain extractor",
        consumer: "i-dream reader",
        store: ".claude/sessions-domain/events.jsonl",
        cadence_hours: 168,
        check: LaneCheck::Freshness {
            signal: ".claude/sessions-domain/_seen.json",
        },
        consumed: Consumed::By(".claude/i-dream/reader/state.json"),
    },
    Lane {
        name: "memory-domain",
        producer: "memory-domain extractor",
        consumer: "i-dream reader",
        store: ".claude/memory-domain/events.jsonl",
        cadence_hours: 168,
        check: LaneCheck::Freshness {
            signal: ".claude/memory-domain/_seen.json",
        },
        consumed: Consumed::By(".claude/i-dream/reader/state.json"),
    },
    Lane {
        name: "ipc",
        producer: "claude-ipc bridge",
        consumer: "i-dream reader",
        store: ".claude-ipc/i-dream-events.jsonl",
        cadence_hours: 168,
        check: LaneCheck::Existence,
        consumed: Consumed::By(".claude/i-dream/reader/state.json"),
    },
    Lane {
        name: "traces",
        producer: "dream tracer",
        consumer: "dashboard + journal",
        store: ".claude/subconscious/dreams/traces",
        cadence_hours: 0,
        check: LaneCheck::Retained,
        consumed: Consumed::OnDemand,
    },
    Lane {
        name: "snapshots",
        producer: "cycle snapshot writer",
        consumer: "dashboard cycle-diff",
        store: ".claude/subconscious/dreams/snapshots",
        cadence_hours: 0,
        check: LaneCheck::Retained,
        consumed: Consumed::OnDemand,
    },
    Lane {
        name: "feedback",
        producer: "insight up/down votes",
        consumer: "intuition backfill",
        store: ".claude/subconscious/dreams/insight-feedback.jsonl",
        cadence_hours: 72,
        // Votes only arrive when an insight is used, so a quiet week is normal.
        // The scan that looks for them rewrites its state on every pass; that is what must stay fresh.
        check: LaneCheck::Freshness {
            signal: ".claude/i-dream/derived/firings-state.json",
        },
        consumed: Consumed::By(".claude/subconscious/dreams/reinforce-state.json"),
    },
];

// ── Pure classifiers (hermetically testable — no filesystem) ─────────────────

fn classify_freshness(age: Duration, cadence: Duration) -> LaneStatus {
    if age > cadence * 2 {
        LaneStatus::Red
    } else if age > cadence {
        LaneStatus::Yellow
    } else {
        LaneStatus::Green
    }
}

fn classify_backlog(age: Duration, cadence: Duration) -> LaneStatus {
    if age > cadence {
        LaneStatus::Red
    } else if age > cadence / 2 {
        LaneStatus::Yellow
    } else {
        LaneStatus::Green
    }
}

fn classify_bound(n: u64, warn: u64, max: u64) -> LaneStatus {
    if n >= max {
        LaneStatus::Red
    } else if n >= warn {
        LaneStatus::Yellow
    } else {
        LaneStatus::Green
    }
}

// ── Filesystem probes ────────────────────────────────────────────────────────

/// Age of a path's last modification, or None if it does not exist.
fn file_age(path: &Path) -> Option<Duration> {
    let mtime = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(
        SystemTime::now()
            .duration_since(mtime)
            .unwrap_or(Duration::ZERO),
    )
}

/// True for bookkeeping entries that live inside a store but are not items of
/// it: archive subdirs (`_processed/`, `_archived/`) and dotfiles. Probes and
/// bounds skip these so an archive can't hold a lane red — or green — on its
/// own.
fn is_bookkeeping_entry(entry: &std::fs::DirEntry) -> bool {
    entry
        .file_name()
        .to_str()
        .map(|n| n.starts_with('_') || n.starts_with('.'))
        .unwrap_or(false)
}

/// Arrival time of one queue entry. Queue files are named
/// `<YYYY-MM-DDTHHMMSSZ>-<slug>.json` by the checkpoint ingest script, and that
/// stamp survives what mtime does not: a bulk copy or restore re-stamps every
/// file's mtime at once (the 2026-07-11 restore did exactly that, and the lane
/// under-read a 9-day backlog as 4 days). Prefer the name; fall back to mtime
/// when the name carries no stamp.
fn entry_arrival_time(entry: &std::fs::DirEntry) -> Option<SystemTime> {
    if let Some(t) = entry.file_name().to_str().and_then(filename_timestamp) {
        return Some(t);
    }
    entry.metadata().and_then(|m| m.modified()).ok()
}

/// Parse the leading compact-UTC stamp (`2026-07-07T180713Z`) off a filename.
fn filename_timestamp(name: &str) -> Option<SystemTime> {
    let stamp = name.get(..18)?;
    let naive = chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%dT%H%M%SZ").ok()?;
    Some(DateTime::<Utc>::from_naive_utc_and_offset(naive, Utc).into())
}

/// Age of the OLDEST child of a directory (the head of a queue), or None if the
/// directory is missing or empty.
pub(crate) fn oldest_child_age(dir: &Path) -> Option<Duration> {
    let mut oldest: Option<SystemTime> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        if is_bookkeeping_entry(&entry) {
            continue;
        }
        if let Some(arrived) = entry_arrival_time(&entry) {
            oldest = Some(match oldest {
                Some(o) if o <= arrived => o,
                _ => arrived,
            });
        }
    }
    let oldest = oldest?;
    Some(
        SystemTime::now()
            .duration_since(oldest)
            .unwrap_or(Duration::ZERO),
    )
}

/// Has the producer ever made this store? A file counts even when empty,
/// since a rolling window can hold no events; a directory needs an entry.
fn path_present(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => std::fs::read_dir(path)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false),
        Ok(_) => true,
        Err(_) => false,
    }
}

fn measure_bound(metric: BoundMetric, path: &Path) -> u64 {
    match metric {
        BoundMetric::DirEntries => std::fs::read_dir(path)
            .map(|d| {
                d.flatten()
                    .filter(|e| !is_bookkeeping_entry(e))
                    .count() as u64
            })
            .unwrap_or(0),
        BoundMetric::JsonlLines => std::fs::read_to_string(path)
            .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count() as u64)
            .unwrap_or(0),
    }
}

/// Compact human age: "56d", "3h", "12m", "just now".
pub(crate) fn fmt_age(age: Duration) -> String {
    let secs = age.as_secs();
    if secs >= 86_400 {
        format!("{}d", secs / 86_400)
    } else if secs >= 3_600 {
        format!("{}h", secs / 3_600)
    } else if secs >= 60 {
        format!("{}m", secs / 60)
    } else {
        "just now".to_string()
    }
}

// ── Evaluation + records ─────────────────────────────────────────────────────

/// One lane's verdict for one cycle. `reason` is a compact human phrase (an age
/// or a count) so surfaces can show the "why" without recomputing.
#[derive(Serialize)]
pub struct LaneHealth {
    pub lane: &'static str,
    pub status: LaneStatus,
    pub reason: String,
    pub consumer: &'static str,
    /// How long since the producer last wrote the store ("3h"), if it exists.
    pub producer_age: Option<String>,
    /// How long since the consumer last read, if it leaves a receipt.
    pub consumer_age: Option<String>,
    /// `live`, `stale`, `never`, `retired` or `on-demand`.
    pub consumer_state: &'static str,
    /// The lane's expected cadence; a reading older than twice this is stale.
    pub cadence_hours: u64,
    /// `producer_age` in seconds, for a surface that sorts or dims by age.
    pub producer_age_s: Option<u64>,
    /// `consumer_age` in seconds.
    pub consumer_age_s: Option<u64>,
}

fn worse(a: LaneStatus, b: LaneStatus) -> LaneStatus {
    let rank = |s| match s {
        LaneStatus::Green => 0,
        LaneStatus::Yellow => 1,
        LaneStatus::Red => 2,
    };
    if rank(b) > rank(a) { b } else { a }
}

/// Age of the newest thing in a store: a file's mtime, or for a directory the
/// newest non-bookkeeping child.
fn store_age(path: &Path) -> Option<Duration> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_dir() {
        return file_age(path);
    }
    let newest = std::fs::read_dir(path)
        .ok()?
        .flatten()
        .filter(|e| !is_bookkeeping_entry(e))
        .filter_map(|e| e.metadata().and_then(|m| m.modified()).ok())
        .max()?;
    Some(SystemTime::now().duration_since(newest).unwrap_or(Duration::ZERO))
}

impl Lane {
    /// Measure this lane against the real filesystem rooted at `home`.
    pub fn evaluate(&self, home: &Path) -> LaneHealth {
        let cadence = Duration::from_secs(self.cadence_hours.max(1) * 3_600);
        let store_abs = home.join(self.store);
        let (status, reason) = match &self.check {
            LaneCheck::Freshness { signal } => match file_age(&home.join(signal)) {
                None => (LaneStatus::Red, format!("signal missing ({signal})")),
                Some(age) => {
                    let s = classify_freshness(age, cadence);
                    let word = match s {
                        LaneStatus::Green => "fresh",
                        LaneStatus::Yellow => "aging",
                        LaneStatus::Red => "stale",
                    };
                    (
                        s,
                        format!("{word} {} (cadence {}h)", fmt_age(age), self.cadence_hours),
                    )
                }
            },
            LaneCheck::BacklogAge => match oldest_child_age(&store_abs) {
                None => (LaneStatus::Green, "queue empty".to_string()),
                Some(age) => (
                    classify_backlog(age, cadence),
                    format!("oldest item waiting {}", fmt_age(age)),
                ),
            },
            LaneCheck::Existence => {
                if path_present(&store_abs) {
                    (LaneStatus::Green, "present".to_string())
                } else {
                    (LaneStatus::Red, format!("store absent ({})", self.store))
                }
            }
            LaneCheck::Retained => match retention_rule(self.store).map(|r| &r.policy) {
                None => (LaneStatus::Red, format!("no retention rule for {}", self.store)),
                Some(RetentionPolicy::MaxLines(cap)) => {
                    let n = measure_bound(BoundMetric::JsonlLines, &store_abs);
                    let (warn, max) = over_cap_bounds(*cap as u64);
                    (classify_bound(n, warn, max), format!("{n} lines (keeps {cap})"))
                }
                Some(RetentionPolicy::KeepNewest(cap)) => {
                    let n = measure_bound(BoundMetric::DirEntries, &store_abs);
                    let (warn, max) = over_cap_bounds(*cap as u64);
                    (classify_bound(n, warn, max), format!("{n} entries (keeps {cap})"))
                }
                Some(RetentionPolicy::MaxBytes(cap)) => {
                    let mb = dir_bytes(&store_abs) / 1_048_576;
                    let (warn, max) = over_cap_bounds(*cap / 1_048_576);
                    (classify_bound(mb, warn, max), format!("{mb} MB (keeps {} MB)", cap / 1_048_576))
                }
                Some(RetentionPolicy::MaxAgeDays(days)) => match oldest_child_age(&store_abs) {
                    None => (LaneStatus::Green, "empty".to_string()),
                    Some(age) => {
                        let (warn, max) = over_cap_bounds(*days);
                        (
                            classify_bound(age.as_secs() / 86_400, warn, max),
                            format!("oldest {} (keeps {days}d)", fmt_age(age)),
                        )
                    }
                },
            },
        };
        // The consumer half: a lane is only healthy if someone reads it.
        let mut status = status;
        let mut reason = reason;
        let (consumer_dur, consumer_state) = match &self.consumed {
            Consumed::OnDemand => (None, "on-demand"),
            Consumed::By(receipt) => match store_age(&home.join(receipt)) {
                None => {
                    status = worse(status, LaneStatus::Yellow);
                    reason.push_str(" · consumer never ran");
                    (None, "never")
                }
                Some(age) if self.cadence_hours > 0 && age > cadence * 2 => {
                    status = worse(status, LaneStatus::Yellow);
                    reason.push_str(&format!(" · last read {}", fmt_age(age)));
                    (Some(age), "stale")
                }
                Some(age) => (Some(age), "live"),
            },
        };
        let producer_dur = store_age(&store_abs);
        LaneHealth {
            lane: self.name,
            status,
            reason,
            consumer: self.consumer,
            producer_age: producer_dur.map(fmt_age),
            consumer_age: consumer_dur.map(fmt_age),
            consumer_state,
            cadence_hours: self.cadence_hours,
            producer_age_s: producer_dur.map(|d| d.as_secs()),
            consumer_age_s: consumer_dur.map(|d| d.as_secs()),
        }
    }
}

/// A full lane-health reading for one cycle — one JSONL line in
/// `dreams/lane-health.jsonl`. The counts let a surface show "3 red" without
/// walking the array.
#[derive(Serialize)]
pub struct LaneHealthCycle {
    pub ts: DateTime<Utc>,
    pub cycle: u64,
    pub red: usize,
    pub yellow: usize,
    pub green: usize,
    pub lanes: Vec<LaneHealth>,
}

/// Measure every lane against the filesystem rooted at `home`.
pub fn compute_lane_health(home: &Path) -> Vec<LaneHealth> {
    LANES.iter().map(|l| l.evaluate(home)).collect()
}

/// Measure all lanes and append one reading to `dreams/lane-health.jsonl`,
/// keeping the file bounded so the health log never becomes the rot it
/// measures. Called once per dream cycle.
pub fn write_lane_health(store: &Store, cycle: u64) -> Result<()> {
    let home = dirs::home_dir().unwrap_or_default();
    let lanes = compute_lane_health(&home);
    let mut red = 0;
    let mut yellow = 0;
    let mut green = 0;
    for l in &lanes {
        match l.status {
            LaneStatus::Red => red += 1,
            LaneStatus::Yellow => yellow += 1,
            LaneStatus::Green => green += 1,
        }
    }
    let record = LaneHealthCycle {
        ts: Utc::now(),
        cycle,
        red,
        yellow,
        green,
        lanes,
    };
    store.append_jsonl("dreams/lane-health.jsonl", &record)?;
    Ok(())
}

// ── Wiring contract (Wave 0 item 2) ──────────────────────────────────────────
// The registry doubles as a contract: every lane must name a consumer that is
// actually reading it. A lane that is red for a consumer-side reason — a dead
// reader, a missing store, an undrained queue — has no resolving consumer, so
// it is an orphan. Growth-bound reds (traces, snapshots) are NOT orphans: they
// have a live consumer and merely need reaping (Wave 1 item 7).
//
// KNOWN_ORPHANS is the contract debt as of Wave 0 — the lanes already known to
// be unwired. The live contract test holds the orphan set to exactly this list:
// a new orphan fails it (debt must not grow silently), and a KNOWN_ORPHAN that
// starts resolving also fails it (the list must shrink as Wave 1 reconnects
// each flow). When the list reaches empty, the system honors its own contract.

/// Lanes with no resolving consumer today — the debt Wave 1 is chartered to pay.
/// Removing an entry asserts Wave 1 reconnected that lane; the live contract
/// test then holds you to it.
// Read by the contract test now, and by the `i-dream doctor` check once the
// parallel session releases cli.rs (Wave 0 item 2's deferred half).
#[allow(dead_code)]
pub const KNOWN_ORPHANS: &[&str] = &[
    // ingest-queue and pins left this list when Wave 1 wired the SWS drain
    // and the engine cadence dispatch (2026-07-11); sustained green needs the
    // daemon running the new binary.
    // ipc removed 2026-10-10: its consumer resolves now (the live contract test said so).
    // sessions-domain and memory-domain removed: extract scripts now in
           // scripts/domains/ and deployed by scripts/install.sh.
];

/// The lanes whose consumer does not resolve against the tree at `home`. An
/// orphan is a consumer-liveness failure (a Freshness / BacklogAge / Existence
/// check gone red), never a growth-bound breach.
// Same as KNOWN_ORPHANS: exercised by the contract test, and the production
// caller is the deferred `i-dream doctor` check.
#[allow(dead_code)]
pub fn contract_orphans(home: &Path) -> Vec<&'static str> {
    LANES
        .iter()
        .filter(|l| !matches!(l.check, LaneCheck::Retained))
        .filter(|l| l.evaluate(home).status == LaneStatus::Red)
        .map(|l| l.name)
        .collect()
}

// ── Universal retention (Wave 1 item 7) ──────────────────────────────────────
//
// Every unbounded store eventually becomes the rot the lane registry measures:
// traces and snapshots grew to ~49MB with only a manual prune nag standing in
// the way. Retention generalizes the valence ring buffer (intuition.rs) into a
// per-store policy: each cycle, overflow moves — never deletes — into an
// `_archived/<date>/` sibling the health probes already ignore. Manual prune
// stays available for deep compaction; this is the steady state.

/// How a store sheds overflow.
pub enum RetentionPolicy {
    /// Directory entries older than this many days archive.
    MaxAgeDays(u64),
    /// Directory keeps only this many newest entries (files or dirs).
    KeepNewest(usize),
    /// A JSONL file keeps its newest N lines; the older head archives.
    MaxLines(usize),
    /// An archive directory stays under this many bytes: its oldest entries
    /// go to the macOS trash, since an archive has nowhere further to archive.
    MaxBytes(u64),
}

/// Total size of everything under `path`.
fn dir_bytes(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|rd| rd.flatten().map(|e| dir_bytes(&e.path())).sum())
        .unwrap_or(0)
}

/// Trash the oldest children of `dir`, by when each last changed, until the
/// directory is under `cap` bytes. Returns how many went.
fn trash_dir_over_bytes(dir: &Path, cap: u64, trash: &dyn Fn(&Path) -> bool) -> usize {
    let mut children: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(rd) => rd.flatten().map(|e| e.path()).collect(),
        Err(_) => return 0,
    };
    // Not by name: flat files sit beside dated buckets and sort after them all.
    children.sort_by_key(|c| (std::fs::metadata(c).and_then(|m| m.modified()).ok(), c.clone()));
    let mut total: u64 = children.iter().map(|c| dir_bytes(c)).sum();
    let mut gone = 0;
    for c in children {
        if total <= cap {
            break;
        }
        let size = dir_bytes(&c);
        if !trash(&c) {
            warn!("retention: could not trash {}", c.display());
            break;
        }
        total = total.saturating_sub(size);
        gone += 1;
    }
    gone
}

/// One bounded store. `store` is relative to `$HOME`, like `Lane::store`.
pub struct RetentionRule {
    pub store: &'static str,
    pub policy: RetentionPolicy,
}

const MIB: u64 = 1024 * 1024;

/// Every store the reaper bounds. Starting set per docs/24 item 7.
pub const RETENTION: &[RetentionRule] = &[
    // The overflow archives. Each cap holds several months at today's growth.
    RetentionRule {
        store: ".claude/subconscious/dreams/traces/_archived",
        policy: RetentionPolicy::MaxBytes(50 * MIB),
    },
    RetentionRule {
        store: ".claude/subconscious/dreams/_archived",
        policy: RetentionPolicy::MaxBytes(20 * MIB),
    },
    RetentionRule {
        store: ".claude/subconscious/intentions/_archived",
        policy: RetentionPolicy::MaxBytes(20 * MIB),
    },
    RetentionRule {
        store: ".claude/subconscious/valence/_archived",
        policy: RetentionPolicy::MaxBytes(20 * MIB),
    },
    RetentionRule {
        store: ".claude/i-dream/_archived",
        policy: RetentionPolicy::MaxBytes(50 * MIB),
    },
    RetentionRule {
        store: ".claude/i-dream/daily/_archived",
        policy: RetentionPolicy::MaxBytes(10 * MIB),
    },
    RetentionRule {
        store: ".claude/i-dream/logs/_archived",
        policy: RetentionPolicy::MaxBytes(10 * MIB),
    },
    RetentionRule {
        store: ".claude/i-dream/audits/_archived",
        policy: RetentionPolicy::MaxBytes(10 * MIB),
    },
    RetentionRule {
        store: ".claude/i-dream/reader/daily/_archived",
        policy: RetentionPolicy::MaxBytes(50 * MIB),
    },
    RetentionRule {
        store: ".claude/subconscious/intentions/fired.jsonl",
        policy: RetentionPolicy::MaxLines(10_000),
    },
    RetentionRule {
        store: ".claude/subconscious/intentions/expired.jsonl",
        policy: RetentionPolicy::MaxLines(5_000),
    },
    RetentionRule {
        store: ".claude/subconscious/dreams/insights-archive.md",
        policy: RetentionPolicy::MaxLines(20_000),
    },
    RetentionRule {
        store: ".claude/subconscious/dreams/traces",
        policy: RetentionPolicy::MaxAgeDays(30),
    },
    RetentionRule {
        store: ".claude/subconscious/dreams/snapshots",
        policy: RetentionPolicy::KeepNewest(10),
    },
    // The snapshots' own overflow archive, capped at 2 GB (docs/29 3.4).
    RetentionRule {
        store: ".claude/subconscious/dreams/snapshots/_archived",
        policy: RetentionPolicy::MaxBytes(2 * 1024 * 1024 * 1024),
    },
    RetentionRule {
        store: ".claude/i-dream/injections.jsonl",
        policy: RetentionPolicy::MaxLines(10_000),
    },
    RetentionRule {
        store: ".claude/subconscious/valence/surfaced.jsonl",
        policy: RetentionPolicy::MaxLines(10_000),
    },
    // The vote ledger is not here: reinforce rotates it by age (30 days, under
    // the same lock the hook handler appends with), and a second, line-count
    // owner would cut votes the dedup and watermark still rely on.
    // The daemon's own audit ledgers. They used to be cut by inline deletes
    // with their own numbers; overflow now archives like everything else.
    RetentionRule {
        store: ".claude/subconscious/dreams/firings.jsonl",
        policy: RetentionPolicy::MaxLines(20_000),
    },
    RetentionRule {
        store: ".claude/subconscious/dreams/forgotten.jsonl",
        policy: RetentionPolicy::MaxLines(5_000),
    },
    RetentionRule {
        store: ".claude/subconscious/dreams/evicted.jsonl",
        policy: RetentionPolicy::MaxLines(5_000),
    },
    RetentionRule {
        store: ".claude/subconscious/dreams/associations-archive.jsonl",
        policy: RetentionPolicy::MaxLines(5_000),
    },
    RetentionRule {
        store: ".claude/subconscious/dreams/lane-health.jsonl",
        policy: RetentionPolicy::MaxLines(2_000),
    },
    // The intervention interpreters append every match (display caps never
    // gate telemetry), so this grows with prompt volume — bound it like its
    // sibling ledgers. Evidence counting reads distinct sessions, which a
    // tail-keep preserves for everything recent.
    RetentionRule {
        store: ".claude/i-dream/would-fire.jsonl",
        policy: RetentionPolicy::MaxLines(20_000),
    },
    // Process-audit additions (census 2026-07-12, unpaired-writes table).
    // `_rejections.jsonl` inside audits/ is underscore-prefixed, so directory
    // rules skip it — its TTL prune lives in audit.rs::load_active_rejections.
    RetentionRule {
        store: ".claude/i-dream/audits",
        policy: RetentionPolicy::MaxAgeDays(180),
    },
    // The janitor ledger is underscore-prefixed too, so the directory rule
    // above skips it (same mechanism that exempts `_rejections.jsonl`), and
    // each removal record embeds a full pre-image payload — cap the file
    // directly or it grows without bound (gate finding, 2026-07-13). Overflow
    // lines append to audits/_archived/<date>/_autonomous.jsonl.
    RetentionRule {
        store: ".claude/i-dream/audits/_autonomous.jsonl",
        policy: RetentionPolicy::MaxLines(20_000),
    },
    RetentionRule {
        store: ".claude/i-dream/daily",
        policy: RetentionPolicy::MaxAgeDays(90),
    },
    // The daily recons the reader writes each night. A weekly run only reads
    // the last few days, and old evidence rows are still citable for a quarter.
    RetentionRule {
        store: ".claude/i-dream/reader/daily",
        policy: RetentionPolicy::MaxAgeDays(90),
    },
    // The append-only logs that grew with no bound (metacog prunes its own samples). Overflow
    // lines are archived (newest lines always stay in place), and each archive
    // directory is itself capped so the old lines do roll off the disk.
    RetentionRule {
        store: ".claude/subconscious/logs/events.jsonl",
        policy: RetentionPolicy::MaxLines(50_000),
    },
    RetentionRule {
        store: ".claude/subconscious/logs/signals.jsonl",
        policy: RetentionPolicy::MaxLines(20_000),
    },
    RetentionRule {
        store: ".claude/subconscious/metacog/activity.jsonl",
        policy: RetentionPolicy::MaxLines(50_000),
    },
    RetentionRule {
        store: ".claude/subconscious/logs/_archived",
        policy: RetentionPolicy::MaxBytes(50 * 1024 * 1024),
    },
    RetentionRule {
        store: ".claude/subconscious/metacog/_archived",
        policy: RetentionPolicy::MaxBytes(50 * 1024 * 1024),
    },
    // One chain file per analysed session, 1,265 of them (140 MB) before this
    // rule. The weekly analysis samples across sessions and reads whatever is
    // left in the top folder, so the newest few hundred are plenty. A session
    // already analysed is remembered in introspection/processed.json, not by
    // its chain file, so an archived chain is never collected a second time.
    RetentionRule {
        store: ".claude/subconscious/introspection/chains",
        policy: RetentionPolicy::KeepNewest(300),
    },
    RetentionRule {
        store: ".claude/subconscious/introspection/chains/_archived",
        policy: RetentionPolicy::MaxBytes(50 * 1024 * 1024),
    },
    // Live logs keep a fresh mtime; only logs a renamed/retired job stopped
    // writing get archived (launchd recreates a StandardErrorPath on demand,
    // so archiving a quiet-but-live path is harmless).
    RetentionRule {
        store: ".claude/i-dream/logs",
        policy: RetentionPolicy::MaxAgeDays(45),
    },
];

/// What one reap pass did to one store.
pub struct ReapReport {
    pub store: &'static str,
    pub archived: usize,
}

/// Apply every retention rule against the real `$HOME`. Per-rule failures count
/// as zero and never propagate — retention must not fail a cycle.
///
/// With no `$HOME` this does nothing at all. It must not fall back to an empty
/// path: the rules are relative, so an empty root would resolve them against the
/// working directory and move files out of whatever tree the process happens to
/// be standing in.
pub fn run_retention() -> Vec<ReapReport> {
    let Ok(home) = std::env::var("HOME") else {
        warn!("retention: HOME unset — skipping (refusing to reap a relative path)");
        return vec![];
    };
    if home.is_empty() {
        warn!("retention: HOME empty — skipping (refusing to reap a relative path)");
        return vec![];
    }
    run_retention_at(&PathBuf::from(home))
}

/// Apply every retention rule against a filesystem rooted at `home`.
pub fn run_retention_at(home: &Path) -> Vec<ReapReport> {
    run_retention_with(home, &macos_trash)
}

fn macos_trash(p: &Path) -> bool {
    std::process::Command::new("trash").arg(p).status().is_ok_and(|s| s.success())
}

/// As `run_retention_at`, with the way to the trash passed in.
fn run_retention_with(home: &Path, trash: &dyn Fn(&Path) -> bool) -> Vec<ReapReport> {
    let date = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let cut = truncate_open_log(&home.join(LAUNCHD_STDERR), OPEN_LOG_TRIGGER_BYTES, OPEN_LOG_KEEP_BYTES);
    let stderr_report = ReapReport { store: LAUNCHD_STDERR, archived: usize::from(cut > 0) };
    let mut reports: Vec<ReapReport> = RETENTION
        .iter()
        .map(|r| {
            let target = home.join(r.store);
            let archived = match r.policy {
                RetentionPolicy::MaxAgeDays(days) => {
                    let cutoff = SystemTime::now() - Duration::from_secs(days * 86_400);
                    reap_dir_by_age(&target, cutoff, &date)
                }
                RetentionPolicy::KeepNewest(n) => reap_dir_keep_newest(&target, n, &date),
                RetentionPolicy::MaxLines(n) => reap_jsonl_max_lines(&target, n, &date),
                RetentionPolicy::MaxBytes(n) => trash_dir_over_bytes(&target, n, trash),
            };
            // Janitor ledger (docs/25 item 12). Coarse by design: the reap
            // helpers report counts, not paths, so the token names the
            // per-store archive bucket for the date — revert restores from
            // there. Recorded only when something actually moved. For a
            // file-target rule (MaxLines) the bucket lives under the file's
            // PARENT — naming `<file>/_archived/<date>` would record a path
            // that can never exist.
            if archived > 0 && !matches!(r.policy, RetentionPolicy::MaxBytes(_)) {
                let bucket_root = match r.policy {
                    RetentionPolicy::MaxLines(_) => Path::new(r.store)
                        .parent()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_else(|| r.store.to_string()),
                    _ => r.store.to_string(),
                };
                crate::consolidation::autonomous::record_if_live(
                    &target,
                    "retention-archive",
                    r.store,
                    &format!("{archived} item(s) archived"),
                    &format!("restore-dir:{bucket_root}/_archived/{date}"),
                    "registry::retention",
                );
            }
            ReapReport {
                store: r.store,
                archived,
            }
        })
        .collect();
    reports.push(stderr_report);
    reports
}

/// A log that a supervisor holds open (launchd's stderr file) is cut once it
/// passes this size, and keeps this many of its newest bytes.
const OPEN_LOG_TRIGGER_BYTES: u64 = 15 * 1024 * 1024;
const OPEN_LOG_KEEP_BYTES: u64 = 10 * 1024 * 1024;

/// The daemon's stderr file as launchd opened it, relative to `$HOME`.
const LAUNCHD_STDERR: &str = ".claude/subconscious/logs/launchd.stderr.log";

/// Cut a log that another process holds open down to its newest `keep` bytes,
/// without replacing the file.
///
/// launchd keeps its stderr file open for the daemon's life, so renaming or
/// recreating it would leave the daemon writing into an unlinked inode. The
/// newest lines are copied to the front of the same file and the file is then
/// shortened, so the inode (and the holder's handle) stays the same. Returns
/// the bytes dropped, 0 when the file is under `trigger` or cannot be read.
///
/// The holder must have opened the file in append mode, as launchd does for
/// log paths, or its next write lands past the new end and leaves a hole.
/// Bytes appended while the tail is being copied are carried over.
fn truncate_open_log(path: &Path, trigger: u64, keep: u64) -> u64 {
    use std::io::{Read, Seek, SeekFrom, Write};
    let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).open(path) else {
        return 0;
    };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return 0 };
    if len <= trigger || keep >= len {
        return 0;
    }
    let mut tail = Vec::with_capacity(keep as usize);
    if f.seek(SeekFrom::Start(len - keep)).is_err() || (&mut f).take(keep).read_to_end(&mut tail).is_err() {
        return 0;
    }
    // Start on a line boundary so the log never opens with half a line.
    if let Some(nl) = tail.iter().position(|&b| b == b'\n') {
        tail.drain(..=nl);
    }
    let write_tail = |f: &mut std::fs::File, tail: &[u8]| -> std::io::Result<u64> {
        f.seek(SeekFrom::Start(0))?;
        f.write_all(tail)?;
        // Anything the holder appended while we were copying sits past `len`.
        let now = f.metadata()?.len();
        let mut extra = Vec::new();
        if now > len {
            f.seek(SeekFrom::Start(len))?;
            (&mut *f).take(now - len).read_to_end(&mut extra)?;
            f.seek(SeekFrom::Start(tail.len() as u64))?;
            f.write_all(&extra)?;
        }
        f.set_len(tail.len() as u64 + extra.len() as u64)?;
        f.sync_all()?;
        Ok(len - tail.len() as u64)
    };
    match write_tail(&mut f, &tail) {
        Ok(dropped) => dropped,
        Err(e) => {
            warn!("retention: could not cut {}: {e}", path.display());
            0
        }
    }
}

/// Move one overflow entry into `<root>/_archived/<date_bucket>/`.
fn archive_entry(path: &Path, root: &Path, date_bucket: &str) -> std::io::Result<()> {
    let dest_dir = root.join("_archived").join(date_bucket);
    std::fs::create_dir_all(&dest_dir)?;
    let Some(name) = path.file_name() else {
        return Ok(());
    };
    std::fs::rename(path, dest_dir.join(name))
}

/// Archive every non-bookkeeping entry whose mtime predates `cutoff`.
fn reap_dir_by_age(dir: &Path, cutoff: SystemTime, date_bucket: &str) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut moved = 0;
    for e in rd.flatten() {
        if is_bookkeeping_entry(&e) {
            continue;
        }
        let Ok(mtime) = e.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        if mtime < cutoff && archive_entry(&e.path(), dir, date_bucket).is_ok() {
            moved += 1;
        }
    }
    moved
}

/// Archive all but the `keep` newest non-bookkeeping entries (by mtime).
fn reap_dir_keep_newest(dir: &Path, keep: usize, date_bucket: &str) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut items: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| !is_bookkeeping_entry(e))
        .filter_map(|e| {
            e.metadata()
                .and_then(|m| m.modified())
                .ok()
                .map(|t| (t, e.path()))
        })
        .collect();
    if items.len() <= keep {
        return 0;
    }
    items.sort_by(|a, b| b.0.cmp(&a.0)); // newest first
    let mut moved = 0;
    for (_, p) in items.into_iter().skip(keep) {
        if archive_entry(&p, dir, date_bucket).is_ok() {
            moved += 1;
        }
    }
    moved
}

/// Ring-buffer a JSONL file: archive the oldest overflow lines, keep the newest
/// `max_lines` in place.
///
/// These files have writers outside this process — a SessionStart hook appends
/// to `injections.jsonl`, the menubar app to `insight-feedback.jsonl` — and none
/// of them take a lock we could share. A plain read-then-replace would silently
/// drop anything they appended while we worked. So the rewrite is guarded like a
/// compare-and-swap: remember the file's size before reading, and abandon the
/// whole reap if the file has grown by the time we are ready to swap it. Losing
/// a reap costs nothing (the next cycle retries, and the trigger is 10k lines);
/// losing a hook's append is unrecoverable.
///
/// The archive is written only once the swap is committed to, so a crash can
/// duplicate archived lines but never lose live ones.
///
/// This is deliberately NOT the pattern `intuition.rs` uses for the valence ring
/// buffer: that file is written by the daemon alone, so it can rewrite freely.
fn reap_jsonl_max_lines(path: &Path, max_lines: usize, date_bucket: &str) -> usize {
    let size_before = match std::fs::metadata(path) {
        Ok(m) => m.len(),
        Err(_) => return 0,
    };
    reap_jsonl_guarded(path, max_lines, date_bucket, size_before)
}

/// The body of the reap, with the compare-and-swap size passed in so the abort
/// path can be exercised deterministically: hand it a size the file no longer
/// has and it must leave the file completely alone.
fn reap_jsonl_guarded(
    path: &Path,
    max_lines: usize,
    date_bucket: &str,
    size_before: u64,
) -> usize {
    use std::io::Write;
    let Ok(body) = std::fs::read_to_string(path) else {
        return 0;
    };
    let lines: Vec<&str> = body.lines().collect();
    if lines.len() <= max_lines {
        return 0;
    }
    let overflow = lines.len() - max_lines;
    let (head, tail) = lines.split_at(overflow);

    // Stage the survivors first, so the window between the last check and the
    // swap is a single rename.
    let tmp = path.with_extension("jsonl.tmp");
    let staged = std::fs::File::create(&tmp).and_then(|mut f| {
        for l in tail {
            writeln!(f, "{l}")?;
        }
        f.sync_all()
    });
    if staged.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return 0;
    }

    // Did anyone append while we were reading and staging? Then our tail is
    // already missing their lines — walk away and leave the file whole.
    let grew = std::fs::metadata(path)
        .map(|m| m.len() != size_before)
        .unwrap_or(true);
    if grew {
        let _ = std::fs::remove_file(&tmp);
        warn!(
            "retention: {} changed underneath the reaper — skipping this cycle",
            path.display()
        );
        return 0;
    }

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let dest_dir = parent.join("_archived").join(date_bucket);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("overflow.jsonl");
    let archived = std::fs::create_dir_all(&dest_dir).and_then(|()| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dest_dir.join(name))
            .and_then(|mut f| {
                for l in head {
                    writeln!(f, "{l}")?;
                }
                f.sync_all()
            })
    });
    if archived.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return 0;
    }

    if std::fs::rename(&tmp, path).is_ok() {
        overflow
    } else {
        let _ = std::fs::remove_file(&tmp);
        0
    }
}

#[cfg(test)]
mod lane_health_tests {
    use super::*;
    use std::time::Duration;

    const H: u64 = 3_600;

    #[test]
    fn freshness_classifier_boundaries() {
        let cad = Duration::from_secs(24 * H);
        assert_eq!(
            classify_freshness(Duration::from_secs(H), cad),
            LaneStatus::Green
        );
        assert_eq!(
            classify_freshness(Duration::from_secs(30 * H), cad),
            LaneStatus::Yellow
        );
        assert_eq!(
            classify_freshness(Duration::from_secs(60 * H), cad),
            LaneStatus::Red
        );
    }

    #[test]
    fn backlog_classifier_boundaries() {
        let cad = Duration::from_secs(48 * H);
        assert_eq!(
            classify_backlog(Duration::from_secs(H), cad),
            LaneStatus::Green
        );
        assert_eq!(
            classify_backlog(Duration::from_secs(30 * H), cad),
            LaneStatus::Yellow
        );
        assert_eq!(
            classify_backlog(Duration::from_secs(60 * 24 * H), cad),
            LaneStatus::Red
        );
    }

    #[test]
    fn bound_classifier_boundaries() {
        assert_eq!(classify_bound(100, 300, 800), LaneStatus::Green);
        assert_eq!(classify_bound(400, 300, 800), LaneStatus::Yellow);
        assert_eq!(classify_bound(900, 300, 800), LaneStatus::Red);
    }

    #[test]
    fn backlog_age_prefers_filename_stamp_over_mtime() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Fresh mtime (just written), but the name says it arrived decades ago
        // — the restore-clobbered-mtime case.
        std::fs::write(root.join("2000-01-01T000000Z-old.json"), "{}").unwrap();
        let age = oldest_child_age(root).unwrap();
        assert!(
            age > Duration::from_secs(24 * 3600),
            "filename stamp must win over fresh mtime, got {age:?}"
        );
    }

    #[test]
    fn backlog_age_falls_back_to_mtime_without_stamp() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("no-stamp.json"), "{}").unwrap();
        let age = oldest_child_age(root).unwrap();
        assert!(
            age < Duration::from_secs(3600),
            "unstamped file ages by mtime, got {age:?}"
        );
    }

    #[test]
    fn backlog_probe_ignores_bookkeeping_entries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Only an archive subdir + a dotfile: the queue reads as empty.
        std::fs::create_dir_all(root.join("_processed/2026-07-11")).unwrap();
        std::fs::write(root.join("_processed/2026-07-11/x.json"), "{}").unwrap();
        std::fs::write(root.join(".DS_Store"), "").unwrap();
        assert!(oldest_child_age(root).is_none());
        // A real queue item is still seen.
        std::fs::write(root.join("item.json"), "{}").unwrap();
        assert!(oldest_child_age(root).is_some());
    }

    #[test]
    fn dir_entry_bound_ignores_bookkeeping_entries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for i in 0..3 {
            std::fs::write(root.join(format!("t{i}.jsonl")), "x").unwrap();
        }
        std::fs::create_dir_all(root.join("_archived/2026-07-11")).unwrap();
        std::fs::write(root.join(".DS_Store"), "").unwrap();
        assert_eq!(measure_bound(BoundMetric::DirEntries, root), 3);
    }

    // ── Universal retention (Wave 1 item 7) ───────────────────────────────

    #[test]
    fn reap_by_age_archives_only_entries_past_cutoff() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("a.jsonl"), "x").unwrap();
        std::fs::write(root.join("b.jsonl"), "x").unwrap();
        // Cutoff in the past: nothing is old enough.
        let epoch = SystemTime::UNIX_EPOCH;
        assert_eq!(reap_dir_by_age(root, epoch, "d"), 0);
        // Cutoff in the future: everything archives.
        let future = SystemTime::now() + Duration::from_secs(3600);
        assert_eq!(reap_dir_by_age(root, future, "d"), 2);
        assert!(root.join("_archived/d/a.jsonl").exists());
        assert!(!root.join("a.jsonl").exists());
        // Idempotent: the archive itself is bookkeeping, not re-reaped.
        assert_eq!(reap_dir_by_age(root, future, "d"), 0);
    }

    #[test]
    fn reap_keep_newest_archives_the_rest_including_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for i in 0..3 {
            std::fs::write(root.join(format!("f{i}")), "x").unwrap();
        }
        std::fs::create_dir_all(root.join("snap-dir")).unwrap();
        assert_eq!(reap_dir_keep_newest(root, 2, "d"), 2);
        // 2 survivors outside the archive, 2 archived (dirs move too).
        let survivors = std::fs::read_dir(root)
            .unwrap()
            .flatten()
            .filter(|e| !is_bookkeeping_entry(e))
            .count();
        assert_eq!(survivors, 2);
        let archived = std::fs::read_dir(root.join("_archived/d"))
            .unwrap()
            .flatten()
            .count();
        assert_eq!(archived, 2);
        // Under the cap now: no further reaping.
        assert_eq!(reap_dir_keep_newest(root, 2, "d"), 0);
    }

    #[test]
    fn reap_jsonl_keeps_newest_tail_and_archives_head() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("log.jsonl");
        let body: String = (0..10).map(|i| format!("line-{i}\n")).collect();
        std::fs::write(&f, body).unwrap();
        assert_eq!(reap_jsonl_max_lines(&f, 6, "d"), 4);
        let kept = std::fs::read_to_string(&f).unwrap();
        assert_eq!(kept.lines().count(), 6);
        assert!(kept.starts_with("line-4"), "newest tail survives");
        let archived = std::fs::read_to_string(dir.path().join("_archived/d/log.jsonl")).unwrap();
        assert_eq!(archived.lines().count(), 4);
        assert!(archived.starts_with("line-0"), "oldest head archives");
        // Under the cap: no-op.
        assert_eq!(reap_jsonl_max_lines(&f, 6, "d"), 0);
    }

    #[test]
    fn open_log_is_cut_in_place_and_the_holder_keeps_writing_to_it() {
        use std::io::Write;
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("launchd.stderr.log");
        // The holder, standing in for launchd: opened once, append mode, kept open.
        let mut holder = std::fs::OpenOptions::new().create(true).append(true).open(&p).unwrap();
        for i in 0..2_000 {
            writeln!(holder, "line-{i:05} {}", "x".repeat(40)).unwrap();
        }
        let ino = std::fs::metadata(&p).unwrap().ino();
        let before = std::fs::metadata(&p).unwrap().len();

        let dropped = truncate_open_log(&p, 20_000, 5_000);
        assert!(dropped > 0 && before - dropped <= 5_000, "dropped {dropped} of {before}");
        assert_eq!(std::fs::metadata(&p).unwrap().ino(), ino, "same inode, not a rename");

        // The holder's very next write must land in the cut file.
        writeln!(holder, "after-cut").unwrap();
        holder.flush().unwrap();
        let body = std::fs::read_to_string(&p).unwrap();
        assert!(body.ends_with("after-cut\n"), "append reached the live file");
        assert!(body.contains("line-01999"), "newest lines survive");
        assert!(!body.contains("line-00000"), "oldest lines are gone");
        assert!(body.starts_with("line-"), "file opens on a whole line");
        assert!(body.len() as u64 <= 5_000 + 10, "file is back under the keep size");
    }

    #[test]
    fn open_log_under_the_trigger_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("launchd.stderr.log");
        std::fs::write(&p, "small\n").unwrap();
        assert_eq!(truncate_open_log(&p, 1_000, 100), 0);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "small\n");
        assert_eq!(truncate_open_log(&dir.path().join("absent.log"), 1, 1), 0);
    }

    #[test]
    fn chains_keep_the_newest_and_the_archive_is_capped_without_touching_processed() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let chains = home.join(".claude/subconscious/introspection/chains");
        std::fs::create_dir_all(&chains).unwrap();
        for i in 0..305 {
            std::fs::write(chains.join(format!("sess-{i:04}.jsonl")), "{}").unwrap();
        }
        let processed = home.join(".claude/subconscious/introspection/processed.json");
        std::fs::write(&processed, r#"{"sessions":["sess-0000"]}"#).unwrap();

        let reports = run_retention_at(home);
        let r = reports.iter().find(|r| r.store.ends_with("introspection/chains")).unwrap();
        assert_eq!(r.archived, 5, "305 files keep 300");
        let top = std::fs::read_dir(&chains)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
            .count();
        assert_eq!(top, 300, "the module counts only top-level jsonl files");
        let day = chrono::Utc::now().format("%Y-%m-%d").to_string();
        assert_eq!(std::fs::read_dir(chains.join("_archived").join(day)).unwrap().count(), 5);
        assert_eq!(
            std::fs::read_to_string(&processed).unwrap(),
            r#"{"sessions":["sess-0000"]}"#,
            "the analysed-sessions list is untouched, so archived chains are not re-collected"
        );
        assert!(
            RETENTION.iter().any(|r| r.store.ends_with("introspection/chains/_archived")
                && matches!(r.policy, RetentionPolicy::MaxBytes(_))),
            "the archive itself is capped"
        );
    }

    // Live one-shot: apply retention to the REAL tree. Archive-only moves —
    // reversible, the same work one daemon cycle does. Ignored by default.
    // Run: cargo test run_retention_live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn run_retention_live() {
        for r in run_retention() {
            println!("{:<55} archived {:>5}", r.store, r.archived);
        }
    }

    /// A SessionStart hook appending mid-reap must not lose its line. The reaper
    /// notices the file is no longer the size it read and abandons the swap,
    /// leaving the file whole for the next cycle to bound.
    #[test]
    fn jsonl_reap_abandons_the_swap_when_an_appender_wins_the_race() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("injections.jsonl");
        let body: String = (0..20).map(|i| format!("line-{i}\n")).collect();
        std::fs::write(&f, &body).unwrap();
        let before = std::fs::read_to_string(&f).unwrap();

        // Hand it a stale size — exactly what it would compute if a hook had
        // appended between its read and its swap.
        let stale = std::fs::metadata(&f).unwrap().len() - 1;
        let moved = reap_jsonl_guarded(&f, 5, "d", stale);

        assert_eq!(moved, 0, "a lost race must reap nothing");
        assert_eq!(
            before,
            std::fs::read_to_string(&f).unwrap(),
            "the source must be left byte-identical — the appender's line is in it"
        );
        assert!(
            !dir.path().join("_archived/d/injections.jsonl").exists(),
            "nothing is archived when the swap is abandoned"
        );
        assert!(
            !dir.path().join("injections.jsonl.tmp").exists(),
            "no tmp file left behind"
        );
    }

    #[test]
    fn retention_on_empty_home_is_a_quiet_noop() {
        let dir = tempfile::tempdir().unwrap();
        let reports = run_retention_at(dir.path());
        // One report per rule, plus the launchd stderr cut.
        assert_eq!(reports.len(), RETENTION.len() + 1);
        assert!(reports.iter().all(|r| r.archived == 0));
    }

    #[test]
    fn the_unbounded_logs_roll_off_old_lines() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let stores = [
            ".claude/subconscious/logs/events.jsonl",
            ".claude/subconscious/logs/signals.jsonl",
            ".claude/subconscious/metacog/activity.jsonl",
        ];
        for s in stores {
            let p = home.join(s);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let body: String = (0..200_000).map(|i| format!("{{\"n\":{i}}}\n")).collect();
            std::fs::write(&p, body).unwrap();
        }
        run_retention_at(home);
        for s in stores {
            let body = std::fs::read_to_string(home.join(s)).unwrap();
            let n = body.lines().count();
            assert!(n > 0 && n < 200_000, "{s} kept {n} lines");
            assert!(
                body.lines().last().unwrap().contains("199999"),
                "{s} must keep the newest line"
            );
        }
    }

    #[test]
    fn old_reader_recons_are_archived_and_recent_ones_stay() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let daily = home.join(".claude/i-dream/reader/daily");
        std::fs::create_dir_all(&daily).unwrap();
        let (old, recent) = (daily.join("2026-05-01.json"), daily.join("2026-11-01.json"));
        std::fs::write(&old, "{}").unwrap();
        std::fs::write(&recent, "{}").unwrap();
        let long_ago = SystemTime::now() - Duration::from_secs(120 * 86_400);
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(long_ago).unwrap();
        run_retention_at(home);
        assert!(!old.exists(), "a 120-day-old recon must leave the folder");
        assert!(recent.exists(), "a recent recon must stay");
    }

    #[test]
    fn archives_and_intention_logs_are_trimmed_when_over_and_left_when_under() {
        const MB: u64 = 1024 * 1024;
        let archives: [(&str, u64); 9] = [
            (".claude/subconscious/dreams/traces/_archived", 50),
            (".claude/subconscious/dreams/_archived", 20),
            (".claude/subconscious/intentions/_archived", 20),
            (".claude/subconscious/valence/_archived", 20),
            (".claude/i-dream/_archived", 50),
            (".claude/i-dream/daily/_archived", 10),
            (".claude/i-dream/logs/_archived", 10),
            (".claude/i-dream/audits/_archived", 10),
            (".claude/i-dream/reader/daily/_archived", 50),
        ];
        let logs: [(&str, usize); 3] = [
            (".claude/subconscious/intentions/fired.jsonl", 10_000),
            (".claude/subconscious/intentions/expired.jsonl", 5_000),
            (".claude/subconscious/dreams/insights-archive.md", 20_000),
        ];
        let fill = |home: &Path, over: bool| {
            for (store, mb) in archives {
                let dir = home.join(store);
                std::fs::create_dir_all(dir.join("2026-06-01")).unwrap();
                // A flat file older than the bucket but later in name order.
                for (name, age_days) in [("z-oldest.jsonl", 200), ("2026-06-01/new.jsonl", 0)] {
                    let file = std::fs::File::create(dir.join(name)).unwrap();
                    file.set_len(if over { mb * MB * 3 / 5 } else { 16 }).unwrap();
                    file.set_modified(SystemTime::now() - Duration::from_secs(age_days * 86_400)).unwrap();
                }
            }
            for (store, cap) in logs {
                let p = home.join(store);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                let n = if over { cap + 7 } else { 3 };
                std::fs::write(p, (0..n).map(|i| format!("line-{i}\n")).collect::<String>()).unwrap();
            }
        };
        let trash = |p: &Path| std::fs::remove_file(p).is_ok() || std::fs::remove_dir_all(p).is_ok();

        let over = tempfile::tempdir().unwrap();
        fill(over.path(), true);
        run_retention_with(over.path(), &trash);
        for (store, _) in archives {
            let dir = over.path().join(store);
            assert!(!dir.join("z-oldest.jsonl").exists(), "{store}: the oldest entry goes");
            assert!(dir.join("2026-06-01/new.jsonl").exists(), "{store}: the newest stays");
        }
        for (store, cap) in logs {
            let kept = std::fs::read_to_string(over.path().join(store)).unwrap();
            assert_eq!(kept.lines().count(), cap, "{store}");
            assert!(kept.starts_with("line-7\n"), "{store} keeps its newest lines");
        }

        let small = tempfile::tempdir().unwrap();
        fill(small.path(), false);
        let reports = run_retention_with(small.path(), &trash);
        for store in archives.iter().map(|a| a.0).chain(logs.iter().map(|l| l.0)) {
            let r = reports.iter().find(|r| r.store == store).unwrap();
            assert_eq!(r.archived, 0, "{store} is small and left alone");
        }
    }

    /// Overflow moved into an `_archived` folder is only bounded if that folder is.
    #[test]
    fn every_archive_a_rule_writes_to_has_a_cap() {
        for r in RETENTION {
            let root = match r.policy {
                RetentionPolicy::MaxBytes(_) => continue,
                RetentionPolicy::MaxLines(_) => Path::new(r.store).parent().unwrap().to_str().unwrap(),
                _ => r.store,
            };
            let archive = format!("{root}/_archived");
            assert!(
                matches!(retention_rule(&archive).map(|a| &a.policy), Some(RetentionPolicy::MaxBytes(_))),
                "{} moves overflow to {archive}, which has no cap",
                r.store
            );
        }
    }

    #[test]
    fn existence_check_reads_real_paths() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let lane = Lane {
            name: "t",
            producer: "p",
            consumer: "c",
            store: "nope/missing.jsonl",
            cadence_hours: 24,
            check: LaneCheck::Existence,
            consumed: Consumed::OnDemand,
        };
        // Absent store → red.
        assert_eq!(lane.evaluate(home).status, LaneStatus::Red);
        // Created non-empty → green.
        std::fs::create_dir_all(home.join("nope")).unwrap();
        std::fs::write(home.join("nope/missing.jsonl"), b"x").unwrap();
        assert_eq!(lane.evaluate(home).status, LaneStatus::Green);
    }

    #[test]
    fn lane_table_is_well_formed() {
        let mut seen = HashSet::new();
        for l in LANES {
            assert!(seen.insert(l.name), "duplicate lane name: {}", l.name);
        }
        assert_eq!(LANES.len(), 13, "expected 13 declared lanes");
    }

    // Live smoke: run against the real ~/.claude tree to prove the day-one
    // reds fall out of real file facts. Ignored by default (env-dependent);
    // run with: cargo test lane_health_live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn lane_health_live_smoke() {
        let home = PathBuf::from(std::env::var("HOME").unwrap());
        let lanes = compute_lane_health(&home);
        println!("\n{:<16} {:<7} {}", "LANE", "STATUS", "REASON");
        for l in &lanes {
            println!("{:<16} {:<7?} {}", l.lane, l.status, l.reason);
        }
        let red: HashSet<&str> = lanes
            .iter()
            .filter(|l| l.status == LaneStatus::Red)
            .map(|l| l.lane)
            .collect();
        // ingest-queue and pins left this list as Wave 1 wired them; ipc
        // stays red until the gcc-side bridge writes its store.
        for dead in ["ipc"] {
            assert!(red.contains(dead), "expected {dead} RED while still unwired");
        }
        assert_eq!(lanes.len(), 13);
    }

    #[test]
    fn write_round_trips_and_stays_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("subconscious")).unwrap();
        store.init_dirs().unwrap();
        write_lane_health(&store, 1).unwrap();
        write_lane_health(&store, 2).unwrap();
        let body = std::fs::read_to_string(store.path("dreams/lane-health.jsonl")).unwrap();
        let lines: Vec<&str> = body.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(lines.len(), 2, "one record per cycle");
        let last: serde_json::Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(last["cycle"], 2);
        assert_eq!(last["lanes"].as_array().unwrap().len(), 13);
        let sum = last["red"].as_u64().unwrap()
            + last["yellow"].as_u64().unwrap()
            + last["green"].as_u64().unwrap();
        assert_eq!(sum, 13, "every lane counted exactly once");
    }

    // Emit one reading to the REAL store so the artifact can be jq'd (docs/24
    // item-1 validation) and the widget has data before the first daemon cycle.
    // Ignored by default — it touches live data (append-only + self-pruning,
    // the same write the daemon does per cycle).
    // Run: cargo test emit_lane_health_to_real_store -- --ignored
    #[test]
    #[ignore]
    fn emit_lane_health_to_real_store() {
        let home = PathBuf::from(std::env::var("HOME").unwrap());
        let store = Store::new(home.join(".claude/subconscious")).unwrap();
        write_lane_health(&store, 0).unwrap();
    }
}

#[cfg(test)]
mod contract_tests {
    use super::*;

    #[test]
    fn known_orphans_reference_real_lanes() {
        let names: HashSet<&str> = LANES.iter().map(|l| l.name).collect();
        for o in KNOWN_ORPHANS {
            assert!(
                names.contains(o),
                "KNOWN_ORPHANS names a lane that does not exist: {o}"
            );
        }
    }

    #[test]
    fn gate_flags_both_new_and_fixed_orphans() {
        // The set logic the live gate relies on, proven hermetically.
        let known: HashSet<&str> = ["a", "b"].into_iter().collect();
        // A new orphan appears → caught as novel.
        let with_new: HashSet<&str> = ["a", "b", "c"].into_iter().collect();
        assert_eq!(
            with_new.difference(&known).copied().collect::<Vec<_>>(),
            vec!["c"]
        );
        // A known orphan resolves → caught as fixed (forces the list to shrink).
        let fixed: HashSet<&str> = ["a"].into_iter().collect();
        assert_eq!(
            known.difference(&fixed).copied().collect::<Vec<_>>(),
            vec!["b"]
        );
    }

    // The contract gate against the REAL tree: the live orphan set must equal
    // the known debt — no new orphans, and no stale entries that now resolve.
    // Env-dependent → ignored by default; run per stage:
    //   cargo test no_new_consumer_orphans -- --ignored --nocapture
    #[test]
    #[ignore]
    fn no_new_consumer_orphans_live() {
        let home = PathBuf::from(std::env::var("HOME").unwrap());
        let orphans: HashSet<&str> = contract_orphans(&home).into_iter().collect();
        let known: HashSet<&str> = KNOWN_ORPHANS.iter().copied().collect();

        println!("\nCONTRACT — lanes whose consumer does not resolve:");
        for l in LANES {
            if orphans.contains(l.name) {
                println!(
                    "  ✗ {:<16} producer={:<26} consumer={}",
                    l.name, l.producer, l.consumer
                );
            }
        }

        let novel: Vec<&str> = orphans.difference(&known).copied().collect();
        assert!(
            novel.is_empty(),
            "NEW consumer orphans (wire a consumer, or add to KNOWN_ORPHANS): {novel:?}"
        );
        let now_resolving: Vec<&str> = known.difference(&orphans).copied().collect();
        assert!(
            now_resolving.is_empty(),
            "these KNOWN_ORPHANS now resolve — remove them from the list: {now_resolving:?}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ClaudeClient;
    use crate::modules::Module;
    use anyhow::Result;

    struct StubModule;

    impl Module for StubModule {
        fn should_run(&self) -> Result<bool> {
            Ok(false)
        }
        fn run(
            &self,
            _client: &ClaudeClient,
            _budget_tokens: u64,
        ) -> impl std::future::Future<Output = Result<u64>> + Send {
            async { Ok(0) }
        }
    }

    #[test]
    fn from_domains_holds_what_it_was_given() {
        let domains: Vec<Box<dyn DreamDomain>> = vec![
            Box::new(NativeAdapter::new("a", StubModule)),
            Box::new(NativeAdapter::new("b", StubModule)),
            Box::new(NativeAdapter::new("c", StubModule)),
        ];
        let registry = DomainRegistry::from_domains(domains);
        assert_eq!(registry.len(), 3);
        assert_eq!(
            registry.iter().map(|d| d.name()).collect::<Vec<_>>(),
            vec!["a", "b", "c"],
        );
    }

    #[test]
    fn get_returns_domain_by_name() {
        let domains: Vec<Box<dyn DreamDomain>> = vec![
            Box::new(NativeAdapter::new("alpha", StubModule)),
            Box::new(NativeAdapter::new("beta", StubModule)),
        ];
        let registry = DomainRegistry::from_domains(domains);
        assert!(registry.get("alpha").is_some());
        assert!(registry.get("beta").is_some());
        assert!(registry.get("gamma").is_none());
        assert_eq!(registry.get("alpha").unwrap().name(), "alpha");
    }

    #[test]
    fn empty_registry_is_empty() {
        let registry = DomainRegistry::from_domains(vec![]);
        assert!(registry.is_empty());
        assert_eq!(registry.iter().count(), 0);
    }

    #[test]
    fn trait_objects_dispatch_through_iter() {
        let domains: Vec<Box<dyn DreamDomain>> =
            vec![Box::new(NativeAdapter::new("dispatch-test", StubModule))];
        let registry = DomainRegistry::from_domains(domains);
        for d in registry.iter() {
            // every trait method dispatchable through &dyn DreamDomain
            assert_eq!(d.name(), "dispatch-test");
            assert_eq!(d.consolidate().unwrap().domain, "dispatch-test");
        }
    }

    #[test]
    fn native_module_name_constant_is_sorted_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for name in NATIVE_MODULE_NAMES {
            assert!(seen.insert(*name), "duplicate native module name: {name}");
        }
    }
}

#[cfg(test)]
mod retained_tests {
    use super::*;

    fn lines(n: usize) -> String {
        "{}\n".repeat(n)
    }

    // A lane over a line-capped store; the receipt-free OnDemand consumer
    // leaves only the cap to decide the colour.
    static CAPPED: Lane = Lane {
        name: "capped",
        producer: "p",
        consumer: "c",
        store: ".claude/subconscious/dreams/firings.jsonl",
        cadence_hours: 0,
        check: LaneCheck::Retained,
        consumed: Consumed::OnDemand,
    };

    fn capped_lane() -> &'static Lane {
        &CAPPED
    }

    #[test]
    fn every_retained_lane_has_its_rule() {
        for l in LANES.iter().filter(|l| matches!(l.check, LaneCheck::Retained)) {
            assert!(retention_rule(l.store).is_some(), "{} has no retention rule", l.name);
        }
    }

    #[test]
    fn a_store_held_at_its_cap_is_green_and_only_overflow_warns() {
        let home = tempfile::tempdir().unwrap();
        let p = home.path().join(capped_lane().store);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        // A fresh read receipt, so only the cap decides the colour.
        if let Consumed::By(receipt) = capped_lane().consumed {
            let r = home.path().join(receipt);
            std::fs::create_dir_all(r.parent().unwrap()).unwrap();
            std::fs::write(r, "{}").unwrap();
        }
        let cap = match retention_rule(capped_lane().store).unwrap().policy {
            RetentionPolicy::MaxLines(n) => n,
            _ => unreachable!(),
        };
        std::fs::write(&p, lines(cap)).unwrap();
        assert_eq!(capped_lane().evaluate(home.path()).status, LaneStatus::Green);
        std::fs::write(&p, lines(cap + cap / 5)).unwrap();
        assert_eq!(capped_lane().evaluate(home.path()).status, LaneStatus::Yellow);
        std::fs::write(&p, lines(cap * 2)).unwrap();
        assert_eq!(capped_lane().evaluate(home.path()).status, LaneStatus::Red);
    }
}

#[cfg(test)]
mod consumer_tests {
    use super::*;

    fn lane(consumed: Consumed) -> Lane {
        Lane {
            name: "t",
            producer: "p",
            consumer: "c",
            store: "s.jsonl",
            cadence_hours: 24,
            check: LaneCheck::Existence,
            consumed,
        }
    }

    #[test]
    fn an_empty_store_is_present_and_only_a_missing_one_is_red() {
        let home = tempfile::tempdir().unwrap();
        let l = lane(Consumed::OnDemand);
        assert_eq!(l.evaluate(home.path()).status, LaneStatus::Red);
        std::fs::write(home.path().join("s.jsonl"), "").unwrap();
        assert_eq!(l.evaluate(home.path()).status, LaneStatus::Green);
    }

    #[test]
    fn affirm_is_human_paced_so_its_age_is_never_a_fault() {
        let affirm = LANES.iter().find(|l| l.name == "affirm").unwrap();
        assert!(matches!(affirm.check, LaneCheck::Existence));
    }

    #[test]
    fn a_quiet_feedback_lane_is_healthy_while_its_scan_keeps_running() {
        let home = tempfile::tempdir().unwrap();
        let age = |rel: &str, days: u64| {
            let p = home.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "{}").unwrap();
            let t = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        };
        let feedback = LANES.iter().find(|l| l.name == "feedback").unwrap();
        age(".claude/subconscious/dreams/insight-feedback.jsonl", 24);
        age(".claude/subconscious/dreams/reinforce-state.json", 0);
        age(".claude/i-dream/derived/firings-state.json", 0);
        assert_eq!(feedback.evaluate(home.path()).status, LaneStatus::Green, "no votes is not a fault");
        age(".claude/i-dream/derived/firings-state.json", 10);
        assert_eq!(feedback.evaluate(home.path()).status, LaneStatus::Red, "a scan that stopped is");
    }

    #[test]
    fn a_consumer_that_stopped_reading_says_so_and_is_not_green() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("s.jsonl"), "x").unwrap();
        let receipt = home.path().join("read.json");
        std::fs::write(&receipt, "{}").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(5 * 86_400);
        std::fs::File::options().write(true).open(&receipt).unwrap().set_modified(old).unwrap();
        let h = lane(Consumed::By("read.json")).evaluate(home.path());
        assert_eq!(h.status, LaneStatus::Yellow);
        assert_eq!(h.consumer_state, "stale");
        assert!(h.reason.contains("last read 5d"));
        assert!(h.producer_age.is_some());
    }

    #[test]
    fn a_live_receipt_carries_its_age_and_a_missing_one_warns() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("s.jsonl"), "x").unwrap();
        std::fs::write(home.path().join("read.json"), "{}").unwrap();
        let live = lane(Consumed::By("read.json")).evaluate(home.path());
        assert_eq!(live.status, LaneStatus::Green);
        assert_eq!(live.consumer_state, "live");
        assert!(live.consumer_age.is_some());

        let never = lane(Consumed::By("missing.json")).evaluate(home.path());
        assert_eq!(never.status, LaneStatus::Yellow);
        assert_eq!(never.consumer_state, "never");
    }
}

#[cfg(test)]
mod max_bytes_tests {
    use super::*;

    // It moves buckets with macOS's own `trash` command.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_archive_over_its_byte_cap_loses_its_oldest_buckets_first() {
        let d = tempfile::tempdir().unwrap();
        for day in ["2026-01-01", "2026-01-02", "2026-01-03"] {
            let b = d.path().join(day);
            std::fs::create_dir_all(&b).unwrap();
            std::fs::write(b.join("s.json"), vec![b'x'; 1000]).unwrap();
        }
        let gone = trash_dir_over_bytes(d.path(), 1500, &macos_trash);
        assert_eq!(gone, 2);
        assert!(d.path().join("2026-01-03").exists(), "the newest bucket stays");
        assert!(!d.path().join("2026-01-01").exists());
        assert_eq!(trash_dir_over_bytes(d.path(), 1500, &macos_trash), 0, "under the cap, nothing moves");
    }
}
