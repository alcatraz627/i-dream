//! The mistake review reads what the owner said, not whatever the session ended on.
//!
//! `scripts/residue_window.py` picks the text; who counts as the owner is decided in `~/.claude`, so
//! this drives the picking alone with rows already labelled. It does not cover reading a transcript.

use std::process::Command;

#[test]
fn an_early_correction_is_kept_when_the_day_is_far_too_long_to_send() {
    let code = r#"
import re, sys, types
sys.path.insert(0, "scripts")
import residue_window as w
counts = types.SimpleNamespace(SENTENCE_SPLIT=re.compile(r"(?<=[.!?\n])\s+"), CORRECTION_RE=re.compile("wrong[.! ]"))
rows = [("assistant", "t0", "It is done."), ("owner", "t1", "No, that is wrong. It never opens."), ("assistant", "t2", "Looking.")]
rows += [("tool", "t3", "[tool:Bash] " + "x" * 300)] * 500
rows += [("owner", "t%d" % n, "carry on %d " % n + "y" * 400) for n in range(4, 60)]
text, kept, total = w.window(rows, 9000, counts)
assert len(text) <= 9000, len(text)
assert total == 57 and 1 < kept < total, (kept, total)
assert "It is done.\n--- owner @ t1\nNo, that is wrong." in text, text[:400]
assert "carry on 59" in text and "carry on 4 " not in text
assert text.index("t1") < text.index("carry on 59")
quiet, kept, total = w.window(rows[:1] + rows[3:20], 9000, counts)
assert total == 0 and "It is done." in quiet and "x" * 300 in quiet
"#;
    let out = Command::new("python3")
        .args(["-B", "-c", code])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("python3 runs");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}
