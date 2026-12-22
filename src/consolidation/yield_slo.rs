//! Graduation-yield SLO (docs/25 item 14) — activity is not yield.
//!
//! The system can run every night and graduate nothing, and nobody notices
//! until a human feels the waste. This module makes low yield trip an
//! automatic mode change instead of a vibe: when the fraction of surfaced
//! candidates that actually land as applied changes stays under the floor for
//! two consecutive reviews, WAKE enters maintenance mode — it stops promoting
//! new candidates and only gates what already exists. It spends less while
//! yield is low, rather than more.
//!
//! A weekly review is judged on what was built, not on what was filed. Its
//! outcome is worked out from the review's own record and the backlog each
//! time, and only once the review is `JUDGE_AFTER_DAYS` old, so a fresh
//! review whose fixes nobody has had time to build never reads as a failure.
//! Older reviews, from the retired audit and manual flows, are read as they
//! were written to the outcome ledger (`dreams/review-outcomes.jsonl`).
//!
//! This module is the single writer of `dreams/yield-state.json`, recomputed
//! on every WAKE, so recovery (a review at or above the floor) clears
//! maintenance with no separate exit path to get wrong.

use crate::store::Store;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Yield below this fraction counts as a low review.
pub const YIELD_FLOOR: f64 = 0.15;
/// How many consecutive low reviews trip maintenance mode.
pub const CONSECUTIVE_LOW: usize = 2;
/// In maintenance mode, only candidates at or above this confidence promote —
/// the "clear, evidence-backed correction always gets through" bypass. Domain
/// provenance (atone-specific bypass) is deferred: associations do not carry
/// their source domain yet.
pub const MAINTENANCE_BYPASS_CONFIDENCE: f64 = 0.9;

/// How long a weekly review's fixes are given to be built before the review
/// is judged.
pub const JUDGE_AFTER_DAYS: i64 = 14;
/// Ledger rows the weekly reader wrote at answer time, when filing a
/// proposal counted as acting. They are superseded by the built count.
const READER_SOURCE: &str = "idream-reader";

const OUTCOMES_PATH: &str = "dreams/review-outcomes.jsonl";
const STATE_PATH: &str = "dreams/yield-state.json";

/// One review's result: how many candidates were surfaced, how many landed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewOutcome {
    pub ts: DateTime<Utc>,
    pub surfaced: usize,
    pub applied: usize,
    /// "audit-run" (interactive) or "manual-review" (the seeded weekly flow).
    pub source: String,
}

impl ReviewOutcome {
    /// applied / surfaced, clamped to 1.0. Only meaningful when the review
    /// surfaced anything; callers filter zero-surfaced outcomes out before
    /// judging yield. The clamp bounds a free-hand manual line that claims
    /// more applied than surfaced — a writer error that shouldn't be able to
    /// inflate the recovery signal past "everything landed".
    pub fn yield_fraction(&self) -> f64 {
        if self.surfaced == 0 {
            0.0
        } else {
            (self.applied as f64 / self.surfaced as f64).min(1.0)
        }
    }
}

/// Read the outcome ledger tolerantly, line by line: a malformed line (a
/// hand-written manual-review entry with a bad ts, a torn write) costs only
/// itself, never the history around it. `Store::read_jsonl` propagates the
/// FIRST parse error and would silently zero the whole ledger through
/// `unwrap_or_default` — which reads as "no history" and clears maintenance
/// mode on data corruption (validation finding 2026-07-13, HIGH). Mirrors
/// `reinforce::read_feedback`'s tolerant style.
fn read_outcomes(store: &Store) -> Vec<ReviewOutcome> {
    let Ok(body) = std::fs::read_to_string(store.path(OUTCOMES_PATH)) else {
        return Vec::new();
    };
    body.lines()
        .filter_map(|l| serde_json::from_str::<ReviewOutcome>(l.trim()).ok())
        .collect()
}

/// The current SLO verdict, persisted for dashboards and the metrics hook.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct YieldState {
    /// True while the last `CONSECUTIVE_LOW` judged reviews were all under
    /// the floor — WAKE promotes only bypass-confidence candidates.
    pub maintenance: bool,
    /// Yield of the most recent judged review, if any exist.
    pub latest_yield: Option<f64>,
    /// Yields of the reviews the verdict was judged on, oldest first.
    pub judged_window: Vec<f64>,
    /// Total judged (surfaced > 0) reviews in the ledger.
    pub reviews_counted: usize,
    pub updated_at: Option<DateTime<Utc>>,
}

/// What each weekly review led to, counting only what was built: a proposal
/// marked done, a hook armed on the spot, or a gate change that was applied.
/// A review younger than `JUDGE_AFTER_DAYS` is left out. `proposals` is the
/// body of the proposals file; `built_gates` holds the ids of built gate
/// changes.
pub fn reader_outcomes(
    runs: &[crate::reader::WeeklyRun],
    proposals: &str,
    built_gates: &[String],
    now: DateTime<Utc>,
) -> Vec<ReviewOutcome> {
    let built = crate::reader::effect::built_dates(proposals);
    let bodies = crate::reader::effect::proposal_bodies(proposals);
    let mut out: Vec<ReviewOutcome> = runs
        .iter()
        .filter_map(|run| {
            let answered = run.landed.iter().map(|l| l.ts).min()?;
            if now < answered + chrono::Duration::days(JUDGE_AFTER_DAYS) {
                return None;
            }
            let applied = run
                .landed
                .iter()
                .filter(|l| match (l.outcome.as_str(), l.detail.as_ref()) {
                    ("armed", _) => true,
                    ("filed" | "already-filed", Some(id)) => {
                        built.contains_key(id) && crate::reader::effect::holds_accepted(l, &run.items, &bodies)
                    }
                    ("gate-accepted", Some(id)) => built_gates.contains(id),
                    _ => false,
                })
                .count();
            Some(ReviewOutcome {
                ts: answered,
                surfaced: run.items.len() + run.gates.len(),
                applied,
                source: READER_SOURCE.to_string(),
            })
        })
        .collect();
    out.sort_by_key(|o| o.ts);
    out
}

/// The weekly reviews on this machine, judged on what was built.
#[cfg(not(test))]
fn live_reader_outcomes(now: DateTime<Utc>) -> Vec<ReviewOutcome> {
    let Some(home) = dirs::home_dir() else { return Vec::new() };
    let proposals = std::fs::read_to_string(home.join(".claude/proposals.jsonl")).unwrap_or_default();
    let built_gates: Vec<String> = crate::reader::gate::load_all(&home.join(".claude/i-dream/gate-changes"))
        .into_iter()
        .filter(|g| g.state == "built")
        .map(|g| g.id)
        .collect();
    reader_outcomes(&crate::reader::all_runs(), &proposals, &built_gates, now)
}

/// In tests the weekly reviews are whatever the test passes to
/// `evaluate_with`, never the reviews of the machine the suite runs on.
#[cfg(test)]
fn live_reader_outcomes(_now: DateTime<Utc>) -> Vec<ReviewOutcome> {
    Vec::new()
}

/// Record one review's outcome as it stood when written. Only the retired
/// audit and manual flows wrote these; the tests still do.
#[cfg(test)]
pub fn record_review_outcome(
    store: &Store,
    surfaced: usize,
    applied: usize,
    source: &str,
) -> anyhow::Result<()> {
    store.append_jsonl(
        OUTCOMES_PATH,
        &ReviewOutcome {
            ts: Utc::now(),
            surfaced,
            applied,
            source: source.to_string(),
        },
    )
}

/// Recompute the SLO verdict from the ledger and persist it. Zero-surfaced
/// reviews carry no yield signal and are skipped. Fewer than
/// `CONSECUTIVE_LOW` judged reviews can never trip maintenance — the SLO
/// starts pessimism only once it has enough history to mean something.
pub fn evaluate(store: &Store) -> YieldState {
    evaluate_with(store, live_reader_outcomes(Utc::now()))
}

/// As `evaluate`, with the weekly reviews' outcomes passed in.
pub fn evaluate_with(store: &Store, reader: Vec<ReviewOutcome>) -> YieldState {
    let mut outcomes: Vec<ReviewOutcome> =
        read_outcomes(store).into_iter().filter(|o| o.source != READER_SOURCE).collect();
    outcomes.extend(reader);
    outcomes.sort_by_key(|o| o.ts);
    let judged: Vec<&ReviewOutcome> = outcomes.iter().filter(|o| o.surfaced > 0).collect();

    let window: Vec<f64> = judged
        .iter()
        .rev()
        .take(CONSECUTIVE_LOW)
        .rev()
        .map(|o| o.yield_fraction())
        .collect();
    let maintenance =
        window.len() >= CONSECUTIVE_LOW && window.iter().all(|y| *y < YIELD_FLOOR);

    let state = YieldState {
        maintenance,
        latest_yield: window.last().copied(),
        judged_window: window,
        reviews_counted: judged.len(),
        updated_at: Some(Utc::now()),
    };
    // Best-effort persist: the verdict is recomputed every WAKE, so a failed
    // write costs one cycle of dashboard staleness, never correctness.
    let _ = store.write_json(STATE_PATH, &state);
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_with_outcomes(outcomes: &[(usize, usize)]) -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("subconscious")).unwrap();
        store.init_dirs().unwrap();
        for (surfaced, applied) in outcomes {
            record_review_outcome(&store, *surfaced, *applied, "test").unwrap();
        }
        (dir, store)
    }

    fn now() -> DateTime<Utc> {
        "2026-11-23T00:00:00Z".parse().unwrap()
    }

    /// A weekly review answered `days_ago`, showing as many findings as it
    /// has `landed` rows, each row an outcome and the id it points at.
    fn review(days_ago: i64, landed: &[(&str, &str)]) -> crate::reader::WeeklyRun {
        let ts = now() - chrono::Duration::days(days_ago);
        let mut run = crate::reader::WeeklyRun { week: format!("w-{days_ago}"), ..Default::default() };
        for (i, (outcome, id)) in landed.iter().enumerate() {
            run.items.push(
                serde_json::from_value(serde_json::json!({"cluster": format!("c{i}"), "kind": "repeat", "title": "t"}))
                    .unwrap(),
            );
            run.landed.push(crate::reader::land::Landed {
                cluster: format!("c{i}"),
                title: "t".into(),
                outcome: outcome.to_string(),
                detail: Some(id.to_string()),
                ts,
                accepted: None,
                proposal_status: None,
            });
        }
        run
    }

    fn proposal(id: &str, status: &str) -> String {
        format!(r#"{{"id":"{id}","ts":"2026-10-01T00:00:00Z","status":"{status}","decided_ts":"2026-11-01T00:00:00Z"}}"#)
    }

    #[test]
    fn filing_a_fix_is_not_yield_until_it_is_built() {
        let runs = [
            review(40, &[("filed", "p1"), ("filed", "p2"), ("already-filed", "p1")]),
            review(20, &[("filed", "p3"), ("filed", "p4")]),
        ];
        let open = ["p1", "p2", "p3", "p4"].map(|id| proposal(id, "open")).join("\n");
        let outcomes = reader_outcomes(&runs, &open, &[], now());
        assert_eq!(outcomes.iter().map(|o| (o.surfaced, o.applied)).collect::<Vec<_>>(), vec![(3, 0), (2, 0)]);
        let (_d, store) = store_with_outcomes(&[]);
        assert!(evaluate_with(&store, outcomes).maintenance, "two reviews that built nothing trip the brake");

        let built = [proposal("p1", "done"), proposal("p2", "open"), proposal("p3", "done"), proposal("p4", "open")].join("\n");
        let outcomes = reader_outcomes(&runs, &built, &[], now());
        assert_eq!(outcomes.iter().map(|o| o.applied).collect::<Vec<_>>(), vec![2, 1]);
        assert!(!evaluate_with(&store, outcomes).maintenance);
    }

    #[test]
    fn a_review_is_not_judged_before_its_fixes_could_be_built() {
        let runs = [review(JUDGE_AFTER_DAYS - 1, &[("filed", "p1")]), review(JUDGE_AFTER_DAYS, &[("filed", "p2")])];
        let outcomes = reader_outcomes(&runs, "", &[], now());
        assert_eq!(outcomes.len(), 1, "only the review that has had its fortnight");
        assert_eq!(outcomes[0].ts, now() - chrono::Duration::days(JUDGE_AFTER_DAYS));
    }

    #[test]
    fn an_armed_hook_and_a_built_gate_change_count_as_built() {
        let runs = [review(30, &[("armed", "~/.claude/.no-x"), ("gate-accepted", "gate-a"), ("gate-accepted", "gate-b"), ("noted", "")])];
        let outcomes = reader_outcomes(&runs, "", &["gate-a".to_string()], now());
        assert_eq!((outcomes[0].surfaced, outcomes[0].applied), (4, 2));
    }

    #[test]
    fn a_row_written_when_filing_counted_cannot_clear_the_brake() {
        // The ledger still holds rows from when the weekly reader scored a
        // filed proposal as acted on: every one of them reads as full yield.
        let (_d, store) = store_with_outcomes(&[]);
        for _ in 0..2 {
            record_review_outcome(&store, 7, 7, READER_SOURCE).unwrap();
        }
        let runs = [review(40, &[("filed", "p1")]), review(20, &[("filed", "p2")])];
        let state = evaluate_with(&store, reader_outcomes(&runs, "", &[], now()));
        assert!(state.maintenance);
        assert_eq!(state.reviews_counted, 2, "the old rows are not counted beside the built count");
    }

    /// Prints each real weekly review's built count from this machine's own
    /// records. `cargo test -- --ignored --nocapture live_recount`
    #[test]
    #[ignore]
    fn live_recount() {
        let home = dirs::home_dir().unwrap();
        let proposals = std::fs::read_to_string(home.join(".claude/proposals.jsonl")).unwrap();
        for o in reader_outcomes(&crate::reader::all_runs(), &proposals, &[], Utc::now()) {
            println!("{} shown {} built {} yield {:.2}", o.ts.format("%Y-%m-%d"), o.surfaced, o.applied, o.yield_fraction());
        }
    }

    #[test]
    fn two_low_reviews_trip_maintenance() {
        // docs/25 acceptance: below 15% for two consecutive reviews → flip.
        let (_d, store) = store_with_outcomes(&[(20, 2), (22, 1)]);
        let state = evaluate(&store);
        assert!(state.maintenance);
        assert_eq!(state.judged_window.len(), 2);
    }

    #[test]
    fn recovery_review_resumes_normal_mode() {
        // docs/25 acceptance: a review at/above the floor resumes normal mode.
        let (_d, store) = store_with_outcomes(&[(20, 2), (22, 1), (20, 6)]);
        let state = evaluate(&store);
        assert!(!state.maintenance, "6/20 = 30% clears the window");
        assert_eq!(state.latest_yield, Some(0.3));
    }

    #[test]
    fn one_low_review_is_not_enough() {
        let (_d, store) = store_with_outcomes(&[(20, 1)]);
        assert!(!evaluate(&store).maintenance);
    }

    #[test]
    fn zero_surfaced_reviews_carry_no_signal() {
        // Two lows separated by an empty review still trip; the empty one is
        // skipped, not counted as low.
        let (_d, store) = store_with_outcomes(&[(20, 2), (0, 0), (22, 1)]);
        let state = evaluate(&store);
        assert!(state.maintenance);
        assert_eq!(state.reviews_counted, 2);
    }

    #[test]
    fn malformed_ledger_line_does_not_wipe_history() {
        // The validator's HIGH repro (2026-07-13): two genuine low reviews,
        // then one hand-written line with a date-only ts and one garbage
        // line. The bad lines must cost only themselves — maintenance holds.
        let (_d, store) = store_with_outcomes(&[(20, 2), (22, 1)]);
        let path = store.path("dreams/review-outcomes.jsonl");
        let mut body = std::fs::read_to_string(&path).unwrap();
        body.push_str(
            "{\"ts\":\"2026-07-13\",\"surfaced\":20,\"applied\":19,\"source\":\"manual-review\"}\n",
        );
        body.push_str("not json at all\n");
        std::fs::write(&path, body).unwrap();

        let state = evaluate(&store);
        assert!(state.maintenance, "corruption must not clear maintenance");
        assert_eq!(state.reviews_counted, 2, "bad lines cost only themselves");
    }

    #[test]
    fn manual_overcount_clamps_to_full_yield() {
        let o = ReviewOutcome {
            ts: Utc::now(),
            surfaced: 2,
            applied: 5,
            source: "manual-review".into(),
        };
        assert_eq!(o.yield_fraction(), 1.0);
    }

    #[test]
    fn missing_ledger_means_normal_mode() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("subconscious")).unwrap();
        store.init_dirs().unwrap();
        let state = evaluate(&store);
        assert!(!state.maintenance);
        assert_eq!(state.latest_yield, None);
    }

    #[test]
    fn evaluate_persists_the_state_file() {
        let (_d, store) = store_with_outcomes(&[(20, 2), (22, 1)]);
        evaluate(&store);
        let read: YieldState = store.read_json("dreams/yield-state.json").unwrap();
        assert!(read.maintenance);
    }
}
