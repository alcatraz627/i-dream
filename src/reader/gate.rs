//! Gate changes: a change to one of the owner's Stop gates that waits for
//! their yes on the weekly page and is then built by one command.
//!
//! An agent session or the owner writes the change and stores it with
//! `propose`, together with what a replay showed it would catch and wrongly
//! stop. The weekly page shows it. The daily job records the owner's verdict
//! and edits no hook. `build`, run by an agent session, applies an accepted
//! change, runs that gate's tests and commits; a failing test restores the
//! hook. Design notes: docs/35-outcome-contract.md.

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The only part of the gcc repo a gate change may touch.
const HOOKS_PREFIX: &str = "scripts/hooks/";

/// What replaying the gate showed, before and after the change.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Replay {
    /// Corrected replies kept out of tuning, so they only ever test.
    pub held_back: u32,
    pub caught_before: u32,
    pub caught_after: u32,
    /// Replies from sessions with no correction.
    pub clean: u32,
    pub wrong_before: u32,
    pub wrong_after: u32,
}

/// One proposed change to a gate and where it stands.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateChange {
    pub id: String,
    /// The commit subject, and the card's heading on the page.
    pub title: String,
    /// What changes for the owner, in plain words.
    pub fix: String,
    /// The hook file, relative to the gcc repo.
    pub gate: String,
    /// The script that tests the gate, relative to the gcc repo.
    pub test: String,
    pub replay: Replay,
    pub created: DateTime<Utc>,
    /// proposed, accepted, declined or built.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Why the last build attempt stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// What the proposer supplies; the rest is filled in on storing.
pub struct Draft {
    pub title: String,
    pub fix: String,
    pub gate: String,
    pub test: String,
    pub replay: Replay,
}

/// Where gate changes are kept.
pub fn store_dir() -> Result<PathBuf> {
    Ok(dirs::home_dir().context("cannot resolve home dir")?.join(".claude/i-dream/gate-changes"))
}

/// The gcc repo the gates live in.
pub fn gcc_repo() -> Result<PathBuf> {
    Ok(dirs::home_dir().context("cannot resolve home dir")?.join(".claude"))
}

fn patch_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(id).join("change.patch")
}

pub fn save(dir: &Path, c: &GateChange) -> Result<()> {
    let d = dir.join(&c.id);
    std::fs::create_dir_all(&d).with_context(|| format!("create {}", d.display()))?;
    std::fs::write(d.join("change.json"), serde_json::to_string_pretty(c)?)?;
    Ok(())
}

pub fn load(dir: &Path, id: &str) -> Result<GateChange> {
    let p = dir.join(id).join("change.json");
    let body = std::fs::read_to_string(&p).with_context(|| format!("no gate change {id}"))?;
    serde_json::from_str(&body).with_context(|| format!("read {}", p.display()))
}

/// Every stored change, oldest first.
pub fn load_all(dir: &Path) -> Vec<GateChange> {
    let mut out: Vec<GateChange> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().to_str().and_then(|id| load(dir, id).ok()))
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.created.cmp(&b.created).then(a.id.cmp(&b.id)));
    out
}

/// Changes still waiting for the owner's verdict.
pub fn awaiting_verdict(dir: &Path) -> Vec<GateChange> {
    load_all(dir).into_iter().filter(|c| c.state == "proposed").collect()
}

/// When each accepted change that is still unbuilt was accepted.
pub fn owed(dir: &Path) -> Vec<DateTime<Utc>> {
    load_all(dir).into_iter().filter(|c| c.state == "accepted").filter_map(|c| c.accepted_at).collect()
}

fn git(repo: &Path, args: &[&str]) -> Result<std::process::Output> {
    std::process::Command::new("git").arg("-C").arg(repo).args(args).output().context("run git")
}

fn git_ok(repo: &Path, args: &[&str]) -> Result<String> {
    let out = git(repo, args)?;
    if !out.status.success() {
        bail!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// A path a gate change may name: inside the hooks folder, with no way out.
fn in_hooks(path: &str) -> bool {
    path.starts_with(HOOKS_PREFIX) && !path.split('/').any(|part| part == ".." || part.is_empty())
}

/// The files a patch touches, as git reads it.
fn patch_files(repo: &Path, patch: &Path) -> Result<Vec<String>> {
    let p = patch.to_str().context("patch path is not text")?;
    let out = git_ok(repo, &["apply", "--numstat", p]).context("the patch does not parse")?;
    Ok(out.lines().filter_map(|l| l.splitn(3, '\t').nth(2)).map(|s| s.trim().to_string()).collect())
}

/// Why a replay result does not justify a change, if it does not.
fn replay_objection(r: &Replay) -> Option<String> {
    if r.caught_after > r.held_back || r.caught_before > r.held_back || r.wrong_after > r.clean || r.wrong_before > r.clean {
        return Some("the replay numbers count more replies than were replayed".into());
    }
    if r.wrong_after > r.wrong_before {
        return Some(format!(
            "it would wrongly stop {} clean replies where the gate stops {} today; a gate that stops too often gets muted",
            r.wrong_after, r.wrong_before
        ));
    }
    if r.caught_after < r.caught_before {
        return Some(format!("it catches {} held-back cases where the gate catches {} today", r.caught_after, r.caught_before));
    }
    if r.caught_after == r.caught_before && r.wrong_after == r.wrong_before {
        return Some("the replay shows no difference, so there is nothing to accept".into());
    }
    None
}

/// Store a change for the owner to rule on. Refuses one that reaches outside
/// the hooks folder, does not apply to the repo as it stands, or whose replay
/// does not show it is better than today's gate.
pub fn propose(dir: &Path, repo: &Path, draft: Draft, patch_text: &str, now: DateTime<Utc>) -> Result<GateChange> {
    if draft.title.trim().is_empty() || draft.title.chars().count() > 72 {
        bail!("the title becomes the commit subject: give one of at most 72 characters");
    }
    if draft.fix.trim().is_empty() {
        bail!("say what changes for the owner, in plain words");
    }
    if let Some(why) = replay_objection(&draft.replay) {
        bail!("not stored: {why}");
    }
    let digest = Sha256::digest(patch_text.as_bytes());
    let short: String = digest.iter().take(3).map(|b| format!("{b:02x}")).collect();
    let id = format!("gate-{}-{short}", now.format("%Y%m%d"));
    if dir.join(&id).exists() {
        bail!("this patch is already stored as {id}");
    }
    // The patch is written first so git can read it; a refusal removes it.
    let patch = patch_path(dir, &id);
    std::fs::create_dir_all(dir.join(&id)).with_context(|| format!("create {}", dir.join(&id).display()))?;
    std::fs::write(&patch, patch_text)?;
    let checked = (|| -> Result<()> {
        let files = patch_files(repo, &patch)?;
        if files.is_empty() {
            bail!("the patch changes no file");
        }
        if let Some(bad) = files.iter().find(|f| !in_hooks(f)) {
            bail!("the patch touches {bad}; a gate change may only touch files under {HOOKS_PREFIX}");
        }
        if !files.contains(&draft.gate) {
            bail!("the patch does not change the gate it names ({})", draft.gate);
        }
        if !in_hooks(&draft.test) || !(repo.join(&draft.test).exists() || files.contains(&draft.test)) {
            bail!("no test script at {} in the repo or in the patch", draft.test);
        }
        let p = patch.to_str().context("patch path is not text")?;
        git_ok(repo, &["apply", "--check", p]).context("the patch does not apply to the repo as it stands")?;
        Ok(())
    })();
    if let Err(e) = checked {
        let _ = std::fs::remove_dir_all(dir.join(&id));
        return Err(e);
    }

    let change = GateChange {
        id: id.clone(),
        title: draft.title.trim().to_string(),
        fix: draft.fix.trim().to_string(),
        gate: draft.gate,
        test: draft.test,
        replay: draft.replay,
        created: now,
        state: "proposed".into(),
        accepted_at: None,
        built_at: None,
        commit: None,
        last_error: None,
    };
    save(dir, &change)?;
    Ok(change)
}

/// The change as one card on the weekly page: the fix, then the numbers the
/// owner asked to see before any gate changes.
pub fn card(c: &GateChange) -> String {
    let r = &c.replay;
    format!(
        "Gate change: {} Of {} corrected replies held back for testing, the gate catches {} today and {} with this change. \
         Of {} clean replies, it wrongly stops {} today and {} with this change.",
        with_full_stop(&c.fix),
        r.held_back,
        r.caught_before,
        r.caught_after,
        r.clean,
        r.wrong_before,
        r.wrong_after
    )
}

fn with_full_stop(s: &str) -> String {
    let s = s.trim();
    if s.ends_with(['.', '!', '?']) { s.to_string() } else { format!("{s}.") }
}

/// Record the owner's verdict. Only a change still waiting for one moves.
pub fn decide(dir: &Path, id: &str, agreed: bool, now: DateTime<Utc>) -> Result<GateChange> {
    let mut c = load(dir, id)?;
    if c.state != "proposed" {
        return Ok(c);
    }
    if agreed {
        c.state = "accepted".into();
        c.accepted_at = Some(now);
    } else {
        c.state = "declined".into();
    }
    save(dir, &c)?;
    Ok(c)
}

/// The owner's verdict on each gate card. The cards follow the week's
/// findings on the page, so their numbers start after `findings`.
pub fn verdicts(answer: &str, findings: usize, ids: &[String]) -> Vec<(String, bool)> {
    let positions: Vec<String> = (1..=ids.len()).map(|i| (findings + i).to_string()).collect();
    let by_pos = super::land::parse_answer(answer, &positions);
    ids.iter().zip(&positions).map(|(id, pos)| (id.clone(), by_pos[pos])).collect()
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Build an accepted change: apply it, run the gate's tests, and commit when
/// they pass. A failing test or a refused commit puts the hook back as it was
/// and leaves the change accepted, with the reason recorded.
pub fn build(dir: &Path, repo: &Path, id: &str, now: DateTime<Utc>) -> Result<GateChange> {
    let mut c = load(dir, id)?;
    match c.state.as_str() {
        "accepted" => {}
        "proposed" => bail!("{id} is waiting for the owner's yes on the weekly page; nothing was changed"),
        "declined" => bail!("the owner declined {id}; nothing was changed"),
        "built" => bail!("{id} is already built ({})", c.commit.as_deref().unwrap_or("no commit recorded")),
        other => bail!("{id} is in an unknown state ({other}); nothing was changed"),
    }
    let patch = patch_path(dir, id);
    let p = patch.to_str().context("patch path is not text")?;
    let files = patch_files(repo, &patch)?;
    if let Some(bad) = files.iter().find(|f| !in_hooks(f)) {
        bail!("the stored patch touches {bad}, outside {HOOKS_PREFIX}; nothing was changed");
    }
    let mut status_args = vec!["status", "--porcelain", "--"];
    status_args.extend(files.iter().map(String::as_str));
    let dirty = git_ok(repo, &status_args)?;
    if !dirty.trim().is_empty() {
        bail!("these files have changes that are not committed, so the build would mix with them:\n{}", dirty.trim_end());
    }
    git_ok(repo, &["apply", p]).context("the patch no longer applies; the gate has changed since it was proposed")?;

    let fail = |c: &mut GateChange, why: String| -> Result<()> {
        // Unstage first, or the reverse patch would not match the index.
        let mut reset = vec!["reset", "-q", "--"];
        reset.extend(files.iter().map(String::as_str));
        let _ = git(repo, &reset);
        let restored = git_ok(repo, &["apply", "-R", p]);
        c.last_error = Some(why.clone());
        save(dir, c)?;
        match restored {
            Ok(_) => bail!("{why}\nThe hook is back as it was and {id} is still accepted."),
            Err(e) => bail!("{why}\nThe hook could NOT be restored ({e:#}); check {} by hand.", files.join(", ")),
        }
    };

    let test = std::process::Command::new("bash").arg(repo.join(&c.test)).current_dir(repo).output();
    match test {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            let why = format!("the gate's tests failed ({}):\n{}", c.test, tail(&text, 12));
            fail(&mut c, why)?;
        }
        Err(e) => {
            let why = format!("the gate's tests could not run ({}): {e}", c.test);
            fail(&mut c, why)?;
        }
    }

    let mut add = vec!["add", "--"];
    add.extend(files.iter().map(String::as_str));
    let r = &c.replay;
    let body = format!(
        "{}\n\nReplay before this change: {} of {} held-back corrected replies caught, {} of {} clean replies wrongly stopped. \
         After: {} caught, {} wrongly stopped.\n\nAccepted on the weekly page as {id}.",
        with_full_stop(&c.fix),
        r.caught_before,
        r.held_back,
        r.wrong_before,
        r.clean,
        r.caught_after,
        r.wrong_after
    );
    let mut commit = vec!["commit", "-q", "-m", c.title.as_str(), "-m", body.as_str(), "--"];
    commit.extend(files.iter().map(String::as_str));
    if let Err(e) = git_ok(repo, &add).and_then(|_| git_ok(repo, &commit)) {
        fail(&mut c, format!("the commit was refused: {e:#}"))?;
    }
    c.commit = Some(git_ok(repo, &["rev-parse", "--short", "HEAD"])?.trim().to_string());
    c.state = "built".into();
    c.built_at = Some(now);
    c.last_error = None;
    save(dir, &c)?;
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOOK: &str = "scripts/hooks/demo-stop.sh";
    const TEST: &str = "scripts/hooks/demo-stop.test.sh";

    /// A stand-in gcc repo with one gate and a test that passes only once the
    /// gate holds the word `needle`.
    fn repo(needle: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        std::fs::create_dir_all(r.join("scripts/hooks")).unwrap();
        std::fs::write(r.join(HOOK), "#!/bin/bash\n# narrow\nexit 0\n").unwrap();
        std::fs::write(r.join(TEST), format!("#!/bin/bash\ngrep -q {needle} \"$(dirname \"$0\")/demo-stop.sh\"\n")).unwrap();
        std::fs::write(r.join("settings.json"), "{}\n").unwrap();
        for args in [
            vec!["init", "-q"],
            vec!["config", "user.email", "t@example.invalid"],
            vec!["config", "user.name", "t"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["config", "core.hooksPath", "/dev/null"],
            vec!["add", "."],
            vec!["commit", "-q", "-m", "start"],
        ] {
            git_ok(r, &args).unwrap();
        }
        dir
    }

    /// The patch that rewrites `file` to `content`, with the repo left as it was.
    fn patch_for(r: &Path, file: &str, content: &str) -> String {
        std::fs::write(r.join(file), content).unwrap();
        let p = git_ok(r, &["diff", "--", file]).unwrap();
        git_ok(r, &["checkout", "--", file]).unwrap();
        p
    }

    fn widen(r: &Path) -> String {
        patch_for(r, HOOK, "#!/bin/bash\n# widened\nexit 0\n")
    }

    fn better() -> Replay {
        Replay { held_back: 3, caught_before: 1, caught_after: 3, clean: 53, wrong_before: 0, wrong_after: 0 }
    }

    fn draft(replay: Replay) -> Draft {
        Draft { title: "Catch an offer to do the work".into(), fix: "An offer now counts as halting".into(), gate: HOOK.into(), test: TEST.into(), replay }
    }

    fn now() -> DateTime<Utc> {
        "2026-11-23T15:00:00Z".parse().unwrap()
    }

    fn commits(r: &Path) -> usize {
        git_ok(r, &["rev-list", "--count", "HEAD"]).unwrap().trim().parse().unwrap()
    }

    #[test]
    fn a_patch_outside_the_hooks_folder_is_refused() {
        let (repo, store) = (repo("widened"), tempfile::tempdir().unwrap());
        // The patch changes the gate it names and one file it has no business in.
        let patch = widen(repo.path()) + &patch_for(repo.path(), "settings.json", "{\"x\": 1}\n");
        let err = propose(store.path(), repo.path(), draft(better()), &patch, now()).unwrap_err();
        assert!(format!("{err:#}").contains("settings.json"), "{err:#}");
        assert!(load_all(store.path()).is_empty(), "a refused change is not stored");
    }

    #[test]
    fn a_change_that_stops_more_clean_replies_is_refused() {
        let (repo, store) = (repo("widened"), tempfile::tempdir().unwrap());
        let worse = Replay { wrong_after: 2, ..better() };
        let err = propose(store.path(), repo.path(), draft(worse), &widen(repo.path()), now()).unwrap_err();
        assert!(format!("{err:#}").contains("wrongly stop 2"), "{err:#}");
        let same = Replay { caught_after: 1, ..better() };
        assert!(propose(store.path(), repo.path(), draft(same), &widen(repo.path()), now()).is_err(), "no difference is not a change");
    }

    #[test]
    fn nothing_is_built_without_the_owners_yes() {
        let (repo, store) = (repo("widened"), tempfile::tempdir().unwrap());
        let c = propose(store.path(), repo.path(), draft(better()), &widen(repo.path()), now()).unwrap();
        let before = std::fs::read_to_string(repo.path().join(HOOK)).unwrap();
        let err = build(store.path(), repo.path(), &c.id, now()).unwrap_err();
        assert!(format!("{err:#}").contains("waiting for the owner's yes"), "{err:#}");
        decide(store.path(), &c.id, false, now()).unwrap();
        assert!(build(store.path(), repo.path(), &c.id, now()).is_err(), "a declined change is not built");
        assert_eq!(std::fs::read_to_string(repo.path().join(HOOK)).unwrap(), before);
        assert_eq!(commits(repo.path()), 1);
    }

    #[test]
    fn an_accepted_change_is_applied_tested_and_committed() {
        let (repo, store) = (repo("widened"), tempfile::tempdir().unwrap());
        let c = propose(store.path(), repo.path(), draft(better()), &widen(repo.path()), now()).unwrap();
        assert_eq!(owed(store.path()).len(), 0, "a change the owner has not seen is not owed");
        decide(store.path(), &c.id, true, now()).unwrap();
        assert_eq!(owed(store.path()), vec![now()]);
        // Unrelated work in the repo stays out of the commit.
        std::fs::write(repo.path().join("settings.json"), "{\"mine\": true}\n").unwrap();

        let built = build(store.path(), repo.path(), &c.id, now()).unwrap();
        assert_eq!(built.state, "built");
        assert!(std::fs::read_to_string(repo.path().join(HOOK)).unwrap().contains("widened"));
        assert_eq!(commits(repo.path()), 2);
        let shown = git_ok(repo.path(), &["show", "--stat", "--format=%s%n%b", "HEAD"]).unwrap();
        assert!(shown.starts_with("Catch an offer to do the work"), "{shown}");
        assert!(shown.contains("1 of 3 held-back") && shown.contains(&c.id), "{shown}");
        assert!(shown.contains("demo-stop.sh") && !shown.contains("settings.json"), "{shown}");
        assert_eq!(built.commit.as_deref(), Some(git_ok(repo.path(), &["rev-parse", "--short", "HEAD"]).unwrap().trim()));
        assert!(owed(store.path()).is_empty(), "a built change is no longer owed");
        assert!(build(store.path(), repo.path(), &c.id, now()).is_err(), "a built change is not built twice");
    }

    #[test]
    fn a_failing_test_puts_the_hook_back() {
        let (repo, store) = (repo("never-there"), tempfile::tempdir().unwrap());
        let c = propose(store.path(), repo.path(), draft(better()), &widen(repo.path()), now()).unwrap();
        decide(store.path(), &c.id, true, now()).unwrap();
        let before = std::fs::read_to_string(repo.path().join(HOOK)).unwrap();

        let err = build(store.path(), repo.path(), &c.id, now()).unwrap_err();
        assert!(format!("{err:#}").contains("tests failed"), "{err:#}");
        assert_eq!(std::fs::read_to_string(repo.path().join(HOOK)).unwrap(), before);
        assert_eq!(commits(repo.path()), 1);
        assert!(git_ok(repo.path(), &["status", "--porcelain"]).unwrap().trim().is_empty());
        let after = load(store.path(), &c.id).unwrap();
        assert_eq!(after.state, "accepted", "it stays owed");
        assert!(after.last_error.unwrap().contains("tests failed"));
    }

    #[test]
    fn a_hook_with_uncommitted_edits_is_left_alone() {
        let (repo, store) = (repo("widened"), tempfile::tempdir().unwrap());
        let c = propose(store.path(), repo.path(), draft(better()), &widen(repo.path()), now()).unwrap();
        decide(store.path(), &c.id, true, now()).unwrap();
        std::fs::write(repo.path().join(HOOK), "#!/bin/bash\n# narrow\n# mine\nexit 0\n").unwrap();
        let err = build(store.path(), repo.path(), &c.id, now()).unwrap_err();
        assert!(format!("{err:#}").contains("not committed"), "{err:#}");
        assert!(std::fs::read_to_string(repo.path().join(HOOK)).unwrap().contains("# mine"));
        assert_eq!(commits(repo.path()), 1);
    }

    #[test]
    fn gate_cards_are_numbered_after_the_findings() {
        let ids = vec!["gate-a".to_string(), "gate-b".to_string()];
        let v = verdicts("2: DISAGREE\n4: DISAGREE\n", 2, &ids);
        assert_eq!(v, vec![("gate-a".to_string(), true), ("gate-b".to_string(), false)]);
        assert!(verdicts("", 2, &ids).iter().all(|(_, yes)| *yes), "an untouched card counts as agreed");
    }

    #[test]
    fn the_card_carries_the_replay_numbers() {
        let c = GateChange {
            id: "gate-x".into(),
            title: "t".into(),
            fix: "An offer now counts as halting".into(),
            gate: HOOK.into(),
            test: TEST.into(),
            replay: better(),
            created: now(),
            state: "proposed".into(),
            accepted_at: None,
            built_at: None,
            commit: None,
            last_error: None,
        };
        let text = card(&c);
        assert!(text.contains("halting. Of 3 corrected replies"), "{text}");
        assert!(text.contains("catches 1 today and 3 with this change"), "{text}");
        assert!(text.contains("Of 53 clean replies, it wrongly stops 0 today and 0"), "{text}");
    }
}
