//! Backlog triage rows that ride on the weekly reader page.
//!
//! Once a week a separate job ranks the improvement backlog and names the
//! items worth building and the stale ones worth dropping. This module puts a
//! handful of those on the same decision page the owner already answers, so
//! the backlog gets cleared in the same sitting, and applies the answers back
//! through `propose.sh` when the page is read. The backlog file itself is
//! never written from here.
//!
//! The page carries at most `MAX_ROWS` rows: up to `PROMOTE_FIRST` build
//! candidates, then stale items to fill the rest (or more build candidates
//! when there are few stale ones). Whatever does not fit surfaces on a later
//! week's page, because the triage file is rebuilt weekly and those items stay
//! open until someone closes them.

use super::land::Landed;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The most triage rows one page carries, so the page stays short.
pub const MAX_ROWS: usize = 8;
/// Build candidates shown before stale items get their share of the rows.
const PROMOTE_FIRST: usize = 5;

/// Why a row is on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Backed by enough independent signals to be worth building.
    Promote,
    /// Open a long time with one signal behind it; a candidate to drop.
    DropReview,
}

/// What the owner can do with a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Keep,
    Done,
    Reject,
}

impl Pick {
    /// The code the page uses for this option.
    fn code(self) -> char {
        match self {
            Pick::Keep => 'a',
            Pick::Done => 'b',
            Pick::Reject => 'c',
        }
    }

    fn from_code(c: char) -> Option<Pick> {
        [Pick::Keep, Pick::Done, Pick::Reject].into_iter().find(|p| p.code() == c)
    }
}

/// One triage row as the page showed it, kept in the week's run record so the
/// answer maps back to the proposals it was about even if the triage file has
/// changed by then.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriageRow {
    /// The row's id on the page, `T1`, `T2`, and so on.
    pub key: String,
    pub kind: Kind,
    /// The backlog proposals this row stands for. A cluster of near-duplicate
    /// filings is one row, and an answer applies to every id in it.
    pub ids: Vec<String>,
    pub title: String,
    /// Why it surfaced, in plain words.
    pub reason: String,
    /// The owner kept this on an earlier page.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
}

impl TriageRow {
    /// The answer the page starts on: build candidates and anything the owner
    /// kept before stay open, other stale ones are rejected. Untouched means
    /// agreed, so a draft must never undo what the owner last said.
    pub fn default_pick(&self) -> Pick {
        match self.kind {
            Kind::DropReview if !self.kept => Pick::Reject,
            _ => Pick::Keep,
        }
    }
}

/// Mark the rows the owner kept on an earlier page. `landed` is the log of what
/// each answer did.
pub fn mark_kept(rows: &mut [TriageRow], landed: &str) {
    let kept: HashSet<String> = landed
        .lines()
        .filter_map(|l| serde_json::from_str::<Landed>(l).ok())
        .filter(|l| l.outcome == "triage-kept")
        .flat_map(|l| l.detail.unwrap_or_default().split(", ").map(str::to_string).collect::<Vec<_>>())
        .collect();
    for r in rows.iter_mut().filter(|r| r.ids.iter().any(|id| kept.contains(id))) {
        r.kept = true;
        r.reason.push_str(" You kept it open on an earlier page.");
    }
}

/// An item read from the triage file, before the page's cap is applied.
#[derive(Debug, Clone, PartialEq)]
struct Candidate {
    title: String,
    ids: Vec<String>,
    value: f64,
    corroboration: u64,
    age_days: Option<u64>,
}

/// Where the weekly triage job leaves its machine-readable summary.
pub fn sidecar_path() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join(".claude/.backlog-triage-latest.json"))
}

/// Rows for the page from the latest triage file, with the number of
/// candidates that did not fit. A missing, empty or unreadable file gives no
/// rows and is not an error; `open_proposals` (the backlog file's text), when
/// given, drops items already closed since the triage ran.
pub fn load_rows(sidecar: &Path, open_proposals: Option<&str>) -> (Vec<TriageRow>, usize) {
    let Ok(body) = std::fs::read_to_string(sidecar) else { return (vec![], 0) };
    if body.trim().is_empty() {
        return (vec![], 0);
    }
    let Ok(v) = serde_json::from_str::<Value>(&body) else {
        tracing::warn!("reader: triage file {} is not JSON; no triage rows this week", sidecar.display());
        return (vec![], 0);
    };
    let report = v
        .get("report")
        .and_then(Value::as_str)
        .and_then(|p| std::fs::read_to_string(p).ok());
    rows_from(&v, report.as_deref(), open_proposals)
}

/// The rows a parsed triage file yields. The file's `promote` list carries the
/// build candidates. Stale items come from a `drop_review` list when the file
/// has one, and otherwise from the "Drop review" section of the report it
/// points at, because the file today holds only a count for them.
fn rows_from(v: &Value, report: Option<&str>, open_proposals: Option<&str>) -> (Vec<TriageRow>, usize) {
    let promote = candidates(v.get("promote"));
    let mut drop = match v.get("drop_review") {
        Some(list) => candidates(Some(list)),
        None => report.map(parse_drop_review).unwrap_or_default(),
    };
    // Oldest first: the longest-neglected items are the surest drops.
    drop.sort_by_key(|c| std::cmp::Reverse(c.age_days.unwrap_or(0)));

    // The triage file can be days old; an item closed since then has nothing
    // left to ask about, and an answer must not touch an id that is closed.
    let open = open_proposals.map(open_ids);
    let only_open = |mut c: Candidate| {
        if let Some(o) = &open {
            c.ids.retain(|id| o.contains(id));
        }
        (!c.ids.is_empty()).then_some(c)
    };
    let promote: Vec<Candidate> = promote.into_iter().filter_map(only_open).collect();
    let drop: Vec<Candidate> = drop.into_iter().filter_map(only_open).collect();
    let total = promote.len() + drop.len();

    let drop_take = drop.len().min(MAX_ROWS - promote.len().min(PROMOTE_FIRST));
    let promote_take = promote.len().min(MAX_ROWS - drop_take);
    let mut rows = vec![];
    for (c, kind) in promote
        .iter()
        .take(promote_take)
        .map(|c| (c, Kind::Promote))
        .chain(drop.iter().take(drop_take).map(|c| (c, Kind::DropReview)))
    {
        rows.push(TriageRow {
            key: format!("T{}", rows.len() + 1),
            kind,
            ids: c.ids.clone(),
            title: c.title.clone(),
            reason: reason(c, kind),
            kept: false,
        });
    }
    let hidden = total - rows.len();
    (rows, hidden)
}

fn candidates(list: Option<&Value>) -> Vec<Candidate> {
    let Some(items) = list.and_then(Value::as_array) else { return vec![] };
    items
        .iter()
        .filter_map(|it| {
            let ids: Vec<String> = it
                .get("ids")?
                .as_array()?
                .iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect();
            if ids.is_empty() {
                return None;
            }
            Some(Candidate {
                title: it.get("title")?.as_str()?.trim().to_string(),
                ids,
                value: it.get("value").and_then(Value::as_f64).unwrap_or(0.0),
                corroboration: it.get("corroboration").and_then(Value::as_u64).unwrap_or(1),
                age_days: it.get("age").and_then(Value::as_u64),
            })
        })
        .collect()
}

/// The stale items in a triage report's "Drop review" section. Each is a
/// `- **title** ... age=102d` line followed by an `- ids: a, b` line.
fn parse_drop_review(report: &str) -> Vec<Candidate> {
    let mut out = vec![];
    let mut in_section = false;
    let mut cur: Option<Candidate> = None;
    for line in report.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            out.extend(cur.take());
            in_section = heading.starts_with("Drop review");
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some(rest) = line.strip_prefix("- **")
            && let Some((title, tail)) = rest.split_once("**")
        {
            out.extend(cur.take());
            cur = Some(Candidate {
                title: title.trim().to_string(),
                ids: vec![],
                value: number_after(tail, "value=").unwrap_or(0.0),
                corroboration: number_after(tail, "corroboration=").map_or(1, |n| n as u64),
                age_days: number_after(tail, "age=").map(|n| n as u64),
            });
        } else if let Some(rest) = line.trim_start().strip_prefix("- ids:")
            && let Some(c) = cur.as_mut()
        {
            c.ids = rest
                .split(" · ")
                .next()
                .unwrap_or("")
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
    }
    out.extend(cur);
    out.retain(|c| !c.ids.is_empty());
    out
}

fn number_after(text: &str, key: &str) -> Option<f64> {
    let start = text.find(key)? + key.len();
    let num: String = text[start..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    num.parse().ok()
}

/// Ids of the open proposals in a proposals.jsonl body; a row with no status
/// counts as open, the same default `propose.sh list` uses.
fn open_ids(body: &str) -> HashSet<String> {
    body.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v.get("status").and_then(Value::as_str).unwrap_or("open") == "open")
        .filter_map(|v| v.get("id").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// Why a row surfaced, from the numbers the triage file gives.
fn reason(c: &Candidate, kind: Kind) -> String {
    match kind {
        Kind::Promote => {
            let backing = if c.corroboration == 1 {
                "One source points".to_string()
            } else {
                format!("{} independent sources point", c.corroboration)
            };
            let merged = if c.ids.len() > 1 { format!(", {} filings merged into one", c.ids.len()) } else { String::new() };
            format!("{backing} at this{merged}; triage score {}.", c.value)
        }
        Kind::DropReview => match c.age_days {
            Some(d) => format!("Open {d} days with only one signal behind it and nothing since."),
            None => "Open past the staleness cutoff with only one signal behind it and nothing since.".into(),
        },
    }
}

/// The page's decision cards for these rows: keep, done or reject, with the
/// drafted answer marked as the recommendation.
pub fn decisions(rows: &[TriageRow]) -> Vec<Value> {
    rows.iter()
        .map(|r| {
            let (keep, reject) = match r.kind {
                Kind::Promote => ("Keep open to build", "Reject, not worth building"),
                Kind::DropReview => ("Keep open", "Reject, drop it"),
            };
            let opt = |p: Pick, label: &str| {
                let mut o = json!({ "code": p.code().to_string(), "label": label });
                if p == r.default_pick() {
                    o["rec"] = json!(true);
                }
                o
            };
            let proposal = match r.ids.as_slice() {
                [one] => format!("Proposal {one}."),
                [first, rest @ ..] => format!("Proposal {first}, plus {} merged: {}. An answer applies to all of them.", rest.len(), rest.join(", ")),
                [] => String::new(),
            };
            json!({
                "id": r.key,
                "question": format!("Backlog: {}", r.title),
                "context": format!("{} {proposal}", r.reason),
                "options": [
                    opt(Pick::Keep, keep),
                    opt(Pick::Done, "Done, it already shipped"),
                    opt(Pick::Reject, reject),
                ],
            })
        })
        .collect()
}

/// Put the triage cards on a page config and say so in its intro. No rows
/// leaves the config untouched.
pub fn add_to_page(cfg: &mut Value, rows: &[TriageRow], hidden: usize) {
    if rows.is_empty() {
        return;
    }
    let mut all = cfg.get("decisions").and_then(Value::as_array).cloned().unwrap_or_default();
    all.extend(decisions(rows));
    cfg["decisions"] = Value::Array(all);
    let mut intro = cfg.get("intro").and_then(Value::as_str).unwrap_or("").to_string();
    intro.push_str(&format!(
        " The {} backlog cards (T1 to T{}) are the weekly cleanup: keep a proposal open, mark it done, or reject it. \
         Untouched means the drafted answer, and a done or reject is applied to the backlog when your answer is read.",
        rows.len(),
        rows.len()
    ));
    if hidden > 0 {
        intro.push_str(&format!(" {hidden} more candidates wait for a later week."));
    }
    cfg["intro"] = Value::String(intro);
}

/// What the owner chose for one row.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub pick: Pick,
    /// False when the owner left the row alone and the drafted answer stands.
    pub explicit: bool,
    pub note: Option<String>,
}

/// The owner's choice per row key, from a pasted or submitted answer. The page
/// writes the picks on one line (`T1a T2c`) and a note as `T2 note: text`.
/// Rows the answer does not name get the drafted answer, as the page promises.
pub fn choices(answer: &str, rows: &[TriageRow]) -> HashMap<String, Choice> {
    let picked = picks(answer);
    let notes = notes(answer);
    rows.iter()
        .map(|r| {
            let (pick, explicit) = match picked.get(&r.key).and_then(|c| Pick::from_code(*c)) {
                Some(p) => (p, true),
                None => (r.default_pick(), false),
            };
            (r.key.clone(), Choice { pick, explicit, note: notes.get(r.key.as_str()).cloned() })
        })
        .collect()
}

/// The option letter the owner picked per card key (`T1` to `a`) from the
/// page's one-line summary. Backlog and re-check cards share that line, so
/// both read it from here. A line only counts when every word on it is a pick.
pub(super) fn picks(answer: &str) -> HashMap<String, char> {
    let pick_line = answer.lines().find(|l| {
        let mut tokens = l.split_whitespace().peekable();
        tokens.peek().is_some() && tokens.all(|t| split_token(t).is_some())
    });
    pick_line.into_iter().flat_map(str::split_whitespace).filter_map(split_token).collect()
}

/// The owner's free-text note per card key, from `T2 note: text` lines.
pub(super) fn notes(answer: &str) -> HashMap<String, String> {
    let mut notes = HashMap::new();
    for line in answer.lines() {
        let Some((head, text)) = line.split_once(':') else { continue };
        let Some(key) = head.trim().strip_suffix(" note") else { continue };
        let text = text.trim();
        if !text.is_empty() {
            notes.insert(key.trim().to_string(), text.to_string());
        }
    }
    notes
}

/// `T12b` into (`T12`, `b`). `T` marks a backlog card and `R` a re-check card.
/// `W` marks a question the gcc's Tuesday review added to the page; it shares the
/// line, and the review acts on it, so it is read here and then left alone.
fn split_token(tok: &str) -> Option<(String, char)> {
    let code = tok.chars().last()?;
    let key = &tok[..tok.len() - code.len_utf8()];
    let digits = key.strip_prefix(['T', 'R', 'W'])?;
    (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) && code.is_ascii_lowercase())
        .then(|| (key.to_string(), code))
}

/// The `propose.sh` arguments for one id, or None when nothing is to be
/// written (a kept item with no note).
fn command(row: &TriageRow, id: &str, choice: &Choice, week: &str) -> Option<Vec<String>> {
    let note = choice.note.as_deref().map(|n| format!(" Owner note: {n}")).unwrap_or_default();
    let how = if choice.explicit { "the owner's answer" } else { "the drafted answer, which the owner left as it was" };
    let args = |verb: &str, text: String| Some(vec![verb.to_string(), id.to_string(), text]);
    match choice.pick {
        Pick::Reject => args("reject", format!("Rejected on the {week} reader page ({how}). {}{note}", row.reason)),
        Pick::Done => args(
            "done",
            format!("Marked done on the {week} reader page ({how}); no description of what shipped was given beyond this.{note}"),
        ),
        Pick::Keep => choice
            .note
            .as_ref()
            .and_then(|n| args("update", format!("Owner ({week} reader page): kept open. {n}"))),
    }
}

/// Apply the owner's answers to the triage rows. `run` is handed one
/// `propose.sh` argument list at a time, so tests stand in for the script.
/// One failing id is recorded and does not stop the rest.
pub fn apply(
    rows: &[TriageRow],
    answer: &str,
    week: &str,
    now: DateTime<Utc>,
    mut run: impl FnMut(&[String]) -> Result<()>,
) -> Vec<Landed> {
    let chosen = choices(answer, rows);
    rows.iter()
        .map(|r| {
            let choice = &chosen[&r.key];
            let mut errors = vec![];
            for id in &r.ids {
                if let Some(args) = command(r, id, choice, week)
                    && let Err(e) = run(&args)
                {
                    errors.push(format!("{id}: {e:#}"));
                }
            }
            let (outcome, detail) = if !errors.is_empty() {
                ("triage-failed", errors.join("; "))
            } else {
                let name = match choice.pick {
                    Pick::Keep => "triage-kept",
                    Pick::Done => "triage-done",
                    Pick::Reject => "triage-rejected",
                };
                (name, r.ids.join(", "))
            };
            Landed {
                cluster: r.ids.first().cloned().unwrap_or_else(|| r.key.clone()),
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

/// Run the backlog script with one argument list. The only writer to the
/// backlog; the file itself is never touched from here.
pub fn run_propose(script: &Path, args: &[String]) -> Result<()> {
    let out = std::process::Command::new("bash")
        .arg(script)
        .args(args)
        .env("I_DREAM_CHILD", "1")
        .output()
        .context("run propose.sh")?;
    if !out.status.success() {
        anyhow::bail!(
            "propose.sh {} failed: {}{}",
            args.first().map_or("", String::as_str),
            String::from_utf8_lossy(&out.stdout).trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// The owner's backlog script.
pub fn propose_script() -> PathBuf {
    crate::config::expand_tilde(Path::new("~/.claude/scripts/propose.sh"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A triage file in the shape the weekly job writes today: build
    /// candidates in the file, stale items only in the report it points at.
    fn fixture(report_path: &Path) -> Value {
        json!({
            "date": "2026-11-22",
            "report": report_path.display().to_string(),
            "counts": {"PROMOTE": 3, "WATCH": 63, "DROP-REVIEW": 3},
            "promote": [
                {"title": "Gate em dashes in strings", "value": 134.0,
                 "ids": ["prop-a1", "prop-a2", "prop-a3"], "corroboration": 6, "streams": ["link:atone"]},
                {"title": "Whole-frame description before verified", "value": 72.0,
                 "ids": ["prop-b1"], "corroboration": 1, "streams": []},
                {"title": "Audit every TUI tool", "value": 37.1,
                 "ids": ["prop-c1"], "corroboration": 2, "streams": []}
            ],
            "truncated": false, "dropped": 0
        })
    }

    const REPORT: &str = "# Backlog triage: 2026-11-22\n\n## PROMOTE candidates (1)\n\n- **Not a drop**  `[x/y]`  value=1.0 · corroboration=2 · age=3d\n    - ids: prop-zz\n\n## Drop review (3)\n\n_Open > 45d with no corroboration: candidates to reject._\n\n- **Variant gallery for the wizard**  `[skills/medium]`  value=16.0 · corroboration=1 · age=102d\n    - ids: prop-d1 · streams: link:skill, src:gcc-proposal-skill\n    - links: link:skill:build-ui\n- **Lanes for proposals**  `[other/medium]`  value=16.0 · corroboration=1 · age=92d\n    - ids: prop-d2 · streams: src:owner-ask\n- **Smoke render after edits**  `[hooks/small]`  value=16.0 · corroboration=1 · age=77d\n    - ids: prop-d3 · streams: src:session-contrib\n\n## Watch (1)\n\n- **Not a drop either**  `[x/y]`  value=1.0 · corroboration=1 · age=50d\n    - ids: prop-ww\n";

    fn write_fixture(dir: &Path) -> PathBuf {
        let report = dir.join("report.md");
        std::fs::write(&report, REPORT).unwrap();
        let side = dir.join("sidecar.json");
        std::fs::write(&side, fixture(&report).to_string()).unwrap();
        side
    }

    fn rows() -> Vec<TriageRow> {
        let dir = tempfile::tempdir().unwrap();
        load_rows(&write_fixture(dir.path()), None).0
    }

    #[test]
    fn rows_come_from_the_file_and_the_reports_drop_section() {
        let rows = rows();
        let shape: Vec<(&str, Kind, Vec<&str>)> = rows
            .iter()
            .map(|r| (r.key.as_str(), r.kind, r.ids.iter().map(String::as_str).collect()))
            .collect();
        assert_eq!(
            shape,
            vec![
                ("T1", Kind::Promote, vec!["prop-a1", "prop-a2", "prop-a3"]),
                ("T2", Kind::Promote, vec!["prop-b1"]),
                ("T3", Kind::Promote, vec!["prop-c1"]),
                ("T4", Kind::DropReview, vec!["prop-d1"]),
                ("T5", Kind::DropReview, vec!["prop-d2"]),
                ("T6", Kind::DropReview, vec!["prop-d3"]),
            ],
            "build candidates first, then stale items oldest first; other report sections are not read"
        );
        assert!(rows[0].reason.contains("6 independent sources") && rows[0].reason.contains("3 filings merged"), "{}", rows[0].reason);
        assert!(rows[3].reason.contains("102 days"), "{}", rows[3].reason);
    }

    #[test]
    fn a_stale_item_the_owner_kept_is_never_drafted_as_a_drop_again() {
        let mut rows = rows();
        let landed = |detail: &str, outcome: &str| {
            json!({"cluster": "x", "title": "t", "outcome": outcome, "detail": detail, "ts": "2026-12-22T00:00:00Z"}).to_string()
        };
        mark_kept(&mut rows, &[landed("prop-zz, prop-d1", "triage-kept"), landed("prop-d2", "triage-rejected")].join("\n"));
        let picks: Vec<(&str, Pick)> = rows[3..].iter().map(|r| (r.ids[0].as_str(), r.default_pick())).collect();
        assert_eq!(picks, vec![("prop-d1", Pick::Keep), ("prop-d2", Pick::Reject), ("prop-d3", Pick::Reject)]);
        let rec = decisions(&rows)[3]["options"][0]["rec"].clone();
        assert_eq!(rec, json!(true), "the page shows keep as the drafted answer");
    }

    #[test]
    fn a_drop_review_list_in_the_file_wins_over_the_report() {
        let mut v = fixture(Path::new("/no/such/report.md"));
        v["drop_review"] = json!([{"title": "From the file", "value": 5.0, "ids": ["prop-f1"], "corroboration": 1, "age": 60}]);
        let (rows, _) = rows_from(&v, Some(REPORT), None);
        let drops: Vec<&str> = rows.iter().filter(|r| r.kind == Kind::DropReview).map(|r| r.title.as_str()).collect();
        assert_eq!(drops, vec!["From the file"]);
    }

    #[test]
    fn the_page_stays_short_and_says_how_many_did_not_fit() {
        let promote: Vec<Value> = (0..9).map(|i| json!({"title": format!("p{i}"), "value": 1.0, "ids": [format!("prop-p{i}")], "corroboration": 2})).collect();
        let drop: Vec<Value> = (0..22).map(|i| json!({"title": format!("d{i}"), "value": 1.0, "ids": [format!("prop-d{i}")], "corroboration": 1, "age": 50 + i})).collect();
        let v = json!({"promote": promote, "drop_review": drop});
        let (rows, hidden) = rows_from(&v, None, None);
        let count = |k: Kind| rows.iter().filter(|r| r.kind == k).count();
        assert_eq!((rows.len(), count(Kind::Promote), count(Kind::DropReview), hidden), (MAX_ROWS, 5, 3, 31 - MAX_ROWS));
        assert_eq!(rows[5].title, "d21", "the oldest stale item leads the stale rows");

        // Few stale items: the build candidates take the spare rows.
        let v = json!({"promote": v["promote"], "drop_review": [drop[0]]});
        let (rows, hidden) = rows_from(&v, None, None);
        assert_eq!((rows.len(), hidden), (MAX_ROWS, 2));
        assert_eq!(rows.iter().filter(|r| r.kind == Kind::Promote).count(), 7);
    }

    #[test]
    fn a_missing_empty_or_broken_file_adds_no_rows() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_rows(&dir.path().join("absent.json"), None), (vec![], 0));
        let empty = dir.path().join("empty.json");
        std::fs::write(&empty, "  \n").unwrap();
        assert_eq!(load_rows(&empty, None), (vec![], 0));
        let junk = dir.path().join("junk.json");
        std::fs::write(&junk, "{not json").unwrap();
        assert_eq!(load_rows(&junk, None), (vec![], 0));
        let none = dir.path().join("none.json");
        std::fs::write(&none, r#"{"promote": [], "counts": {"DROP-REVIEW": 0}}"#).unwrap();
        assert_eq!(load_rows(&none, None), (vec![], 0));
        let mut cfg = json!({"intro": "x", "decisions": []});
        add_to_page(&mut cfg, &[], 0);
        assert_eq!(cfg, json!({"intro": "x", "decisions": []}), "no rows leaves the page as it was");
    }

    #[test]
    fn items_closed_since_the_triage_ran_are_left_off() {
        let dir = tempfile::tempdir().unwrap();
        let side = write_fixture(dir.path());
        let backlog = r#"{"id":"prop-a2","status":"open"}
{"id":"prop-b1","status":"done"}
{"id":"prop-c1"}
{"id":"prop-d1","status":"rejected"}
{"id":"prop-d2","status":"open"}
"#;
        let (rows, hidden) = load_rows(&side, Some(backlog));
        let ids: Vec<Vec<&str>> = rows.iter().map(|r| r.ids.iter().map(String::as_str).collect()).collect();
        assert_eq!(
            ids,
            vec![vec!["prop-a2"], vec!["prop-c1"], vec!["prop-d2"]],
            "a closed or unknown id is dropped, and a merged row keeps only its open ids"
        );
        assert_eq!(hidden, 0);
    }

    #[test]
    fn the_cards_have_one_recommended_option_and_the_drafted_defaults() {
        let rows = rows();
        let cards = decisions(&rows);
        assert_eq!(cards.len(), rows.len());
        for (card, row) in cards.iter().zip(&rows) {
            let opts = card["options"].as_array().unwrap();
            let recs: Vec<&str> = opts.iter().filter(|o| o["rec"] == json!(true)).map(|o| o["code"].as_str().unwrap()).collect();
            assert_eq!(recs.len(), 1, "exactly one rec on {}", row.key);
            let expected = if row.kind == Kind::Promote { "a" } else { "c" };
            assert_eq!(recs[0], expected, "{} defaults to {expected}", row.key);
            assert_eq!(card["id"], json!(row.key));
            let codes: Vec<&str> = opts.iter().map(|o| o["code"].as_str().unwrap()).collect();
            assert_eq!(codes, vec!["a", "b", "c"]);
        }
        let mut cfg = json!({"intro": "Intro.", "decisions": []});
        add_to_page(&mut cfg, &rows, 4);
        assert_eq!(cfg["decisions"].as_array().unwrap().len(), rows.len());
        let intro = cfg["intro"].as_str().unwrap();
        assert!(intro.starts_with("Intro.") && intro.contains("4 more candidates"), "{intro}");
    }

    /// Runs `apply` with a recorder standing in for propose.sh.
    fn landed(answer: &str) -> (Vec<Vec<String>>, Vec<Landed>) {
        let calls = RefCell::new(vec![]);
        let out = apply(&rows(), answer, "2026w48", Utc::now(), |args| {
            calls.borrow_mut().push(args.to_vec());
            Ok(())
        });
        (calls.into_inner(), out)
    }

    #[test]
    fn untouched_means_keep_the_build_items_and_reject_the_stale_ones() {
        let (calls, out) = landed("idream reader 2026w48:\nall items: agree as drafted");
        let verbs: Vec<(&str, &str)> = calls.iter().map(|c| (c[0].as_str(), c[1].as_str())).collect();
        assert_eq!(verbs, vec![("reject", "prop-d1"), ("reject", "prop-d2"), ("reject", "prop-d3")]);
        assert!(calls[0][2].contains("left as it was") && calls[0][2].contains("102 days"), "{}", calls[0][2]);
        let outcomes: Vec<&str> = out.iter().map(|l| l.outcome.as_str()).collect();
        assert_eq!(outcomes, vec!["triage-kept", "triage-kept", "triage-kept", "triage-rejected", "triage-rejected", "triage-rejected"]);
    }

    #[test]
    fn each_pick_maps_to_its_propose_command_and_a_reason() {
        let answer = "idream reader 2026w48:\nT1b T2c T3a T4a T5b T6c\nT1 note: shipped in the em-dash gate\nT3 note: do it after the kit lands\nT5 note: superseded\n";
        let (calls, out) = landed(answer);
        let got: Vec<(&str, &str)> = calls.iter().map(|c| (c[0].as_str(), c[1].as_str())).collect();
        assert_eq!(
            got,
            vec![
                ("done", "prop-a1"),
                ("done", "prop-a2"),
                ("done", "prop-a3"),
                ("reject", "prop-b1"),
                ("update", "prop-c1"),
                ("done", "prop-d2"),
                ("reject", "prop-d3"),
            ],
            "done applies to every merged id; a kept item with no note writes nothing"
        );
        assert!(calls[0][2].contains("shipped in the em-dash gate") && calls[0][2].contains("2026w48"), "{}", calls[0][2]);
        assert!(calls[3][2].starts_with("Rejected on the 2026w48 reader page (the owner's answer)"), "{}", calls[3][2]);
        assert!(calls[4][2].contains("kept open") && calls[4][2].contains("after the kit lands"), "{}", calls[4][2]);
        assert!(calls.iter().all(|c| !c[2].is_empty() && !c[2].starts_with("--")), "propose.sh refuses an empty or flag-like reason");
        assert_eq!(out.len(), 6, "one landing per row");
        assert_eq!(out[0].detail.as_deref(), Some("prop-a1, prop-a2, prop-a3"));
    }

    #[test]
    fn a_failing_proposal_is_recorded_and_the_rest_still_apply() {
        let calls = RefCell::new(0);
        let out = apply(&rows(), "x:\nT4c T5c T6c", "2026w48", Utc::now(), |args| {
            *calls.borrow_mut() += 1;
            if args[1] == "prop-d2" { anyhow::bail!("not in the backlog") }
            Ok(())
        });
        assert_eq!(*calls.borrow(), 3);
        let outcomes: Vec<&str> = out.iter().skip(3).map(|l| l.outcome.as_str()).collect();
        assert_eq!(outcomes, vec!["triage-rejected", "triage-failed", "triage-rejected"]);
        assert!(out[4].detail.as_deref().unwrap().contains("not in the backlog"));
    }

    #[test]
    fn the_real_script_is_called_with_those_arguments_and_the_backlog_file_is_not_touched() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join("calls.txt");
        let script = dir.path().join("propose.sh");
        std::fs::write(&script, format!("#!/bin/bash\nprintf '%s|%s|%s|%s\\n' \"$I_DREAM_CHILD\" \"$1\" \"$2\" \"$3\" >> '{}'\n", record.display())).unwrap();
        let backlog = dir.path().join("proposals.jsonl");
        std::fs::write(&backlog, "{\"id\":\"prop-d1\",\"status\":\"open\"}\n").unwrap();
        let before = std::fs::read_to_string(&backlog).unwrap();
        let out = apply(&rows(), "x:\nT4c", "2026w48", Utc::now(), |a| run_propose(&script, a));
        assert_eq!(out[3].outcome, "triage-rejected");
        let text = std::fs::read_to_string(&record).unwrap();
        assert_eq!(text.lines().count(), 3, "{text}");
        assert!(text.lines().next().unwrap().starts_with("1|reject|prop-d1|Rejected on the 2026w48 reader page"), "{text}");
        assert_eq!(std::fs::read_to_string(&backlog).unwrap(), before);
        let failing = dir.path().join("fail.sh");
        std::fs::write(&failing, "#!/bin/bash\necho nope >&2\nexit 2\n").unwrap();
        let err = run_propose(&failing, &["reject".into(), "p".into(), "r".into()]).unwrap_err();
        assert!(format!("{err:#}").contains("nope"), "{err:#}");
    }

    #[test]
    fn answer_parsing_reads_the_pick_line_and_ignores_look_alikes() {
        let rows = rows();
        let a = "idream reader 2026w48:\nW1b T1c T4a\nT4 note: keep for the gallery work\n1: DISAGREE\nnotes:\nT2c in free text\n";
        let c = choices(a, &rows);
        assert_eq!((c["T1"].pick, c["T1"].explicit), (Pick::Reject, true));
        assert_eq!((c["T4"].pick, c["T4"].explicit), (Pick::Keep, true));
        assert_eq!(c["T4"].note.as_deref(), Some("keep for the gallery work"));
        assert_eq!((c["T2"].pick, c["T2"].explicit), (Pick::Keep, false), "free text is not a pick");
        assert_eq!(c["T5"].pick, Pick::Reject);
        assert_eq!(c["T1"].note, None);
    }

    /// Reads the real triage file and the real backlog, read-only. Run on
    /// purpose: `cargo test real_triage_file -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_triage_file_builds_rows() {
        let side = sidecar_path().unwrap();
        let backlog = std::fs::read_to_string(dirs::home_dir().unwrap().join(".claude/proposals.jsonl")).ok();
        let (rows, hidden) = load_rows(&side, backlog.as_deref());
        println!("{} rows, {hidden} more not shown", rows.len());
        for r in &rows {
            println!("{} [{:?}] {} | {} | {}", r.key, r.kind, r.ids.join(","), r.title, r.reason);
        }
        assert!(rows.len() <= MAX_ROWS);
        // Also write the page config the reader would publish, under the
        // system temp folder and never the live registry, for a scratch lint.
        let mut cfg = super::super::land::page_config("2026w48", &[], &[], Utc::now(), "http://localhost:5106/dp/x/page.html");
        add_to_page(&mut cfg, &rows, hidden);
        let dir = std::env::temp_dir().join("idream-triage-page-scratch");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
        println!("scratch config: {}", dir.join("config.json").display());
    }
}
