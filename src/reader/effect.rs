//! Did the fixes the owner accepted, and that were then built, make their
//! mistakes rarer?
//!
//! For each problem the owner accepted on a weekly page, this counts how often
//! its mistake was recorded in the fortnight before the fix was built and in
//! the fortnight after. Accepting a fix files a proposal, and a proposal that
//! is still open has changed nothing, so an unbuilt fix is listed and never
//! judged. The after count stays empty until its fortnight has passed, so a
//! fresh fix never reads as a failure.
//!
//! A mistake that reaches the page has usually just spiked, and spikes fall
//! back without help. So a drop counts for a fix only next to how often the
//! mistakes nobody fixed dropped over the same weeks.

use super::WeeklyRun;
use super::land::{Landed, shown_fix};
use super::name::Named;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};

/// How long each side of the comparison is.
pub const WINDOW_DAYS: i64 = 14;

/// Recordings needed before acceptance for a fix to be judged.
pub const MIN_BEFORE: usize = 2;

/// Outcomes that mean the owner accepted the fix.
const ACCEPTED: [&str; 3] = ["filed", "armed", "already-filed"];

/// One accepted fix and its mistake counts either side of the acceptance.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FixEffect {
    pub title: String,
    /// The recorded-mistake names this problem was made of.
    pub slugs: Vec<String>,
    /// When the owner accepted it.
    pub accepted: DateTime<Utc>,
    /// When the fix was built: the day its proposal was marked done, or the
    /// acceptance itself for a hook armed on the spot. `None` while unbuilt.
    pub built: Option<DateTime<Utc>>,
    /// Recordings in the window before it was built (before the acceptance,
    /// for an unbuilt fix).
    pub before: usize,
    /// `None` until the fix is built and a full window has passed since.
    pub after: Option<usize>,
    /// Recordings in the newest window, so a mistake that came back after its
    /// fix was judged still shows. `None` whenever `after` is.
    pub lately: Option<usize>,
}

/// When each done proposal was marked done, by proposal id. A later row for
/// the same id wins, since the file is rewritten as proposals change state.
pub(crate) fn built_dates(proposals: &str) -> HashMap<String, DateTime<Utc>> {
    let mut out = HashMap::new();
    for v in proposals.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()) {
        let Some(id) = v.get("id").and_then(|x| x.as_str()) else { continue };
        // Older done rows carry no decision time. Their last update is the
        // closest record of when the work finished; the filing day is a last
        // resort and reads early.
        let stamp = |x: &serde_json::Value| x.as_str().and_then(|t| t.parse::<DateTime<Utc>>().ok());
        let when = v
            .get("decided_ts")
            .and_then(stamp)
            .or_else(|| v.get("updates")?.as_array()?.iter().filter_map(|u| stamp(u.get("ts")?)).max())
            .or_else(|| v.get("ts").and_then(stamp));
        match (v.get("status").and_then(|s| s.as_str()), when) {
            (Some("done"), Some(t)) => out.insert(id.to_string(), t),
            _ => out.remove(id),
        };
    }
    out
}

/// What each proposal asks for, by id: its description, and the notes added
/// while it was open.
pub(crate) fn proposal_bodies(proposals: &str) -> HashMap<String, String> {
    proposals
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| {
            let notes = v.get("updates").and_then(|u| u.as_array()).into_iter().flatten();
            let notes = notes.filter_map(|u| u.get("note")?.as_str());
            let text = std::iter::once(v.get("body")?.as_str()?).chain(notes).collect::<Vec<_>>().join("\n");
            Some((v.get("id")?.as_str()?.to_string(), text))
        })
        .collect()
}

/// Whether the proposal a landing names asks for the text the owner accepted.
/// A later sighting filed onto an older proposal leaves that proposal's own
/// change in place, so closing it builds something else.
pub(crate) fn holds_accepted(landed: &Landed, items: &[Named], bodies: &HashMap<String, String>) -> bool {
    let item = items.iter().find(|n| n.cluster == landed.cluster);
    // Landings from before the text was stored read it from the run's item.
    let texts: Vec<&str> = match &landed.accepted {
        Some(t) => vec![t.as_str()],
        None => item
            .map(|n| [shown_fix(n), n.proposal.as_ref().map_or("", |p| p.change.as_str())].to_vec())
            .unwrap_or_default(),
    };
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let texts: Vec<String> = texts.into_iter().map(squash).filter(|t| !t.is_empty()).collect();
    // With no text on record there is nothing to hold the proposal to.
    texts.is_empty()
        || landed
            .detail
            .as_ref()
            .and_then(|id| bodies.get(id))
            .is_some_and(|body| texts.iter().any(|t| squash(body).contains(t)))
}

impl FixEffect {
    /// True when the window has passed and the mistake came up less often.
    pub fn moved(&self) -> Option<bool> {
        self.after.map(|after| after < self.before)
    }

    /// True when the mistake came up less often after the fix and has not
    /// since returned to its old rate.
    pub fn held(&self) -> bool {
        self.moved() == Some(true) && self.lately.is_none_or(|n| n < self.before)
    }

    /// True when the window has passed and the mistake was a real repeat
    /// beforehand. A single recording before is usually the one that put the
    /// problem on the page, so its absence afterwards says nothing.
    pub fn judgeable(&self) -> bool {
        self.built.is_some() && self.after.is_some() && self.before >= MIN_BEFORE
    }
}

/// How often a mistake nobody fixed fell back on its own: the figure a fixed
/// mistake's drop has to beat before it means anything.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Unfixed {
    /// Fortnights that opened on a mistake recorded at least `MIN_BEFORE` times.
    pub judged: usize,
    /// Those where it was recorded less in the fortnight after.
    pub dropped: usize,
}

/// How far apart fixed and unfixed mistakes must fall before the difference
/// says anything. The menu bar app draws its line at the same place.
pub const CLEAR_GAIN: f64 = 0.15;

/// How much more often a fixed mistake dropped than an unfixed one, from -1 to
/// 1. `None` until there is one of each to compare.
pub fn gain(effects: &[FixEffect], unfixed: &Unfixed) -> Option<f64> {
    let judged = effects.iter().filter(|f| f.judgeable()).count();
    let dropped = effects.iter().filter(|f| f.judgeable() && f.moved() == Some(true)).count();
    (judged > 0 && unfixed.judged > 0)
        .then(|| dropped as f64 / judged as f64 - unfixed.dropped as f64 / unfixed.judged as f64)
}

/// The same before-and-after test as a fix gets, over the last sixteen weeks,
/// for each mistake in any fortnight no built fix touched.
pub fn unfixed(effects: &[FixEffect], atone_log: &str, now: DateTime<Utc>) -> Unfixed {
    let window = Duration::days(WINDOW_DAYS);
    let mut recorded: HashMap<String, Vec<DateTime<Utc>>> = HashMap::new();
    for v in atone_log.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()) {
        let text = |k: &str| v.get(k).and_then(|x| x.as_str());
        if let (Some(slug), Some(ts)) = (text("slug"), text("ts").and_then(|t| t.parse().ok())) {
            recorded.entry(slug.to_string()).or_default().push(ts);
        }
    }
    let mut out = Unfixed::default();
    for (slug, times) in &recorded {
        for step in 1..=7 {
            let at = now - window * step;
            let touched = effects.iter().filter(|f| f.slugs.contains(slug)).filter_map(|f| f.built);
            if touched.into_iter().any(|b| b - window < at + window && b + window > at - window) {
                continue;
            }
            let count = |from: DateTime<Utc>, to: DateTime<Utc>| times.iter().filter(|t| **t >= from && **t < to).count();
            let before = count(at - window, at);
            if before >= MIN_BEFORE {
                out.judged += 1;
                out.dropped += usize::from(count(at, at + window) < before);
            }
        }
    }
    out
}

/// Every accepted fix across `runs`, oldest acceptance first. A problem
/// accepted again in a later week counts once, from its first acceptance.
/// `proposals` is the body of the proposals file, which says what was built.
pub fn fix_effects(runs: &[WeeklyRun], atone_log: &str, proposals: &str, now: DateTime<Utc>) -> Vec<FixEffect> {
    let built_of = built_dates(proposals);
    let bodies = proposal_bodies(proposals);
    let mut slug_of: HashMap<String, String> = HashMap::new();
    let mut recorded: Vec<(String, DateTime<Utc>)> = vec![];
    for v in atone_log.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()) {
        let (Some(id), Some(slug), Some(ts)) = (
            v.get("id").and_then(|x| x.as_str()),
            v.get("slug").and_then(|x| x.as_str()),
            v.get("ts").and_then(|x| x.as_str()).and_then(|t| t.parse::<DateTime<Utc>>().ok()),
        ) else {
            continue;
        };
        slug_of.insert(id.to_string(), slug.to_string());
        recorded.push((slug.to_string(), ts));
    }

    let window = Duration::days(WINDOW_DAYS);
    let mut seen: BTreeSet<Vec<String>> = BTreeSet::new();
    let mut landings: Vec<(&Landed, &WeeklyRun)> = runs
        .iter()
        .flat_map(|r| r.landed.iter().map(move |l| (l, r)))
        .filter(|(l, _)| ACCEPTED.contains(&l.outcome.as_str()))
        .collect();
    let built_at = |(l, run): &(&Landed, &WeeklyRun)| match l.outcome.as_str() {
        "armed" => Some(l.ts),
        _ if holds_accepted(l, &run.items, &bodies) => l.detail.as_ref().and_then(|id| built_of.get(id)).copied(),
        _ => None,
    };
    // A problem accepted twice counts once. The acceptance that was built
    // comes first, so an earlier one left unbuilt cannot hide it.
    landings.sort_by_key(|pair| (built_at(pair).is_none(), pair.0.ts));

    let mut out = vec![];
    for (landed, run) in landings {
        let Some(cluster) = run.forwarded.iter().find(|c| c.id == landed.cluster) else {
            continue;
        };
        let slugs: Vec<String> = cluster
            .evidence
            .iter()
            .filter_map(|e| e.strip_prefix("atone:"))
            .filter_map(|id| slug_of.get(id).cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if slugs.is_empty() || !seen.insert(slugs.clone()) {
            continue;
        }
        let count = |from: DateTime<Utc>, to: DateTime<Utc>| {
            recorded.iter().filter(|(s, ts)| slugs.contains(s) && *ts >= from && *ts < to).count()
        };
        let built = built_at(&(landed, run));
        let at = built.unwrap_or(landed.ts);
        let ripe = built.filter(|b| now >= *b + window);
        out.push(FixEffect {
            title: landed.title.clone(),
            before: count(at - window, at),
            after: ripe.map(|b| count(b, b + window)),
            lately: ripe.map(|_| count(now - window, now)),
            slugs,
            accepted: landed.ts,
            built,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::join::Cluster;

    fn event(id: &str, slug: &str, ts: &str) -> String {
        format!(r#"{{"id":"{id}","slug":"{slug}","ts":"{ts}"}}"#)
    }

    fn run_with(cluster: &str, evidence: &[&str], outcome: &str, at: &str) -> WeeklyRun {
        let mut run: WeeklyRun = serde_json::from_str(
            r#"{"week":"2026w43","at":null,"forwarded":[],"named":{"items":[],"rejected":[],"dropped_ids":0},"items":[]}"#,
        )
        .unwrap();
        let c: Cluster = serde_json::from_value(serde_json::json!({
            "id": cluster, "kind": "repeat", "key": "k", "summary": "s",
            "evidence": evidence, "domains": ["atone"], "provenances": ["human"],
            "first_ts": at, "last_ts": at, "score": 1.0
        }))
        .unwrap();
        run.forwarded.push(c);
        run.landed.push(Landed {
            cluster: cluster.into(),
            title: "Prose without a voice pass".into(),
            outcome: outcome.into(),
            detail: Some(format!("p-{cluster}")),
            ts: at.parse().unwrap(),
            accepted: None,
            proposal_status: None,
        });
        run
    }

    /// A proposals-file row for the fix filed from `cluster`.
    fn proposal(cluster: &str, status: &str, decided: &str) -> String {
        format!(r#"{{"id":"p-{cluster}","ts":"2026-10-01T00:00:00Z","status":"{status}","decided_ts":"{decided}"}}"#)
    }

    #[test]
    fn an_unfixed_mistake_is_judged_by_the_same_test_and_a_fixed_one_is_left_out() {
        let now: DateTime<Utc> = "2026-11-20T00:00:00Z".parse().unwrap();
        let ago = |d: i64| (now - Duration::days(d)).to_rfc3339();
        let row = |slug: &str, d: i64| serde_json::json!({"id": format!("{slug}{d}"), "slug": slug, "ts": ago(d)}).to_string();
        // Twice, then once: a drop. Twice, then twice: not one.
        let log = [row("a", 20), row("a", 21), row("a", 5), row("b", 20), row("b", 21), row("b", 5), row("b", 6)].join("\n");
        assert_eq!(unfixed(&[], &log, now), Unfixed { judged: 2, dropped: 1 });
        let fixed = FixEffect {
            title: "t".into(), slugs: vec!["a".into()], accepted: now - Duration::days(15),
            built: Some(now - Duration::days(15)), before: 2, after: Some(1), lately: Some(1),
        };
        assert_eq!(unfixed(&[fixed], &log, now), Unfixed { judged: 1, dropped: 0 });
    }

    #[test]
    fn a_mistake_back_at_its_old_rate_means_the_fix_did_not_hold() {
        let log = |late: &str| {
            [
                event("a", "ai-smell", "2026-10-10T00:00:00Z"),
                event("b", "ai-smell", "2026-10-15T00:00:00Z"),
                event("c", "ai-smell", "2026-12-01T00:00:00Z"),
                event("d", "ai-smell", late),
            ]
            .join("\n")
        };
        let runs = [run_with("c-1", &["atone:a"], "filed", "2026-10-21T00:00:00Z")];
        let done = proposal("c-1", "done", "2026-10-21T00:00:00Z");
        let now: DateTime<Utc> = "2026-12-05T00:00:00Z".parse().unwrap();
        let back = &fix_effects(&runs, &log("2026-12-02T00:00:00Z"), &done, now)[0];
        assert_eq!((back.before, back.after, back.lately), (2, Some(0), Some(2)));
        assert_eq!((back.moved(), back.held()), (Some(true), false));
        assert!(fix_effects(&runs, &log("2026-11-10T00:00:00Z"), &done, now)[0].held(), "one since is still fewer");
    }

    #[test]
    fn an_accepted_fix_that_was_never_built_is_not_judged() {
        let log = [
            event("a", "ai-smell", "2026-10-10T00:00:00Z"),
            event("b", "ai-smell", "2026-10-15T00:00:00Z"),
        ]
        .join("\n");
        let runs = [run_with("c-1", &["atone:a"], "filed", "2026-10-21T00:00:00Z")];
        let now: DateTime<Utc> = "2026-11-20T00:00:00Z".parse().unwrap();
        let open = proposal("c-1", "open", "2026-10-22T00:00:00Z");
        let fx = fix_effects(&runs, &log, &open, now);
        assert_eq!((fx[0].built, fx[0].after), (None, None), "a proposal still open built nothing");
        assert!(!fx[0].judgeable(), "two recordings before, and still not judged");
        let rejected = proposal("c-1", "rejected", "2026-10-22T00:00:00Z");
        assert!(!fix_effects(&runs, &log, &rejected, now)[0].judgeable(), "a rejected proposal built nothing either");
        let done = proposal("c-1", "done", "2026-10-22T00:00:00Z");
        assert!(fix_effects(&runs, &log, &done, now)[0].judgeable(), "the same fix is judged once it is built");
    }

    /// propose.sh can file an accepted fix as one more sighting on an older
    /// proposal, which then says nothing about the change the owner read.
    #[test]
    fn a_fix_merged_into_a_proposal_for_another_change_is_not_built_when_that_closes() {
        let log = [
            event("a", "ai-smell", "2026-10-10T00:00:00Z"),
            event("b", "ai-smell", "2026-10-15T00:00:00Z"),
        ]
        .join("\n");
        let mut run = run_with("c-1", &["atone:a"], "filed", "2026-10-21T00:00:00Z");
        run.items = vec![crate::reader::name::Named {
            cluster: "c-1".into(),
            fix: "Check the prose of every PR body.".into(),
            ..Default::default()
        }];
        let row = |body: &str| {
            serde_json::json!({
                "id": "p-c-1", "status": "done", "decided_ts": "2026-10-22T00:00:00Z", "body": body,
                "updates": [{"ts": "2026-10-21T00:00:00Z", "note": "evidence +1: Prose without a voice pass"}],
            })
            .to_string()
        };
        let now: DateTime<Utc> = "2026-11-20T00:00:00Z".parse().unwrap();
        let judged = |body: &str| {
            let fx = fix_effects(std::slice::from_ref(&run), &log, &row(body), now);
            let reviewed = crate::consolidation::yield_slo::reader_outcomes(std::slice::from_ref(&run), &row(body), &[], now);
            let mut shown = run.clone();
            crate::reader::attach_proposal_status(&mut shown, &row(body));
            (fx[0].built.is_some(), reviewed[0].applied, shown.landed[0].proposal_status.clone().unwrap())
        };
        assert_eq!(judged("Lower the gate's threshold."), (false, 0, "done for another change".to_string()));
        let own = "why\n\nTarget: x\nChange: Check the prose of\nevery PR body.\n\nFound by the reader";
        assert_eq!(judged(own), (true, 1, "done".to_string()));
        run.landed[0].accepted = Some("A wording the run no longer holds.".into());
        let kept = fix_effects(std::slice::from_ref(&run), &log, &row("Change: A wording the run no longer holds."), now);
        assert!(kept[0].built.is_some(), "the text stored with the landing is the one that counts");
    }

    #[test]
    fn a_later_acceptance_that_was_built_is_judged_over_an_earlier_one_that_was_not() {
        let log = [
            event("a", "ai-smell", "2026-10-24T00:00:00Z"),
            event("b", "ai-smell", "2026-10-26T00:00:00Z"),
        ]
        .join("\n");
        let runs = [
            run_with("c-1", &["atone:a"], "filed", "2026-10-21T00:00:00Z"),
            run_with("c-2", &["atone:a"], "filed", "2026-10-28T00:00:00Z"),
        ];
        let props = [proposal("c-1", "open", "2026-10-21T00:00:00Z"), proposal("c-2", "done", "2026-10-29T00:00:00Z")].join("\n");
        let fx = fix_effects(&runs, &log, &props, "2026-11-20T00:00:00Z".parse().unwrap());
        assert_eq!(fx.len(), 1, "one problem, counted once");
        assert_eq!(fx[0].built, Some("2026-10-29T00:00:00Z".parse().unwrap()), "the built acceptance is the one judged");
        assert!(fx[0].judgeable());
    }

    #[test]
    fn a_done_proposal_with_no_decision_time_is_dated_by_its_last_update() {
        let row = r#"{"id":"p-c-1","ts":"2026-10-01T00:00:00Z","status":"done","updates":[{"ts":"2026-10-05T00:00:00Z"},{"ts":"2026-10-30T00:00:00Z"}]}"#;
        assert_eq!(built_dates(row).get("p-c-1"), Some(&"2026-10-30T00:00:00Z".parse().unwrap()));
        let bare = r#"{"id":"p-c-1","ts":"2026-10-01T00:00:00Z","status":"done"}"#;
        assert_eq!(built_dates(bare).get("p-c-1"), Some(&"2026-10-01T00:00:00Z".parse().unwrap()), "the filing day is the last resort");
    }

    #[test]
    fn the_windows_sit_either_side_of_the_build_not_the_acceptance() {
        let log = [
            event("a", "ai-smell", "2026-10-10T00:00:00Z"),
            event("b", "ai-smell", "2026-10-25T00:00:00Z"),
            event("c", "ai-smell", "2026-10-28T00:00:00Z"),
            event("d", "ai-smell", "2026-11-05T00:00:00Z"),
        ]
        .join("\n");
        let runs = [run_with("c-1", &["atone:a"], "filed", "2026-10-21T00:00:00Z")];
        let built = proposal("c-1", "done", "2026-11-01T00:00:00Z");
        let fx = fix_effects(&runs, &log, &built, "2026-11-20T00:00:00Z".parse().unwrap());
        assert_eq!(fx[0].built, Some("2026-11-01T00:00:00Z".parse().unwrap()));
        assert_eq!((fx[0].before, fx[0].after), (2, Some(1)), "b and c fall before the build, d after");
    }

    #[test]
    fn counts_the_mistake_either_side_of_the_acceptance() {
        let log = [
            event("a", "ai-smell", "2026-10-10T00:00:00Z"),
            event("b", "ai-smell", "2026-10-15T00:00:00Z"),
            event("c", "ai-smell", "2026-10-25T00:00:00Z"),
            event("d", "other", "2026-10-25T00:00:00Z"),
            event("e", "ai-smell", "2026-11-20T00:00:00Z"),
        ]
        .join("\n");
        let runs = [run_with("c-1", &["atone:a", "proposals:p"], "filed", "2026-10-21T00:00:00Z")];
        let now: DateTime<Utc> = "2026-11-10T00:00:00Z".parse().unwrap();
        let fx = fix_effects(&runs, &log, &proposal("c-1", "done", "2026-10-21T00:00:00Z"), now);
        assert_eq!(fx.len(), 1);
        assert_eq!(fx[0].slugs, vec!["ai-smell".to_string()]);
        assert_eq!((fx[0].before, fx[0].after), (2, Some(1)));
        assert_eq!(fx[0].moved(), Some(true));
    }

    #[test]
    fn a_fix_younger_than_the_window_has_no_after_count() {
        let log = event("a", "ai-smell", "2026-11-01T00:00:00Z");
        let runs = [run_with("c-1", &["atone:a"], "armed", "2026-11-05T00:00:00Z")];
        let fx = fix_effects(&runs, &log, "", "2026-11-10T00:00:00Z".parse().unwrap());
        assert_eq!(fx[0].built, Some("2026-11-05T00:00:00Z".parse().unwrap()), "an armed hook is built on the spot");
        assert_eq!(fx[0].after, None);
        assert_eq!(fx[0].moved(), None);
    }

    #[test]
    fn declined_and_noted_items_are_not_fixes() {
        let log = event("a", "ai-smell", "2026-10-10T00:00:00Z");
        let runs = [
            run_with("c-1", &["atone:a"], "declined", "2026-10-21T00:00:00Z"),
            run_with("c-2", &["atone:a"], "noted", "2026-10-21T00:00:00Z"),
        ];
        assert!(fix_effects(&runs, &log, "", "2026-11-10T00:00:00Z".parse().unwrap()).is_empty());
    }

    #[test]
    fn a_problem_accepted_twice_counts_from_its_first_acceptance() {
        let log = event("a", "ai-smell", "2026-10-10T00:00:00Z");
        let runs = [
            run_with("c-2", &["atone:a"], "already-filed", "2026-10-28T00:00:00Z"),
            run_with("c-1", &["atone:a"], "filed", "2026-10-21T00:00:00Z"),
        ];
        let fx = fix_effects(&runs, &log, "", "2026-11-20T00:00:00Z".parse().unwrap());
        assert_eq!(fx.len(), 1);
        assert_eq!(fx[0].accepted, "2026-10-21T00:00:00Z".parse::<DateTime<Utc>>().unwrap());
    }

    #[test]
    fn a_count_that_held_or_rose_did_not_move() {
        let log = [
            event("a", "ai-smell", "2026-10-15T00:00:00Z"),
            event("b", "ai-smell", "2026-10-25T00:00:00Z"),
            event("c", "ai-smell", "2026-10-26T00:00:00Z"),
        ]
        .join("\n");
        let runs = [run_with("c-1", &["atone:a"], "filed", "2026-10-21T00:00:00Z")];
        let fx = fix_effects(&runs, &log, &proposal("c-1", "done", "2026-10-21T00:00:00Z"), "2026-11-10T00:00:00Z".parse().unwrap());
        assert_eq!(fx[0].moved(), Some(false));
        assert!(!fx[0].judgeable(), "one recording before is not a repeat");
    }
}
