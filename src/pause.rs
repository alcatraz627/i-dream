//! Whether the owner has paused i-dream.
//!
//! The switch lives in Switchboard, beside the owner's other policies, so it can
//! be off for good, off until a time, or off while a condition holds. i-dream
//! only asks. While paused it starts nothing by itself and adds nothing to a
//! session; a run started by hand still goes.

use chrono::{DateTime, Utc};
use serde::Serialize;
use std::path::Path;
use std::process::Command;

/// The policy key. `block` means paused.
pub const KEY: &str = "idream.run";

/// When i-dream was last seen paused, under home.
const LAST_SEEN: &str = ".claude/i-dream/paused-last.json";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pause {
    /// The rule that paused it, in the owner's words. None for the plain switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// When a timed switch turns it back on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<DateTime<Utc>>,
}

fn policy(home: &Path, args: &[&str]) -> Option<String> {
    let script = home.join(".claude/scripts/pol/pol.sh");
    if !script.exists() {
        return None;
    }
    let out = Command::new("bash").arg(script).args(args).env("HOME", home).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Whether i-dream is paused now. A policy that cannot be read is not a pause.
pub fn is_paused(home: &Path) -> bool {
    policy(home, &["get", KEY]).is_some_and(|v| v == "block")
}

/// The pause in force now with its reason, or None.
pub fn current(home: &Path) -> Option<Pause> {
    if !is_paused(home) {
        return None;
    }
    let report = policy(home, &["json"]).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    Some(described(&report))
}

fn described(report: &serde_json::Value) -> Pause {
    let row = report["policies"].as_array().and_then(|rows| rows.iter().find(|r| r["key"] == KEY));
    let field = |name: &str| row.map(|r| &r[name]);
    Pause {
        why: field("when_reason").and_then(|w| w.as_str()).filter(|w| !w.is_empty()).map(String::from),
        until: field("snooze").and_then(|s| s["until"].as_i64()).and_then(|t| DateTime::from_timestamp(t, 0)),
    }
}

/// Note that i-dream is paused now, so the health check can tell a run that is
/// late because of the pause from one that broke.
pub fn note_seen(home: &Path, now: DateTime<Utc>) {
    let path = home.join(LAST_SEEN);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, serde_json::json!({ "ts": now }).to_string());
}

pub fn last_seen(home: &Path) -> Option<DateTime<Utc>> {
    let text = std::fs::read_to_string(home.join(LAST_SEEN)).ok()?;
    serde_json::from_str::<serde_json::Value>(&text).ok()?["ts"].as_str()?.parse().ok()
}

/// A home whose policy script answers with `value`, for tests.
#[cfg(test)]
pub(crate) fn fake_policy(home: &Path, value: &str) {
    let dir = home.join(".claude/scripts/pol");
    std::fs::create_dir_all(&dir).unwrap();
    let body = format!("[ \"$1\" = get ] && [ \"$2\" = {KEY} ] && echo {value}\nexit 0\n");
    std::fs::write(dir.join("pol.sh"), body).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_only_when_the_owners_switch_says_so() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(current(dir.path()), None, "no policy on this machine");
        fake_policy(dir.path(), "allow");
        assert_eq!(current(dir.path()), None);
        fake_policy(dir.path(), "block");
        assert_eq!(current(dir.path()), Some(Pause { why: None, until: None }));
    }

    #[test]
    fn a_pause_carries_its_rule_and_its_end() {
        let report = |row: serde_json::Value| serde_json::json!({ "policies": [{ "key": "git.push" }, row] });
        let ruled = described(&report(serde_json::json!({ "key": KEY, "when_reason": "Claude week over 80%", "snooze": null })));
        assert_eq!(ruled, Pause { why: Some("Claude week over 80%".into()), until: None });
        let timed = described(&report(serde_json::json!({ "key": KEY, "snooze": { "until": 1797950000, "then": "allow" } })));
        assert_eq!(timed.until, DateTime::from_timestamp(1797950000, 0));
    }
}
