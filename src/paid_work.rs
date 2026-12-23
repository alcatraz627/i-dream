//! Whether work that costs tokens may start now.
//!
//! Three things can hold it: the account's usage gate, a Mac about to sleep, and
//! the owner's pause. Which of them count depends on who starts the work:
//!
//! | Work | Usage gate | Sleep | Pause |
//! |---|---|---|---|
//! | The weekly page | yes | no | asked by the schedule that starts it |
//! | The daily paid parts | yes | yes | asked by the schedule that starts it |
//! | The daemon starting the daily run again | yes | yes | yes |
//!
//! A run started by hand is never held by the pause, and `--force` skips the
//! usage gate. The daemon's own upkeep makes no model calls and asks none of this.

use std::path::{Path, PathBuf};

/// Why paid work must wait, or None when it may start.
pub fn held() -> Option<String> {
    held_in(&dirs::home_dir()?, crate::power::sleep_bound_reason)
}

/// The same for work the daemon starts by itself, which the owner's pause also holds.
pub fn held_unattended(home: &Path) -> Option<String> {
    held_in(home, crate::power::sleep_bound_reason).or_else(|| paused(home))
}

fn held_in(home: &Path, sleep_bound: impl FnOnce() -> Option<String>) -> Option<String> {
    // The gate is a program of its own, so it is not started on a Mac about to sleep.
    sleep_bound().or_else(|| usage_gate_closed_in(home).map(|reason| format!("the usage gate is closed: {reason}")))
}

fn paused(home: &Path) -> Option<String> {
    crate::pause::is_paused(home).then(|| "i-dream is paused".to_string())
}

/// The usage gate's reason when it is closed.
///
/// It is the gate every background job on this machine asks, so i-dream stands
/// down when the owner's 5-hour or weekly window is nearly spent. A gate that is
/// missing or broken holds nothing, so it never stops dreaming in silence.
pub fn usage_gate_closed() -> Option<String> {
    usage_gate_closed_in(&dirs::home_dir()?)
}

/// Whether this machine has the gate. Without one, the transcript-count limits in
/// `[limits]` hold the daemon's cycle.
pub fn has_usage_gate() -> bool {
    usage_gate(&dirs::home_dir().unwrap_or_default()).exists()
}

fn usage_gate(home: &Path) -> PathBuf {
    home.join(".claude/scripts/cron/usage-gate.sh")
}

fn usage_gate_closed_in(home: &Path) -> Option<String> {
    let script = usage_gate(home);
    if !script.exists() {
        return None;
    }
    let out = std::process::Command::new("bash").arg(&script).output().ok()?;
    (out.status.code() == Some(1)).then(|| String::from_utf8_lossy(&out.stdout).trim().replace('\t', " "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn home_with(gate_open: bool, policy: &str) -> TempDir {
        let home = TempDir::new().unwrap();
        let gate = usage_gate(home.path());
        std::fs::create_dir_all(gate.parent().unwrap()).unwrap();
        std::fs::write(gate, if gate_open { "exit 0\n" } else { "echo 'week nearly spent'\nexit 1\n" }).unwrap();
        crate::pause::fake_policy(home.path(), policy);
        home
    }

    #[test]
    fn each_hold_stops_paid_work_and_says_why() {
        let (awake, dark) = (|| None, || Some("dark wake".to_string()));
        assert_eq!(held_in(home_with(true, "allow").path(), awake), None);
        assert_eq!(held_in(home_with(false, "allow").path(), awake).unwrap(), "the usage gate is closed: week nearly spent");
        assert_eq!(held_in(home_with(false, "allow").path(), dark).unwrap(), "dark wake");
        assert_eq!(held_in(TempDir::new().unwrap().path(), awake), None, "no gate on this machine");
        assert!(held_unattended(home_with(true, "block").path()).is_some(), "the owner paused i-dream");
        assert_eq!(held_in(home_with(true, "block").path(), awake), None, "a run started by hand still goes");
    }
}
