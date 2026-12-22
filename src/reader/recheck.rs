//! Re-check cards for backlog items that were just closed.
//!
//! When the owner closes a batch of backlog items as done or obsolete, they ask
//! to see each one again on the next two weekly pages, in case the close was a
//! mistake. A ledger file lists those items with how many pages each still
//! owes. Each weekly page carries one card per owed item: "still closed", or
//! "reopen". The cards ride on the page beside the backlog cleanup cards in
//! `triage.rs` and share its answer line.
//!
//! The countdown is counted when a page is built, not when it is answered, and
//! is keyed on the week so a rebuild of the same week's page does not count
//! twice. `propose.sh` has no reopen verb, so a reopen files a new proposal that
//! links back to the closed one and adds a note to the closed one's trail.

use super::land::Landed;
use super::triage;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The most re-check cards one page carries. These do not count against the
/// backlog cleanup cap in `triage.rs`.
pub const MAX_ROWS: usize = 12;

/// Where the closed items waiting for a re-check are listed, one JSON object
/// per line.
pub fn ledger_path() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join(".claude/.backlog-recheck.jsonl"))
}

/// One re-check card as the page showed it, kept in the week's run record so
/// an answer maps back to the proposal even if the ledger has moved on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecheckRow {
    /// The card's id on the page, `R1`, `R2`, and so on.
    pub key: String,
    /// The closed proposal.
    pub id: String,
    pub title: String,
    /// What it was closed as: `done` or `obsolete`.
    pub closed: String,
    pub closed_at: String,
    /// The reason given when it was closed.
    pub why: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// What the owner can do with a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    StillClosed,
    Reopen,
}

impl Verdict {
    fn code(self) -> char {
        match self {
            Verdict::StillClosed => 'a',
            Verdict::Reopen => 'b',
        }
    }

    fn from_code(c: char) -> Option<Verdict> {
        [Verdict::StillClosed, Verdict::Reopen].into_iter().find(|v| v.code() == c)
    }
}

/// Each ledger line with its parsed object, or None for a line that is not a
/// JSON object. The raw text is kept so unknown lines survive a rewrite.
fn ledger_lines(body: &str) -> Vec<(&str, Option<Value>)> {
    body.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| (l, serde_json::from_str::<Value>(l).ok().filter(Value::is_object)))
        .collect()
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn runs_left(v: &Value) -> u64 {
    v.get("runs_left").and_then(Value::as_u64).unwrap_or(0)
}

fn shown_in(v: &Value, week: &str) -> bool {
    v.get("shown_weeks").and_then(Value::as_array).is_some_and(|w| w.iter().any(|x| x.as_str() == Some(week)))
}

/// The proposal record for an id in the backlog file's text, if any.
fn find_proposal(proposals: &str, id: &str) -> Option<Value> {
    proposals
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v.get("id").and_then(Value::as_str) == Some(id))
}

/// Cards for the page of `week`, with the number of owed items that did not
/// fit. An item is owed when it has pages left, or when this same week's page
/// already counted it (a rebuild shows what the first build showed). A
/// missing, empty or unreadable ledger gives no cards and is not an error.
/// `proposals` (the backlog file's text), when given, drops items that are no
/// longer closed or no longer exist, so there is nothing left to re-check.
/// Reading never writes: the countdown moves only in `commit`.
pub fn load_rows(ledger: &Path, week: &str, proposals: Option<&str>) -> (Vec<RecheckRow>, usize) {
    let Ok(body) = std::fs::read_to_string(ledger) else { return (vec![], 0) };
    let mut seen = HashSet::new();
    let mut owed: Vec<(bool, RecheckRow)> = vec![];
    for (_, entry) in ledger_lines(&body) {
        let Some(v) = entry else { continue };
        let id = text(&v, "id");
        let counted = shown_in(&v, week);
        if id.is_empty() || (runs_left(&v) == 0 && !counted) || !seen.insert(id.to_string()) {
            continue;
        }
        let (mut title, mut category, mut effort) = (id.to_string(), None, None);
        if let Some(p) = proposals {
            let Some(rec) = find_proposal(p, id) else { continue };
            if rec.get("status").and_then(Value::as_str).unwrap_or("open") == "open" {
                continue;
            }
            if let Some(t) = rec.get("title").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()) {
                title = t.to_string();
            }
            category = rec.get("category").and_then(Value::as_str).map(str::to_string);
            effort = rec.get("effort").and_then(Value::as_str).map(str::to_string);
        }
        owed.push((
            counted,
            RecheckRow {
                key: String::new(),
                id: id.to_string(),
                title,
                closed: text(&v, "closed").to_string(),
                closed_at: text(&v, "closed_at").to_string(),
                why: text(&v, "why").trim().to_string(),
                category,
                effort,
            },
        ));
    }
    // Items this week already counted come first, so the cards a rebuild
    // shows are the cards the first build showed.
    owed.sort_by_key(|(counted, _)| !counted);
    let hidden = owed.len().saturating_sub(MAX_ROWS);
    let rows = owed
        .into_iter()
        .take(MAX_ROWS)
        .enumerate()
        .map(|(i, (_, mut r))| {
            r.key = format!("R{}", i + 1);
            r
        })
        .collect();
    (rows, hidden)
}

/// Count this week's page against each item it showed: one fewer page owed,
/// and the week noted so a rebuild does not count it again. Lines this module
/// does not understand are written back as they were. Returns how many items
/// were counted. A missing ledger is not an error.
pub fn commit(ledger: &Path, week: &str, shown: &[String]) -> Result<usize> {
    let Ok(body) = std::fs::read_to_string(ledger) else { return Ok(0) };
    let mut counted = 0;
    let mut out = String::with_capacity(body.len());
    for (raw, entry) in ledger_lines(&body) {
        let line = match entry {
            Some(mut v) if shown.iter().any(|s| s == text(&v, "id")) && runs_left(&v) > 0 && !shown_in(&v, week) => {
                v["runs_left"] = json!(runs_left(&v) - 1);
                let mut weeks = v.get("shown_weeks").and_then(Value::as_array).cloned().unwrap_or_default();
                weeks.push(json!(week));
                v["shown_weeks"] = Value::Array(weeks);
                counted += 1;
                serde_json::to_string(&v)?
            }
            _ => raw.to_string(),
        };
        out.push_str(&line);
        out.push('\n');
    }
    if counted > 0 {
        let tmp = ledger.with_extension("jsonl.tmp");
        std::fs::write(&tmp, out).with_context(|| format!("write {}", tmp.display()))?;
        std::fs::rename(&tmp, ledger).with_context(|| format!("replace {}", ledger.display()))?;
    }
    Ok(counted)
}

/// The page's cards for these rows: still closed (drafted) or reopen.
pub fn decisions(rows: &[RecheckRow]) -> Vec<Value> {
    rows.iter()
        .map(|r| {
            let as_what = if r.closed.is_empty() { "closed".to_string() } else { format!("closed as {}", r.closed) };
            let when = if r.closed_at.is_empty() { String::new() } else { format!(" on {}", r.closed_at) };
            let why = if r.why.is_empty() { String::new() } else { format!(" Why: {}.", r.why.trim_end_matches('.')) };
            json!({
                "id": r.key,
                "question": format!("Re-check: {}", r.title),
                "context": format!("Proposal {} was {as_what}{when}.{why} Still the right call?", r.id),
                "options": [
                    { "code": Verdict::StillClosed.code().to_string(), "label": "Still closed", "rec": true },
                    { "code": Verdict::Reopen.code().to_string(), "label": "Reopen it" },
                ],
            })
        })
        .collect()
}

/// Put the re-check cards on a page config and say so in its intro. No rows
/// leaves the config untouched.
pub fn add_to_page(cfg: &mut Value, rows: &[RecheckRow], hidden: usize) {
    if rows.is_empty() {
        return;
    }
    let mut all = cfg.get("decisions").and_then(Value::as_array).cloned().unwrap_or_default();
    all.extend(decisions(rows));
    cfg["decisions"] = Value::Array(all);
    let mut intro = cfg.get("intro").and_then(Value::as_str).unwrap_or("").to_string();
    intro.push_str(&format!(
        " The {n} re-check cards (R1 to R{n}) are backlog items closed lately. Each shows on two weekly pages, then drops off. \
         Untouched means still closed, and a reopen files a new proposal that links back to the old one.",
        n = rows.len()
    ));
    if hidden > 0 {
        intro.push_str(&format!(" {hidden} more wait for a later week."));
    }
    cfg["intro"] = Value::String(intro);
}

/// What the owner chose for one card.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub verdict: Verdict,
    /// False when the owner left the card alone and the drafted answer stands.
    pub explicit: bool,
    pub note: Option<String>,
}

/// The owner's choice per card key, from a pasted or submitted answer. Cards
/// the answer does not name stay closed, as the page promises.
pub fn choices(answer: &str, rows: &[RecheckRow]) -> HashMap<String, Choice> {
    let picked = triage::picks(answer);
    let notes = triage::notes(answer);
    rows.iter()
        .map(|r| {
            let (verdict, explicit) = match picked.get(&r.key).and_then(|c| Verdict::from_code(*c)) {
                Some(v) => (v, true),
                None => (Verdict::StillClosed, false),
            };
            (r.key.clone(), Choice { verdict, explicit, note: notes.get(&r.key).cloned() })
        })
        .collect()
}

/// The `propose.sh` argument lists for one card, in the order to run them. A
/// card that stays closed writes nothing. A reopen files a new proposal that
/// links to the closed one, then notes the closed one's trail; the closed one
/// keeps its status because `propose.sh` cannot reopen.
fn commands(row: &RecheckRow, choice: &Choice, week: &str) -> Vec<Vec<String>> {
    if choice.verdict == Verdict::StillClosed {
        return vec![];
    }
    let how = if choice.explicit { "the owner's answer" } else { "the drafted answer" };
    let note = choice.note.as_deref().map(|n| format!(" Owner note: {n}")).unwrap_or_default();
    let why = if row.why.is_empty() { "no reason was recorded".to_string() } else { row.why.trim_end_matches('.').to_string() };
    let closed = if row.closed.is_empty() { "closed" } else { &row.closed };
    let at = if row.closed_at.is_empty() { "an earlier date" } else { &row.closed_at };
    // propose.sh refuses a category or effort outside its sets, so a stored
    // value it would not accept falls back to the default.
    let one_of = |value: &Option<String>, allowed: &[&str], fallback: &str| {
        value.as_deref().filter(|v| allowed.contains(v)).unwrap_or(fallback).to_string()
    };
    let add = [
        "add".to_string(),
        "--allow-duplicate".into(),
        "--title".into(),
        format!("Reopened: {}", row.title),
        "--body".into(),
        format!(
            "Reopened from {id}, which was closed as {closed} on {at} ({why}). \
             The owner reopened it on the {week} reader page ({how}).{note}",
            id = row.id
        ),
        "--category".into(),
        one_of(&row.category, &["hooks", "scripts", "skills", "config", "docs", "other"], "other"),
        "--effort".into(),
        one_of(&row.effort, &["small", "medium", "large"], "medium"),
        "--links".into(),
        row.id.clone(),
        "--tags".into(),
        "reopened".into(),
    ]
    .to_vec();
    let update = vec![
        "update".to_string(),
        row.id.clone(),
        format!(
            "Reopened on the {week} reader page ({how}): a new proposal was filed that links to this one, \
             and the work continues there.{note}"
        ),
    ];
    vec![add, update]
}

/// Apply the owner's answers to the re-check cards. `run` is handed one
/// `propose.sh` argument list at a time, so tests stand in for the script. A
/// card whose new proposal could not be filed does not touch the old one, and
/// one failing card does not stop the rest.
pub fn apply(
    rows: &[RecheckRow],
    answer: &str,
    week: &str,
    now: DateTime<Utc>,
    mut run: impl FnMut(&[String]) -> Result<()>,
) -> Vec<Landed> {
    let chosen = choices(answer, rows);
    rows.iter()
        .map(|r| {
            let choice = &chosen[&r.key];
            let mut error = None;
            for args in commands(r, choice, week) {
                if let Err(e) = run(&args) {
                    error = Some(format!("{}: {e:#}", r.id));
                    break;
                }
            }
            let (outcome, detail) = match (error, choice.verdict) {
                (Some(e), _) => ("recheck-failed", e),
                (None, Verdict::Reopen) => ("recheck-reopened", r.id.clone()),
                (None, Verdict::StillClosed) => ("recheck-closed", r.id.clone()),
            };
            Landed {
                cluster: r.id.clone(),
                title: r.title.clone(),
                outcome: outcome.into(),
                detail: Some(detail),
                ts: now,
                accepted: None,
                proposal_status: None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const WEEK1: &str = "2026w48";
    const WEEK2: &str = "2026w49";
    const WEEK3: &str = "2026w50";

    fn entry(id: &str, closed: &str, why: &str) -> String {
        json!({"id": id, "closed": closed, "closed_at": "2026-11-27", "runs_left": 2, "why": why}).to_string()
    }

    /// The backlog file as the closed items stand in it.
    const PROPOSALS: &str = "{\"id\":\"prop-a\",\"status\":\"done\",\"title\":\"Gate for A\",\"category\":\"hooks\",\"effort\":\"small\"}\n\
{\"id\":\"prop-b\",\"status\":\"obsolete\",\"title\":\"Job B\",\"category\":\"nonsense\"}\n\
{\"id\":\"prop-c\",\"status\":\"done\",\"title\":\"Rule C\"}\n";

    fn ledger(dir: &Path) -> PathBuf {
        let p = dir.join("recheck.jsonl");
        let body = [
            entry("prop-a", "done", "shipped as a gate."),
            entry("prop-b", "obsolete", "replaced"),
            entry("prop-c", "done", "rule item 1"),
        ]
        .join("\n");
        std::fs::write(&p, format!("{body}\n")).unwrap();
        p
    }

    fn ids(rows: &[RecheckRow]) -> Vec<&str> {
        rows.iter().map(|r| r.id.as_str()).collect()
    }

    fn left(ledger: &Path) -> Vec<u64> {
        std::fs::read_to_string(ledger)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap()["runs_left"].as_u64().unwrap())
            .collect()
    }

    fn shown(rows: &[RecheckRow]) -> Vec<String> {
        rows.iter().map(|r| r.id.clone()).collect()
    }

    /// The build a weekly run does: read the cards, then count the page.
    fn build(ledger: &Path, week: &str) -> Vec<RecheckRow> {
        let (rows, _) = load_rows(ledger, week, Some(PROPOSALS));
        commit(ledger, week, &shown(&rows)).unwrap();
        rows
    }

    #[test]
    fn a_card_says_what_was_closed_when_as_what_and_why() {
        let dir = tempfile::tempdir().unwrap();
        let (rows, hidden) = load_rows(&ledger(dir.path()), WEEK1, Some(PROPOSALS));
        assert_eq!(hidden, 0);
        assert_eq!(ids(&rows), vec!["prop-a", "prop-b", "prop-c"]);
        assert_eq!(rows[0].key, "R1");
        assert_eq!((rows[0].title.as_str(), rows[0].closed.as_str(), rows[0].closed_at.as_str()), ("Gate for A", "done", "2026-11-27"));
        let cards = decisions(&rows);
        assert_eq!(cards[0]["id"], json!("R1"));
        assert_eq!(cards[0]["question"], json!("Re-check: Gate for A"));
        let ctx = cards[0]["context"].as_str().unwrap();
        assert!(ctx.contains("prop-a was closed as done on 2026-11-27") && ctx.contains("Why: shipped as a gate."), "{ctx}");
        assert!(!ctx.contains(".."), "a reason that ends in a period is not doubled: {ctx}");
        for card in &cards {
            let opts = card["options"].as_array().unwrap();
            let recs: Vec<&str> = opts.iter().filter(|o| o["rec"] == json!(true)).map(|o| o["label"].as_str().unwrap()).collect();
            assert_eq!(recs, vec!["Still closed"], "exactly one rec, and it is still closed");
            assert_eq!(opts[1]["label"], json!("Reopen it"));
        }
        assert!(cards[1]["context"].as_str().unwrap().contains("closed as obsolete"));
    }

    #[test]
    fn an_item_shows_on_two_weekly_pages_and_then_never() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = ledger(dir.path());
        assert_eq!(build(&ledger, WEEK1).len(), 3, "first page");
        assert_eq!(build(&ledger, WEEK2).len(), 3, "second page");
        assert!(build(&ledger, WEEK3).is_empty(), "no third page");
        assert!(load_rows(&ledger, "2026w51", Some(PROPOSALS)).0.is_empty());
        assert_eq!(left(&ledger), vec![0, 0, 0]);
    }

    #[test]
    fn items_join_the_countdown_when_they_arrive() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = ledger(dir.path());
        assert_eq!(build(&ledger, WEEK1).len(), 3);
        let mut body = std::fs::read_to_string(&ledger).unwrap();
        body.push_str(&entry("prop-d", "done", "new"));
        body.push('\n');
        std::fs::write(&ledger, body).unwrap();
        let proposals = format!("{PROPOSALS}{{\"id\":\"prop-d\",\"status\":\"done\",\"title\":\"D\"}}\n");
        let (rows, _) = load_rows(&ledger, WEEK2, Some(&proposals));
        assert_eq!(ids(&rows), vec!["prop-a", "prop-b", "prop-c", "prop-d"]);
        commit(&ledger, WEEK2, &shown(&rows)).unwrap();
        let (rows, _) = load_rows(&ledger, WEEK3, Some(&proposals));
        assert_eq!(ids(&rows), vec!["prop-d"], "the late arrival still owes a page; the early ones are done");
    }

    #[test]
    fn rebuilding_the_same_week_shows_the_same_cards_and_counts_once() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = ledger(dir.path());
        let first = build(&ledger, WEEK1);
        assert_eq!(build(&ledger, WEEK1), first);
        assert_eq!(build(&ledger, WEEK1), first);
        assert_eq!(left(&ledger), vec![1, 1, 1], "three builds of one week count once");
        // A rebuild of week 1 after week 2 still shows week 1's cards, even
        // though the countdown has since reached zero.
        assert_eq!(build(&ledger, WEEK2).len(), 3);
        assert_eq!(build(&ledger, WEEK1), first);
        assert_eq!(left(&ledger), vec![0, 0, 0]);
    }

    #[test]
    fn reading_the_cards_counts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = ledger(dir.path());
        let before = std::fs::read_to_string(&ledger).unwrap();
        for _ in 0..3 {
            assert_eq!(load_rows(&ledger, WEEK1, Some(PROPOSALS)).0.len(), 3);
        }
        assert_eq!(std::fs::read_to_string(&ledger).unwrap(), before, "a dry run or a failed publish leaves the countdown alone");
    }

    #[test]
    fn only_the_cards_that_fit_are_counted() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = dir.path().join("big.jsonl");
        let body: String = (0..15).map(|i| entry(&format!("prop-{i:02}"), "done", "w") + "\n").collect();
        std::fs::write(&ledger, body).unwrap();
        let (rows, hidden) = load_rows(&ledger, WEEK1, None);
        assert_eq!((rows.len(), hidden), (MAX_ROWS, 3));
        assert_eq!(rows[11].key, "R12");
        commit(&ledger, WEEK1, &shown(&rows)).unwrap();
        assert_eq!(left(&ledger).iter().filter(|n| **n == 2).count(), 3, "the 3 that did not fit were not counted");
        let (second, hidden) = load_rows(&ledger, WEEK2, None);
        assert_eq!((second.len(), hidden), (MAX_ROWS, 3));
        commit(&ledger, WEEK2, &shown(&second)).unwrap();
        let (third, hidden) = load_rows(&ledger, WEEK3, None);
        assert_eq!((ids(&third), hidden), (vec!["prop-12", "prop-13", "prop-14"], 0), "the overflow gets its two pages after the first twelve are done");
    }

    #[test]
    fn a_missing_empty_or_broken_ledger_adds_no_rows() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_rows(&dir.path().join("absent.jsonl"), WEEK1, None), (vec![], 0));
        assert_eq!(commit(&dir.path().join("absent.jsonl"), WEEK1, &["x".into()]).unwrap(), 0);
        let empty = dir.path().join("empty.jsonl");
        std::fs::write(&empty, "\n  \n").unwrap();
        assert_eq!(load_rows(&empty, WEEK1, None), (vec![], 0));
        let junk = dir.path().join("junk.jsonl");
        std::fs::write(&junk, format!("{{not json\n[1,2]\n{}\n", entry("prop-ok", "done", "w"))).unwrap();
        let (rows, _) = load_rows(&junk, WEEK1, None);
        assert_eq!(ids(&rows), vec!["prop-ok"], "a bad line is skipped, not fatal");
        commit(&junk, WEEK1, &["prop-ok".into()]).unwrap();
        let after = std::fs::read_to_string(&junk).unwrap();
        assert!(after.starts_with("{not json\n[1,2]\n"), "lines the reader does not understand are kept as they were: {after}");
        let mut cfg = json!({"intro": "x", "decisions": []});
        add_to_page(&mut cfg, &[], 0);
        assert_eq!(cfg, json!({"intro": "x", "decisions": []}), "no rows leaves the page as it was");
    }

    #[test]
    fn items_no_longer_closed_are_left_off_and_not_counted() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = ledger(dir.path());
        let proposals = "{\"id\":\"prop-a\",\"status\":\"open\",\"title\":\"A\"}\n{\"id\":\"prop-c\",\"status\":\"done\",\"title\":\"C\"}\n";
        let (rows, _) = load_rows(&ledger, WEEK1, Some(proposals));
        assert_eq!(ids(&rows), vec!["prop-c"], "an item already reopened, or gone from the backlog, has nothing to ask");
        commit(&ledger, WEEK1, &shown(&rows)).unwrap();
        assert_eq!(left(&ledger), vec![2, 2, 1], "only the shown card was counted");
    }

    #[test]
    fn a_card_extends_the_page_and_its_intro() {
        let dir = tempfile::tempdir().unwrap();
        let rows = load_rows(&ledger(dir.path()), WEEK1, Some(PROPOSALS)).0;
        let mut cfg = json!({"intro": "Intro.", "decisions": [{"id": "T1"}]});
        add_to_page(&mut cfg, &rows, 2);
        let keys: Vec<&str> = cfg["decisions"].as_array().unwrap().iter().map(|d| d["id"].as_str().unwrap()).collect();
        assert_eq!(keys, vec!["T1", "R1", "R2", "R3"], "re-check cards follow the cards already on the page");
        let intro = cfg["intro"].as_str().unwrap();
        assert!(intro.starts_with("Intro.") && intro.contains("R1 to R3") && intro.contains("2 more wait"), "{intro}");
    }

    fn landed(answer: &str) -> (Vec<Vec<String>>, Vec<Landed>) {
        let dir = tempfile::tempdir().unwrap();
        let rows = load_rows(&ledger(dir.path()), WEEK1, Some(PROPOSALS)).0;
        let calls = RefCell::new(vec![]);
        let out = apply(&rows, answer, WEEK1, Utc::now(), |args| {
            calls.borrow_mut().push(args.to_vec());
            Ok(())
        });
        (calls.into_inner(), out)
    }

    fn flag(call: &[String], name: &str) -> String {
        call[call.iter().position(|a| a == name).unwrap() + 1].clone()
    }

    #[test]
    fn still_closed_changes_nothing_in_the_store() {
        let (calls, out) = landed("idream reader 2026w48:\nR1a R2a R3a\n");
        assert!(calls.is_empty());
        let (calls, out2) = landed("idream reader 2026w48:\nall items: agree as drafted");
        assert!(calls.is_empty(), "untouched means still closed");
        assert!(out.iter().chain(&out2).all(|l| l.outcome == "recheck-closed"));
    }

    #[test]
    fn reopen_files_a_linked_proposal_then_notes_the_old_one() {
        let (calls, out) = landed("idream reader 2026w48:\nT1a R1a R2b R3a\nR2 note: the idle waiter still misses reconnects\n");
        assert_eq!(calls.len(), 2, "one reopen is an add and an update, nothing else: {calls:?}");
        let add = &calls[0];
        assert_eq!(&add[..3], &["add", "--allow-duplicate", "--title"]);
        assert_eq!(add[3], "Reopened: Job B");
        let body = flag(add, "--body");
        assert!(body.contains("Reopened from prop-b, which was closed as obsolete on 2026-11-27 (replaced)"), "{body}");
        assert!(body.contains("the owner's answer") && body.contains("still misses reconnects"), "{body}");
        assert_eq!(flag(add, "--links"), "prop-b");
        assert_eq!(flag(add, "--tags"), "reopened");
        assert_eq!(flag(add, "--category"), "other", "a category propose.sh would refuse falls back");
        assert_eq!(flag(add, "--effort"), "medium");
        assert_eq!(&calls[1][..2], &["update", "prop-b"]);
        let note = &calls[1][2];
        assert!(note.contains("2026w48") && note.contains("links to this one") && note.contains("still misses reconnects"), "{note}");
        assert!(!note.starts_with("--"), "propose.sh refuses a note that looks like a flag");
        let outcomes: Vec<&str> = out.iter().map(|l| l.outcome.as_str()).collect();
        assert_eq!(outcomes, vec!["recheck-closed", "recheck-reopened", "recheck-closed"]);
    }

    #[test]
    fn a_reopen_carries_the_old_category_and_effort_when_they_are_valid() {
        let (calls, _) = landed("x:\nR1b");
        assert_eq!((flag(&calls[0], "--category").as_str(), flag(&calls[0], "--effort").as_str()), ("hooks", "small"));
    }

    #[test]
    fn a_failed_filing_leaves_the_old_proposal_alone_and_the_rest_still_apply() {
        let dir = tempfile::tempdir().unwrap();
        let rows = load_rows(&ledger(dir.path()), WEEK1, Some(PROPOSALS)).0;
        let calls = RefCell::new(vec![]);
        let out = apply(&rows, "x:\nR1b R2b R3a", WEEK1, Utc::now(), |args| {
            calls.borrow_mut().push(args.to_vec());
            if args[0] == "add" && args[3].contains("Gate for A") {
                anyhow::bail!("store locked");
            }
            Ok(())
        });
        let made: Vec<(String, String)> =
            calls.borrow().iter().map(|c| (c[0].clone(), if c[0] == "update" { c[1].clone() } else { c[3].clone() })).collect();
        assert_eq!(
            made,
            vec![
                ("add".to_string(), "Reopened: Gate for A".to_string()),
                ("add".to_string(), "Reopened: Job B".to_string()),
                ("update".to_string(), "prop-b".to_string()),
            ],
            "no update on the card whose add failed"
        );
        let outcomes: Vec<&str> = out.iter().map(|l| l.outcome.as_str()).collect();
        assert_eq!(outcomes, vec!["recheck-failed", "recheck-reopened", "recheck-closed"]);
        assert!(out[0].detail.as_deref().unwrap().contains("store locked"));
    }

    #[test]
    fn re_check_picks_share_the_answer_line_with_the_backlog_cards() {
        let p = triage::picks("x:\nT1c R1b T2a\n");
        assert_eq!((p["T1"], p["R1"], p["T2"]), ('c', 'b', 'a'));
        assert!(triage::picks("a free line R2b with words\n").is_empty(), "free text is not a pick line");
    }

    #[test]
    fn the_real_script_is_called_with_the_reopen_arguments_and_the_backlog_is_not_touched() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join("calls.txt");
        let script = dir.path().join("propose.sh");
        std::fs::write(&script, format!("#!/bin/bash\nprintf '%s|%s|%s|%s\\n' \"$I_DREAM_CHILD\" \"$1\" \"$2\" \"$3\" >> '{}'\n", record.display())).unwrap();
        let backlog = dir.path().join("proposals.jsonl");
        std::fs::write(&backlog, PROPOSALS).unwrap();
        let rows = load_rows(&ledger(dir.path()), WEEK1, Some(PROPOSALS)).0;
        let out = apply(&rows, "x:\nR3b", WEEK1, Utc::now(), |a| triage::run_propose(&script, a));
        assert_eq!(out[2].outcome, "recheck-reopened");
        let text = std::fs::read_to_string(&record).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert_eq!(lines[0], "1|add|--allow-duplicate|--title");
        assert!(lines[1].starts_with("1|update|prop-c|Reopened on the 2026w48 reader page"), "{text}");
        assert_eq!(std::fs::read_to_string(&backlog).unwrap(), PROPOSALS);
    }

    /// Reads the real ledger and backlog, and works on a COPY of the ledger:
    /// the real file is never written. Run on purpose:
    /// `cargo test real_ledger -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_ledger_builds_rows_on_a_copy() {
        let real = ledger_path().unwrap();
        let before = std::fs::read(&real).unwrap();
        let backlog = std::fs::read_to_string(dirs::home_dir().unwrap().join(".claude/proposals.jsonl")).ok();
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("recheck-copy.jsonl");
        std::fs::copy(&real, &copy).unwrap();
        for week in [WEEK1, WEEK1, WEEK2, WEEK3] {
            let (rows, hidden) = load_rows(&copy, week, backlog.as_deref());
            println!("--- {week}: {} cards, {hidden} not shown", rows.len());
            for r in &rows {
                println!("{} {} | {} | closed as {} on {} | why: {}", r.key, r.id, r.title, r.closed, r.closed_at, r.why);
            }
            let n = commit(&copy, week, &shown(&rows)).unwrap();
            println!("counted {n}");
        }
        println!("copy after four builds:\n{}", std::fs::read_to_string(&copy).unwrap());
        assert_eq!(std::fs::read(&real).unwrap(), before, "the real ledger is untouched");
    }
}
