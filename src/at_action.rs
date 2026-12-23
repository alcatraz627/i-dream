//! What a session is told at the moment it acts.
//!
//! Before a tool call this decides which nudges apply, and whether one holds the
//! call. When the owner sends a prompt it adds the hints that fit and the rules
//! the daemon has for it. The session waits for both, so they start no other
//! program unless they have something to say. After a tool call it tells the
//! daemon which tool ran.
//!
//! The scripts in `hooks.rs` start this as `i-dream --__hook <name>`. Every
//! fault ends in silence: a hook that breaks must never stop the session.

use crate::interventions::Trigger;
use fancy_regex::{Regex, RegexBuilder};
use serde::Deserialize;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The most notes one prompt or call may carry.
const MAX_SHOWN: usize = 2;

/// The part of an intervention record this needs. A record that lacks a field is
/// read as far as it goes, so one bad row never silences the others.
#[derive(Deserialize)]
struct Item {
    #[serde(default)]
    id: String,
    #[serde(default)]
    form: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    trigger: Trigger,
    #[serde(default)]
    body: String,
    #[serde(default)]
    gate: Option<Value>,
}

impl Item {
    fn is_live(&self) -> bool {
        self.state == "live"
    }

    fn is_gate(&self) -> bool {
        self.gate.as_ref().is_some_and(|g| !g.is_null())
    }

    fn line(&self) -> String {
        format!("[i-dream:{}] {}", self.id.chars().take(8).collect::<String>(), self.body)
    }

    /// The name of this item's marker files.
    fn key(&self) -> String {
        Sha1::digest(self.id.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect()
    }
}

/// A home folder, and how long a note shown in one session waits before another may see it.
pub struct Surface<'a> {
    pub home: &'a Path,
    pub priming_hours: f64,
}

impl Surface<'_> {
    fn items(&self, form: &str) -> Vec<Item> {
        std::fs::read_to_string(self.home.join(".claude/i-dream/interventions.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| serde_json::from_value::<Item>(v).ok())
            .filter(|i| i.form == form)
            .collect()
    }

    fn markers(&self) -> PathBuf {
        self.home.join(".claude/.inject-once")
    }

    /// True the first time this session asks about this item. Creating the marker
    /// is the test, so two calls at once cannot both win.
    fn first_time(&self, item: &Item, kind: &str, session: &str) -> bool {
        let session: String = session.chars().take(64).filter(|c| c.is_alphanumeric() || "-_".contains(*c)).collect();
        if session.is_empty() {
            return true;
        }
        let dir = self.markers().join(kind).join(format!("s-{session}"));
        let _ = std::fs::create_dir_all(&dir);
        let made = std::fs::File::options().write(true).create_new(true).open(dir.join(item.key()));
        !matches!(made, Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists)
    }

    fn recently_shown(&self, item: &Item) -> bool {
        let shown = std::fs::metadata(self.markers().join("idream-recent").join(item.key())).and_then(|m| m.modified());
        self.priming_hours > 0.0
            && shown.is_ok_and(|t| t.elapsed().map_or(0.0, |age| age.as_secs_f64()) < self.priming_hours * 3600.0)
    }

    fn mark_shown(&self, item: &Item) {
        let path = self.markers().join("idream-recent").join(item.key());
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
        touch(&path);
    }

    /// Every match is on record, shown or not: promotion is judged from these rows.
    fn record(&self, rows: &[Value]) {
        self.append(".claude/i-dream/would-fire.jsonl", rows);
    }

    fn append(&self, file: &str, rows: &[Value]) {
        let text: String = rows.iter().map(|r| format!("{r}\n")).collect();
        let log = self.home.join(file);
        if let Ok(mut f) = std::fs::File::options().append(true).create(true).open(log) {
            let _ = f.write_all(text.as_bytes());
        }
    }
}

/// The settings of a running note test, and what it decided, under home.
pub const NOTE_TEST: &str = ".claude/i-dream/note-test.json";
pub const NOTE_TEST_LOG: &str = ".claude/i-dream/note-test.jsonl";

/// A test of whether notes change anything: each note stays unsaid in half of the
/// sessions, and what those sessions do is compared with the rest. A hold is left
/// out of it, and no note waits for another session's, so every session counts.
/// `scripts/note-test.py` starts, ends and reads one.
#[derive(Deserialize)]
struct NoteTest {
    seed: String,
    from: u64,
    until: u64,
}

impl NoteTest {
    fn running(home: &Path) -> Option<Self> {
        let test: Self = serde_json::from_str(&std::fs::read_to_string(home.join(NOTE_TEST)).ok()?).ok()?;
        (test.from..test.until).contains(&now()).then_some(test)
    }

    /// The same answer for this note all through the session, sub-agents included.
    fn keeps_back(&self, item: &Item, session: &str) -> bool {
        !item.is_gate() && !session.is_empty() && Sha1::digest(format!("{}|{}|{session}", self.seed, item.id))[0] % 2 == 1
    }
}

/// The nudges this tool call matches: what to add to the session, and whether to hold the call.
pub fn before_tool(at: &Surface, input: &str) -> Option<Value> {
    let data: Value = serde_json::from_str(input).ok()?;
    let tool = text(&data["tool_name"]);
    if tool.is_empty() {
        return None;
    }
    let args = &data["tool_input"];
    let target = ["command", "file_path", "path", "url"].iter().map(|k| text(&args[*k])).find(|v| !v.is_empty()).unwrap_or("");
    let writes = matches!(tool, "Write" | "Edit");
    // A note about a change has nothing to say to a scratch file, or to a call that changes nothing.
    if writes && SCRATCH.is_match(target).unwrap_or(false) {
        return None;
    }
    let project = project_of(&data);
    let nudges: Vec<Item> = at
        .items("nudge")
        .into_iter()
        .filter(|i| i.trigger.tool.as_deref() == Some(tool) && in_project(&i.trigger, project))
        .collect();
    if nudges.is_empty() {
        return None;
    }
    let reading = tool == "Bash" && only_reads(target);
    let content = [&args["content"], &args["new_string"]].into_iter().map(text).find(|v| !v.is_empty()).unwrap_or("");
    let said = first_chars(if content.is_empty() { target } else { content }, 20_000);
    // What a heredoc writes is file content, not the command.
    let subject = without_written_text(target);
    let subject = first_chars(&subject, 4_000);

    let (mut live, mut waiting) = (vec![], vec![]);
    let until = Instant::now() + PATIENCE;
    for item in nudges {
        if Instant::now() > until {
            return None;
        }
        let t = &item.trigger;
        if reading && !t.reads {
            continue;
        }
        if let Some(p) = pattern(&t.input_pattern) {
            match finds(p, subject, false) {
                Found::Yes => {}
                Found::No | Found::Broken | Found::TooSlow => continue,
            }
        }
        if t.on_existing && !expanded(at.home, target).exists() {
            continue;
        }
        match pattern(&t.done_pattern).map_or(Found::No, |p| finds(p, said, false)) {
            Found::Yes | Found::TooSlow => continue,
            // A call is never held on the word of a pattern that cannot be read.
            Found::Broken if item.is_gate() => continue,
            Found::Broken => {}
            Found::No => match pattern(&t.content_pattern).map_or(Found::Yes, |p| finds(p, said, true)) {
                Found::No | Found::TooSlow => continue,
                Found::Yes | Found::Broken => {}
            },
        }
        if item.is_live() { live.push(item) } else { waiting.push(item) }
    }
    if live.is_empty() && waiting.is_empty() || crate::pause::is_paused(at.home) {
        return None;
    }

    let session = text(&data["session_id"]);
    let held: Vec<bool> = live
        .iter()
        .map(|i| i.is_gate() && !session.is_empty() && at.first_time(i, "idream-hold", session))
        .collect();
    let mut shown = vec![false; live.len()];
    let test = NoteTest::running(at.home);
    let kept: Vec<bool> = live.iter().map(|i| test.as_ref().is_some_and(|t| t.keeps_back(i, session))).collect();
    let mut tried = vec![];
    for (n, item) in live.iter().enumerate() {
        if !held[n] && (test.is_some() || !at.recently_shown(item)) && at.first_time(item, "idream-nudge", session) {
            tried.push(json!({"id": item.id, "sid": session, "shown": !kept[n], "tool": tool, "call": data["tool_use_id"], "ts": now()}));
            if !kept[n] {
                shown[n] = true;
                at.mark_shown(item);
            }
        }
        if shown.iter().filter(|s| **s).count() == MAX_SHOWN {
            break;
        }
    }
    let row = |item: &Item| json!({"id": item.id, "sid": session, "state": item.state, "surface": "tool", "tool": tool, "ts": now()});
    let mut rows: Vec<Value> = waiting.iter().map(row).collect();
    for (n, item) in live.iter().enumerate() {
        let mut r = row(item);
        if kept[n] {
            r["kept"] = json!(true);
        }
        if held[n] || shown[n] {
            r["shown"] = json!(if held[n] { "held" } else { "note" });
            if writes {
                r["file"] = json!(target);
            }
        }
        rows.push(r);
    }
    at.record(&rows);
    if test.is_some() {
        at.append(NOTE_TEST_LOG, &tried);
    }

    let lines = |which: &[bool]| -> Vec<String> { live.iter().zip(which).filter(|(_, on)| **on).map(|(i, _)| i.line()).collect() };
    let (notes, mut why) = (lines(&shown), lines(&held));
    if notes.is_empty() && why.is_empty() {
        return None;
    }
    let mut out = json!({"hookEventName": "PreToolUse"});
    if !notes.is_empty() {
        out["additionalContext"] = json!(notes.join("\n"));
    }
    if !why.is_empty() {
        why.push("Held once: this mistake came back after this note was shown. Fix the call, or send it again unchanged if the note does not apply.".into());
        out["permissionDecision"] = json!("deny");
        out["permissionDecisionReason"] = json!(why.join("\n"));
    }
    Some(json!({"hookSpecificOutput": out}))
}

/// The hints and rules a prompt brings into the session, in one block, because
/// the harness reads one JSON object. `socket` is where the daemon answers.
pub fn on_prompt(at: &Surface, socket: &Path, entrypoint: Option<&str>, input: &str) -> Option<Value> {
    if at.home.join(".claude/.no-idream-hints").exists() {
        return None;
    }
    let data: Value = serde_json::from_str(input).ok()?;
    let prompt = data["prompt"].as_str().filter(|p| !p.is_empty())?;
    if MACHINE_PROMPT.is_match(prompt).unwrap_or(false) || crate::pause::is_paused(at.home) {
        return None;
    }
    let prompt = LONG_BLOCK.replace_all(prompt, |m: &fancy_regex::Captures| {
        let block = &m[0];
        if block.chars().count() > PASTE { " ".to_string() } else { block.to_string() }
    });
    let mut lines = hints_for(at, &prompt, &data);
    lines.extend(rules_for(socket, entrypoint, &prompt, &data).unwrap_or_default());
    (!lines.is_empty())
        .then(|| json!({"hookSpecificOutput": {"hookEventName": "UserPromptSubmit", "additionalContext": lines.join("\n")}}))
}

/// Hints that answer the same bare "continue". A prompt gets at most one of them.
const CONTINUE_FAMILY: [&str; 3] = ["e454d031", "8c24512f", "65cfe4c2"];

fn hints_for(at: &Surface, prompt: &str, data: &Value) -> Vec<String> {
    // A prompt that says to stop, wait or ask is an instruction no hint may argue with.
    let asked_to_hold = NOT_HOLDING.replace_all(prompt, " ");
    if HOLD.is_match(&asked_to_hold).unwrap_or(false) {
        return vec![];
    }
    let (subject, project) = (first_chars(prompt, 4_000), project_of(data));
    let (mut live, mut waiting) = (vec![], vec![]);
    let until = Instant::now() + PATIENCE;
    for item in at.items("hint") {
        if Instant::now() > until {
            return vec![];
        }
        let Some(p) = pattern(&item.trigger.prompt_pattern).filter(|_| in_project(&item.trigger, project)) else {
            continue;
        };
        match finds(p, subject, false) {
            Found::Yes if item.is_live() => live.push(item),
            Found::Yes => waiting.push(item),
            Found::No | Found::Broken | Found::TooSlow => {}
        }
    }
    if live.is_empty() && waiting.is_empty() {
        return vec![];
    }
    let session = text(&data["session_id"]);
    let test = NoteTest::running(at.home);
    let kept = |i: &Item| i.is_live() && test.as_ref().is_some_and(|t| t.keeps_back(i, session));
    let row = |i: &Item| {
        let mut r = json!({"id": i.id, "sid": session, "state": i.state, "surface": "prompt", "ts": now()});
        if kept(i) {
            r["kept"] = json!(true);
        }
        r
    };
    at.record(&waiting.iter().chain(&live).map(row).collect::<Vec<_>>());

    let (mut shown, mut continued, mut tried) = (vec![], false, vec![]);
    for item in &live {
        let family = CONTINUE_FAMILY.iter().any(|f| item.id.starts_with(f));
        if family && continued || test.is_none() && at.recently_shown(item) || !at.first_time(item, "idream-hint", session) {
            continue;
        }
        // Kept back or not, it was this prompt's turn: its near twin must not speak in its place.
        continued |= family;
        tried.push(json!({"id": item.id, "sid": session, "shown": !kept(item), "ts": now()}));
        if kept(item) {
            continue;
        }
        at.mark_shown(item);
        shown.push(item.line());
        if shown.len() == MAX_SHOWN {
            break;
        }
    }
    if test.is_some() {
        at.append(NOTE_TEST_LOG, &tried);
    }
    shown
}

/// Ask the daemon which rules this prompt is about. It spends a rule's fire only
/// after writing it. A slow or missing daemon costs the prompt a second at most.
fn rules_for(socket: &Path, entrypoint: Option<&str>, prompt: &str, data: &Value) -> Option<Vec<String>> {
    let words: BTreeSet<String> =
        WORD.find_iter(first_chars(prompt, 4_000)).filter_map(|m| Some(m.ok()?.as_str().to_lowercase())).collect();
    let ask = json!({
        "event": "prompt_rules", "session_id": text(&data["session_id"]), "cwd": text(&data["cwd"]),
        "entrypoint": entrypoint.filter(|e| !e.is_empty()),
        "prompt_words": words.into_iter().take(400).collect::<Vec<_>>(),
        "asks": crate::asks::asked(prompt),
    });
    let mut stream = UnixStream::connect(socket).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    stream.set_write_timeout(Some(Duration::from_secs(1))).ok()?;
    stream.write_all(format!("{ask}\n").as_bytes()).ok()?;
    let mut reply = vec![];
    stream.read_to_end(&mut reply).ok()?;
    Some(String::from_utf8_lossy(&reply).lines().filter(|l| !l.trim().is_empty()).map(String::from).collect())
}

/// Tell the daemon which tool just ran, and leave the sign that the Mac is in use.
pub fn after_tool(socket: &Path, activity: &Path, input: &str) {
    let data: Value = serde_json::from_str(input).unwrap_or_default();
    if let Ok(mut stream) = UnixStream::connect(socket) {
        let _ = stream.write_all(json!({"event": "tool_use", "tool": text(&data["tool_name"]), "ts": now()}).to_string().as_bytes());
    }
    touch(activity);
}

/// Start one hook by name. Returns nothing to report: a hook always succeeds.
pub fn run(args: &[String]) {
    let mut input = String::new();
    let mut raw = vec![];
    if std::io::stdin().read_to_end(&mut raw).is_ok() {
        input = String::from_utf8_lossy(&raw).into_owned();
    }
    let Some(home) = dirs::home_dir() else { return };
    let arg = |n: usize| args.get(n).map(String::as_str).unwrap_or("");
    let at = Surface { home: &home, priming_hours: arg(1).parse().unwrap_or(0.0) };
    let answer = match arg(0) {
        "pre-tool-use" => before_tool(&at, &input),
        "user-prompt-hint" => {
            let entrypoint = std::env::var("CLAUDE_CODE_ENTRYPOINT").ok();
            on_prompt(&at, Path::new(arg(2)), entrypoint.as_deref(), &input)
        }
        "post-tool-use" => {
            after_tool(Path::new(arg(1)), Path::new(arg(2)), &input);
            None
        }
        _ => None,
    };
    if let Some(answer) = answer {
        let _ = writeln!(std::io::stdout(), "{answer}");
    }
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn first_chars(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(at, _)| &s[..at])
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn touch(path: &Path) {
    if let Ok(f) = std::fs::File::options().append(true).create(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

fn project_of(data: &Value) -> &str {
    text(&data["cwd"]).trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

fn in_project(trigger: &Trigger, project: &str) -> bool {
    trigger.project.as_deref().is_none_or(|p| p.is_empty() || p == project)
}

fn expanded(home: &Path, target: &str) -> PathBuf {
    match target.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if target == "~" => home.to_path_buf(),
        None => PathBuf::from(target),
    }
}

// ── patterns ─────────────────────────────────────────────

enum Found {
    Yes,
    No,
    /// The pattern cannot be read.
    Broken,
    /// It ran past its limit, so its note is left out rather than waited for.
    TooSlow,
}

/// How long all the patterns together may take. Past it the session gets no note at all.
const PATIENCE: Duration = Duration::from_secs(2);
/// How many steps one pattern may take: about 40 ms, and far longer in a build made for tests.
const STEPS: usize = 3_000_000;

fn pattern(p: &Option<String>) -> Option<&str> {
    p.as_deref().filter(|p| !p.is_empty())
}

fn finds(pattern: &str, subject: &str, by_line: bool) -> Found {
    let by_line = by_line || BY_LINE.is_match(pattern).unwrap_or(false);
    let flags = if by_line { "(?im)" } else { "(?i)" };
    match RegexBuilder::new(&format!("{flags}{}", from_python(pattern, by_line))).backtrack_limit(STEPS).build() {
        Err(_) => Found::Broken,
        Ok(re) => match re.is_match(subject) {
            Ok(true) => Found::Yes,
            Ok(false) => Found::No,
            Err(_) => Found::TooSlow,
        },
    }
}

/// The patterns were written for Python, which differs in five small ways: `$`
/// also matches before a closing newline, `\Z` is the very end, `{,3}` counts
/// from nothing, `[`, `&&`, `--` and `~~` are plain characters in a class, and
/// the flags `a`, `u` and `L` choose an alphabet, which changes nothing here.
fn from_python(pattern: &str, by_line: bool) -> String {
    let pattern = ALPHABET.replace(pattern, |m: &fancy_regex::Captures| {
        let kept: String = m[1].chars().filter(|f| !"auL".contains(*f)).collect();
        if kept.is_empty() { String::new() } else { format!("(?{kept})") }
    });
    let c: Vec<char> = pattern.chars().collect();
    let (mut out, mut in_class, mut n) = (String::new(), false, 0);
    while n < c.len() {
        let next = c.get(n + 1).copied();
        match c[n] {
            '\\' => {
                out.push('\\');
                n += 1;
                out.extend(next.map(|x| if x == 'Z' && !in_class { 'z' } else { x }));
            }
            '[' if in_class => out.push_str("\\["),
            '[' => {
                in_class = true;
                out.push('[');
                if next == Some('^') {
                    out.push('^');
                    n += 1;
                }
                if c.get(n + 1) == Some(&']') {
                    out.push_str("\\]");
                    n += 1;
                }
            }
            ']' if in_class => {
                in_class = false;
                out.push(']');
            }
            x @ ('&' | '-' | '~') if in_class && next == Some(x) => out.extend(['\\', x]),
            '$' if !in_class && !by_line => out.push_str("(?:\\n?\\z)"),
            '{' if !in_class && next == Some(',') => out.push_str("{0"),
            x => out.push(x),
        }
        n += 1;
    }
    out
}

fn fixed(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern compiles")
}

static SCRATCH: LazyLock<Regex> = LazyLock::new(|| fixed(r"^(/private)?/(tmp|var/folders)/|/scratchpad/"));
static HEREDOC: LazyLock<Regex> = LazyLock::new(|| fixed(r#"<<-?\s*['"]?(\w+)['"]?[^\n]*\n"#));
/// Flags at the start of a pattern: any set of them, and a set with `m`, which makes `$` and `^` work line by line.
static ALPHABET: LazyLock<Regex> = LazyLock::new(|| fixed(r"^\(\?([aiLmsux]+)\)"));
static BY_LINE: LazyLock<Regex> = LazyLock::new(|| fixed(r"^\(\?[aiLsux]*m[aiLmsux]*\)"));
static WORD: LazyLock<Regex> = LazyLock::new(|| fixed(r"[A-Za-z][A-Za-z-]{3,}"));

/// A long paste is a log or a doc, not what is being asked. A short one is often the owner's own notes.
const PASTE: usize = 2_000;
static LONG_BLOCK: LazyLock<Regex> = LazyLock::new(|| fixed(r"(?s)<pasted_content\b.*?</pasted_content[^>]*>|```.*?```"));

/// Prompts a program wrote: task notifications, seat briefs, messages from other sessions.
static MACHINE_PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    fixed(concat!(
        r"^\s*(<(task-notification|teammate-message|cross-session-message|system-reminder|command-|local-command)",
        r"|The \S+ plugin sent a message|You are |You enforce|\[seat |\[gcc-|This session is being continued",
        r"|Base directory for this skill:|Stop hook feedback)",
    ))
});
static NOT_HOLDING: LazyLock<Regex> = LazyLock::new(|| {
    fixed(r"(?i)\b(don'?t|do not|never|without|no need to|instead of|rather than)\s+(\w+\s+){0,2}(halt|stop|wait|ask|paus)\w*")
});
static HOLD: LazyLock<Regex> = LazyLock::new(|| {
    fixed(r"(?i)\b(halt|stop|wait|pause|hold (on|off)|(ask|check with|confirm with) me)\b|(^|[.,;\n]|\bthen|\band)\s*ask (first|before)\b")
});

/// A command without the text its heredocs write, which is file content and not a command.
fn without_written_text(command: &str) -> String {
    let (mut out, mut from) = (String::new(), 0);
    while let Ok(Some(opener)) = HEREDOC.captures_from_pos(command, from) {
        let (Some(all), Some(end_word)) = (opener.get(0), opener.get(1)) else { break };
        out.push_str(&command[from..all.end()]);
        from = all.end();
        // The text ends at the first later line that starts with the end word.
        let mut line = from;
        while let Some(n) = command[line..].find('\n') {
            line += n + 1;
            let start = line + command[line..].len() - command[line..].trim_start_matches([' ', '\t']).len();
            let after = command[start..].strip_prefix(end_word.as_str());
            if after.is_some_and(|a| !a.starts_with(|c: char| c.is_alphanumeric() || c == '_')) {
                from = start + end_word.as_str().len();
                break;
            }
        }
    }
    out.push_str(&command[from..]);
    out
}

// ── does a shell command only read? ──────────────────────

const READS: [&str; 32] = [
    "rg", "grep", "cat", "head", "tail", "ls", "jq", "wc", "fd", "stat", "file", "date", "which", "pwd", "echo", "printf",
    "diff", "sort", "uniq", "cut", "tr", "basename", "dirname", "realpath", "tree", "glow", "bat", "awk", "sed", "find", "true", "cd",
];
const GIT_READS: [&str; 10] =
    ["status", "log", "diff", "show", "rev-parse", "blame", "ls-files", "rev-list", "shortlog", "describe"];
static HARMLESS_REDIRECT: LazyLock<Regex> = LazyLock::new(|| fixed(r"\d?>&\d|\d?>\s*/dev/null"));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| fixed(r#"'[^']*'|"[^"$`]*""#));
static WRITES: LazyLock<Regex> = LazyLock::new(|| fixed(r"[>`]|\$\(|<<"));
static ASSIGNS: LazyLock<Regex> = LazyLock::new(|| fixed(r"^\w+="));

/// True when a shell command changes nothing. Anything unclear counts as a change.
fn only_reads(command: &str) -> bool {
    let bare = HARMLESS_REDIRECT.replace_all(command, " ");
    if WRITES.is_match(&QUOTED.replace_all(&bare, "")).unwrap_or(true) {
        return false;
    }
    let Some(words) = shell_words(&bare) else { return false };
    words.split(|w| !w.is_empty() && w.chars().all(is_separator)).all(reads)
}

/// One command with no pipes or chains left in it.
fn reads(mut words: &[String]) -> bool {
    while words.first().is_some_and(|w| ASSIGNS.is_match(w).unwrap_or(false)) {
        words = &words[1..];
    }
    let Some((verb, mut rest)) = words.split_first() else { return true };
    let verb = verb.rsplit('/').next().unwrap_or(verb);
    let has = |options: &[&str]| rest.iter().any(|w| options.contains(&w.as_str()));
    let word = |n: usize| rest.get(n).map(String::as_str);
    match verb {
        "git" => {
            while rest.first().is_some_and(|w| w == "-C") {
                rest = rest.get(2..).unwrap_or(&[]);
            }
            rest.first().is_some_and(|w| GIT_READS.contains(&w.as_str()))
        }
        "gh" if word(0) == Some("api") => {
            let method = |w: &[String]| !matches!(w[0].as_str(), "-X" | "--method") || w[1].to_uppercase() == "GET";
            !has(&["-f", "-F", "--field", "--raw-field", "--input"]) && rest.windows(2).all(method)
        }
        "gh" => matches!(word(1), Some("view" | "list" | "diff" | "checks" | "status")),
        "plutil" => has(&["-p", "-lint"]),
        "launchctl" => matches!(word(0), Some("list" | "print")),
        "sed" => !rest.iter().any(|w| w.starts_with("-i") || w == "--in-place"),
        "find" => !has(&["-delete", "-exec", "-execdir", "-ok"]),
        _ => READS.contains(&verb),
    }
}

fn is_separator(c: char) -> bool {
    matches!(c, ';' | '&' | '|' | '\n')
}

/// Split a command the way a shell does: quotes and backslashes are taken off,
/// and a run of separators is a word of its own. None when a quote is left open.
fn shell_words(command: &str) -> Option<Vec<String>> {
    let (mut out, mut word, mut open) = (vec![], String::new(), false);
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => {
                if std::mem::take(&mut open) {
                    out.push(std::mem::take(&mut word));
                }
            }
            '\\' => {
                word.push(chars.next()?);
                open = true;
            }
            '\'' => {
                open = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        x => word.push(x),
                    }
                }
            }
            '"' => {
                open = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            x @ ('"' | '\\') => word.push(x),
                            x => word.extend(['\\', x]),
                        },
                        x => word.push(x),
                    }
                }
            }
            c if is_separator(c) => {
                if std::mem::take(&mut open) {
                    out.push(std::mem::take(&mut word));
                }
                let mut run = c.to_string();
                while let Some(x) = chars.next_if(|x| is_separator(*x)) {
                    run.push(x);
                }
                out.push(run);
            }
            c => {
                word.push(c);
                open = true;
            }
        }
    }
    if open {
        out.push(word);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NUDGE: &str = "pre-tool-use";
    const HINT: &str = "user-prompt-hint";

    /// What the session would be given, as the text the hook prints.
    fn run_hook_script((name, priming_hours): (&str, f64), home: &std::path::Path, input: &str) -> String {
        let at = Surface { home, priming_hours };
        let answer = match name {
            NUDGE => before_tool(&at, input),
            _ => on_prompt(&at, Path::new("/nonexistent.sock"), Some("cli"), input),
        };
        answer.map(|a| a.to_string()).unwrap_or_default()
    }

    /// Age every "recently shown" marker past a four-hour window.
    fn age_recent_markers(home: &std::path::Path) {
        let dir = home.join(".claude/.inject-once/idream-recent");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(5 * 3600);
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            std::fs::File::options().write(true).open(entry.path()).unwrap().set_modified(old).unwrap();
        }
    }

    #[test]
    fn a_hint_shown_recently_waits_out_the_window_in_other_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        intervention_fixture(&home);
        let script = (HINT, 4.0);

        let first = run_hook_script(script, &home, &hint_payload("deploy it", "sid-a"));
        assert!(first.contains("[i-dream:liveHint]"), "{first}");
        let other = run_hook_script(script, &home, &hint_payload("deploy it", "sid-b"));
        assert!(other.trim().is_empty(), "inside the window: {other}");
        let wf = std::fs::read_to_string(home.join(".claude/i-dream/would-fire.jsonl")).unwrap();
        assert!(wf.contains("sid-b"), "a held-back match still counts as evidence: {wf}");

        age_recent_markers(&home);
        let later = run_hook_script(script, &home, &hint_payload("deploy it", "sid-b"));
        assert!(later.contains("[i-dream:liveHint]"), "the wait did not spend it for sid-b: {later}");
    }

    /// A home with one live nudge, built from `trigger` and `extra` fields.
    fn home_with_nudge(root: &std::path::Path, trigger: serde_json::Value, extra: serde_json::Value) -> std::path::PathBuf {
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".claude/i-dream")).unwrap();
        let mut item = serde_json::json!({"id": "themeswitch00000", "slug": "s", "source": "atone-precheck", "form": "nudge",
            "state": "live", "trigger": trigger, "body": "add the switch", "created": "2026-07-24T00:00:00Z"});
        item.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        std::fs::write(home.join(".claude/i-dream/interventions.json"), serde_json::json!([item]).to_string()).unwrap();
        home
    }

    #[test]
    fn a_gate_holds_the_call_once_a_session_and_lets_a_fixed_one_through() {
        let dir = tempfile::tempdir().unwrap();
        let script = (NUDGE, 0.0);
        let trigger = serde_json::json!({"tool": "Write", "input_pattern": "\\.html$", "done_pattern": "data-theme"});
        let home = home_with_nudge(dir.path(), trigger, serde_json::json!({"gate": {"since": "2026-12-15T17:03:22Z", "repeat": "mist-1"}}));
        let write = |sid: &str, body: &str| {
            let input = serde_json::json!({"tool_name": "Write", "tool_input": {"file_path": "/x/mock.html", "content": body},
                "cwd": "/x", "session_id": sid});
            run_hook_script(script, &home, &input.to_string())
        };
        let first: serde_json::Value = serde_json::from_str(&write("a", "<html>")).unwrap();
        assert_eq!(first["hookSpecificOutput"]["permissionDecision"], "deny");
        let why = first["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
        assert!(why.contains("[i-dream:themeswi] add the switch"), "{why}");
        assert!(!write("a", "<html>").contains("deny"), "the same call sent again goes through");
        assert_eq!(write("b", "<html data-theme=dark>").trim(), "", "a page that has the switch is left alone");

        let ledger = std::fs::read_to_string(home.join(".claude/i-dream/would-fire.jsonl")).unwrap();
        let row: serde_json::Value = serde_json::from_str(ledger.lines().next().unwrap()).unwrap();
        assert_eq!((row["shown"].as_str(), row["file"].as_str()), (Some("held"), Some("/x/mock.html")));
    }

    #[test]
    fn a_note_about_a_change_stays_quiet_on_reads_and_scratch_files() {
        let dir = tempfile::tempdir().unwrap();
        let script = (NUDGE, 0.0);
        let nudged = |n: usize, tool: &str, field: &str, value: &str| {
            let root = dir.path().join(n.to_string());
            let home = home_with_nudge(&root, serde_json::json!({"tool": tool}), serde_json::json!({}));
            let input = serde_json::json!({"tool_name": tool, "tool_input": {field: value}, "cwd": "/x", "session_id": "s"});
            run_hook_script(script, &home, &input.to_string()).contains("[i-dream:")
        };
        let quiet = [
            "gh api repos/o/r/pulls/1/comments",
            "plutil -p ~/Library/LaunchAgents/x.plist",
            "date '+%H:%M'",
            "awk '{print $1}' notes.md | sort 2>/dev/null",
            "git -C /x log -3 && rg 'a > b' src",
        ];
        let loud = [
            "gh api -X POST repos/o/r/issues/1/comments -f body=hi",
            "date +%H:%M > stamp.md",
            "launchctl bootstrap gui/501 x.plist",
            "sed -i '' s/a/b/ notes.md",
            "git commit -m 'x'",
            "python3 make.py",
            "echo $(touch x)",
        ];
        for (n, cmd) in quiet.iter().enumerate() {
            assert!(!nudged(n, "Bash", "command", cmd), "reads only: {cmd}");
        }
        for (n, cmd) in loud.iter().enumerate() {
            assert!(nudged(20 + n, "Bash", "command", cmd), "changes something: {cmd}");
        }
        let heredoc = "cat > merge.sh <<'EOF'\ngit add -A\nEOF";
        let home = home_with_nudge(&dir.path().join("heredoc"), serde_json::json!({"tool": "Bash", "input_pattern": "git add -A"}), serde_json::json!({}));
        let input = serde_json::json!({"tool_name": "Bash", "tool_input": {"command": heredoc}, "cwd": "/x", "session_id": "s"});
        assert_eq!(run_hook_script(script, &home, &input.to_string()).trim(), "", "text written by a heredoc is not a command");
        assert!(!nudged(40, "Write", "file_path", "/private/tmp/claude-501/s/1/scratchpad/a.html"));
        assert!(nudged(41, "Write", "file_path", "/x/.claude/output/a.html"));
    }

    #[test]
    fn a_nudge_can_look_at_the_file_instead_of_guessing_from_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let script = (NUDGE, 0.0);
        let nudged = |n: usize, trigger: serde_json::Value, path: &str, body: &str| {
            let home = home_with_nudge(&dir.path().join(n.to_string()), trigger, serde_json::json!({}));
            let input = serde_json::json!({"tool_name": "Edit", "tool_input": {"file_path": path, "new_string": body}, "cwd": "/x", "session_id": "s"});
            run_hook_script(script, &home, &input.to_string()).contains("[i-dream:")
        };
        // A temporary folder is a scratch path to the hook, and this repo may be a copy in one.
        let there = "/etc/hosts";
        let existing = serde_json::json!({"tool": "Edit", "on_existing": true});
        assert!(nudged(1, existing.clone(), there, "x"));
        assert!(!nudged(2, existing, "/x/new.md", "x"), "nothing there to overwrite");
        let rendered = serde_json::json!({"tool": "Edit", "content_pattern": "(^ {2}\\S.*\n){3}"});
        assert!(nudged(3, rendered.clone(), "/x/a.md", "  one\n  two\n  three\n"));
        assert!(!nudged(4, rendered, "/x/a.md", "# Title\n\nplain\n"));
    }

    #[test]
    fn hints_stay_quiet_when_the_prompt_says_to_hold() {
        let dir = tempfile::tempdir().unwrap();
        let script = (HINT, 0.0);
        let hinted = |n: usize, prompt: &str| {
            let home = dir.path().join(n.to_string());
            intervention_fixture(&home);
            run_hook_script(script, &home, &hint_payload(prompt, "s")).contains("[i-dream:")
        };
        let holding = ["continue the deploy but halt before prod", "deploy, then wait for me", "deploy it and ask me first", "STOP the deploy"];
        for (n, p) in holding.iter().enumerate() {
            assert!(!hinted(n, p), "{p}");
        }
        for (n, p) in ["deploy it", "deploy it all, don't stop until it is done", "deploy without asking"].iter().enumerate() {
            assert!(hinted(10 + n, p), "{p}");
        }
        assert!(hinted(20, "if rules say ask first, note it, and deploy"));
        let paste = |filler: usize| {
            format!("read this\n<pasted_content id=\"1\">\n{}deploy the daemon\n</pasted_content id=\"1\">", "log line\n".repeat(filler))
        };
        assert!(hinted(21, &paste(1)), "a short paste is often the owner's own notes");
        assert!(!hinted(22, &paste(300)), "a long one is a log");
    }

    #[test]
    fn a_paused_i_dream_adds_nothing_to_a_session() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        intervention_fixture(&home);
        let nudge = |sid: &str| {
            let input = serde_json::json!({"tool_name": "Bash", "tool_input": {"command": "rg -rn x ."},
                "cwd": "/x/proj", "session_id": sid});
            run_hook_script((NUDGE, 0.0), &home, &input.to_string())
        };
        let hint = |sid: &str| run_hook_script((HINT, 0.0), &home, &hint_payload("deploy it", sid));

        crate::pause::fake_policy(&home, "block");
        assert_eq!((hint("p1").trim(), nudge("p1").trim()), ("", ""));
        crate::pause::fake_policy(&home, "allow");
        assert!(hint("p2").contains("[i-dream:"));
        assert!(nudge("p2").contains("[i-dream:"));
    }

    #[test]
    fn a_nudge_shown_recently_waits_out_the_window_in_other_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        intervention_fixture(&home);
        let script = (NUDGE, 4.0);
        let input = |sid: &str| {
            serde_json::json!({"tool_name": "Bash", "tool_input": {"command": "rg -rn x ."},
                "cwd": "/x/proj", "session_id": sid})
            .to_string()
        };

        assert!(run_hook_script(script, &home, &input("sid-a")).contains("[i-dream:liveNudg]"));
        let other = run_hook_script(script, &home, &input("sid-b"));
        assert!(other.trim().is_empty(), "inside the window: {other}");
        age_recent_markers(&home);
        assert!(run_hook_script(script, &home, &input("sid-b")).contains("[i-dream:liveNudg]"));
    }

    fn intervention_fixture(home: &std::path::Path) {
        let dir = home.join(".claude/i-dream");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("interventions.json"),
            r#"[
  {"id":"liveNudge1234567","slug":"rg-replace","source":"atone-precheck",
   "form":"nudge","state":"live",
   "trigger":{"tool":"Bash","input_pattern":"\\brg\\s+-[a-z]*r","reads":true},
   "body":"rg -r is --replace; use rg -n alone.","created":"2026-07-24T00:00:00Z"},
  {"id":"shadNudge1234567","slug":"other","source":"atone-precheck",
   "form":"nudge","state":"shadow",
   "trigger":{"tool":"Bash","input_pattern":"rg","reads":true},
   "body":"shadow body","created":"2026-07-24T00:00:00Z"},
  {"id":"liveHint12345678","slug":"deploy-hint","source":"atone-precheck",
   "form":"hint","state":"live",
   "trigger":{"prompt_pattern":"deploy"},
   "body":"Deploys re-confirm per run.","created":"2026-07-24T00:00:00Z"},
  {"id":"brokenPat1234567","slug":"broken","source":"atone-precheck",
   "form":"nudge","state":"live",
   "trigger":{"tool":"Bash","input_pattern":"([unclosed"},
   "body":"never fires","created":"2026-07-24T00:00:00Z"}
]"#,
        )
        .unwrap();
    }

    /// A pattern that cannot be read skips its own nudge and no other.
    #[test]
    fn a_live_nudge_is_shown_and_a_shadow_one_only_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        intervention_fixture(&home);

        let input = serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": "rg -rn pattern src/"},
            "cwd": "/x/proj", "session_id": "sid-test"
        })
        .to_string();
        let stdout = run_hook_script((NUDGE, 0.0), &home, &input);

        let v: serde_json::Value =
            serde_json::from_str(stdout.trim()).expect("stdout is one JSON object");
        let ctx = v["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
        assert!(ctx.contains("[i-dream:liveNudg]"), "live nudge injects: {ctx}");
        assert!(ctx.contains("--replace"));
        assert!(!ctx.contains("shadow body"), "shadow never injects");
        assert!(!ctx.contains("never fires"), "broken pattern skips silently");

        let wf =
            std::fs::read_to_string(home.join(".claude/i-dream/would-fire.jsonl")).unwrap();
        assert_eq!(wf.lines().count(), 2, "live + shadow ledgered; broken not");
        assert!(wf.contains("liveNudge1234567") && wf.contains("shadNudge1234567"));
        assert!(wf.contains(r#""sid":"sid-test""#), "ledger rows carry sid: {wf}");
    }

    /// A trigger written by a model can take forever on the wrong text, and the session is waiting.
    #[test]
    fn a_pattern_that_runs_away_is_left_out_and_the_others_still_speak() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let idir = home.join(".claude/i-dream");
        std::fs::create_dir_all(&idir).unwrap();
        std::fs::write(
            idir.join("interventions.json"),
            // The slow one is last, so how busy the machine is cannot decide this test.
            r#"[{"id":"good123456789012","form":"nudge","state":"live","trigger":{"tool":"Bash","input_pattern":"^a"},"body":"still said"},
                {"id":"redos12345678901","slug":"s","source":"atone-precheck",
                "form":"nudge","state":"live",
                "trigger":{"tool":"Bash","input_pattern":"(a|a(?=a))+$"},
                "body":"never printed","created":"2026-07-24T00:00:00Z"}]"#,
        )
        .unwrap();
        let subject = format!("{}!", "a".repeat(40));
        let input = serde_json::json!({
            "tool_name": "Bash", "tool_input": {"command": subject},
            "cwd": "/x/proj", "session_id": "sid-redos"
        })
        .to_string();
        let stdout = run_hook_script((NUDGE, 0.0), &home, &input);
        assert!(!stdout.contains("never printed") && stdout.contains("still said"), "only the slow one is left out: {stdout}");
        assert!(matches!(finds("(a|a(?=a))+$", &subject, false), Found::TooSlow), "the pattern does run away");
    }

    fn hint_payload(prompt: &str, sid: &str) -> String {
        serde_json::json!({"prompt": prompt, "cwd": "/x/proj", "session_id": sid,
            "hook_event_name": "UserPromptSubmit"})
        .to_string()
    }

    #[test]
    fn a_hint_is_shown_once_a_session_in_the_shape_the_harness_reads() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        intervention_fixture(&home);
        let script = (HINT, 0.0);

        let out = run_hook_script(script, &home, &hint_payload("please deploy the daemon", "sid-hint-1"));
        let v: serde_json::Value = serde_json::from_str(out.trim()).expect("one JSON object");
        assert_eq!(v["hookSpecificOutput"]["hookEventName"], "UserPromptSubmit");
        assert!(v.get("additionalContext").is_none(), "no top-level additionalContext");
        let ctx = v["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
        assert!(ctx.starts_with("[i-dream:liveHint]"), "tagged with id8: {ctx}");
        assert!(ctx.contains("Deploys re-confirm"));

        let wf = std::fs::read_to_string(home.join(".claude/i-dream/would-fire.jsonl")).unwrap();
        assert!(wf.contains(r#""surface":"prompt""#), "prompt-surface row: {wf}");

        let again = run_hook_script(script, &home, &hint_payload("deploy again", "sid-hint-1"));
        assert!(again.trim().is_empty(), "same hint, same session: silent: {again}");
        let other = run_hook_script(script, &home, &hint_payload("deploy again", "sid-hint-2"));
        assert!(other.contains("[i-dream:liveHint]"), "a new session sees it again");

        let miss = run_hook_script(script, &home, &hint_payload("unrelated words", "sid-hint-3"));
        assert!(miss.trim().is_empty(), "no match, no stdout: {miss}");
    }

    #[test]
    fn a_prompt_gets_two_hints_at_most_and_one_about_continuing() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let idir = home.join(".claude/i-dream");
        std::fs::create_dir_all(&idir).unwrap();
        let mk = |id: &str, pat: &str| {
            serde_json::json!({"id": id, "slug": "s", "source": "atone-precheck",
                "form": "hint", "state": "live", "trigger": {"prompt_pattern": pat},
                "body": format!("body {id}"), "created": "2026-07-24T00:00:00Z"})
        };
        let items = serde_json::json!([
            mk("8c24512f00000000", "continue"),
            mk("65cfe4c200000000", "continue"),
            mk("aaaaaaaa00000000", "continue"),
            mk("bbbbbbbb00000000", "continue"),
            mk("cccccccc00000000", "continue"),
        ]);
        std::fs::write(idir.join("interventions.json"), items.to_string()).unwrap();
        let out = run_hook_script((HINT, 0.0), &home, &hint_payload("continue", "sid-cap"));
        let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        let ctx = v["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
        assert_eq!(ctx.lines().count(), 2, "cap of 2: {ctx}");
        assert!(ctx.contains("8c24512f"), "first of the family wins: {ctx}");
        assert!(!ctx.contains("65cfe4c2"), "second of the family dropped: {ctx}");
        assert!(ctx.contains("aaaaaaaa"));
    }

    #[test]
    fn a_prompt_a_program_wrote_gets_no_hints_and_leaves_no_record() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        intervention_fixture(&home);
        assert_eq!(run_hook_script((HINT, 0.0), &home, &hint_payload("You are a juror. deploy", "s")), "");
        assert!(!home.join(".claude/i-dream/would-fire.jsonl").exists());
    }

    #[test]
    fn a_nudge_is_shown_once_a_session_and_every_match_is_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        intervention_fixture(&home);
        let call = |sid: &str| {
            let input = serde_json::json!({"tool_name": "Bash", "tool_input": {"command": "rg -rn x ."}, "cwd": "/x/proj", "session_id": sid});
            run_hook_script((NUDGE, 0.0), &home, &input.to_string())
        };
        assert!(call("a").contains("[i-dream:liveNudg]"));
        assert_eq!(call("a"), "");
        assert!(call("b").contains("[i-dream:liveNudg]"));
        let record = std::fs::read_to_string(home.join(".claude/i-dream/would-fire.jsonl")).unwrap();
        assert_eq!(record.lines().count(), 6, "three calls, a live and a shadow match each");
    }

    #[test]
    fn a_note_test_keeps_each_note_from_half_the_sessions_and_says_which() {
        let dir = tempfile::tempdir().unwrap();
        let home = home_with_nudge(dir.path(), serde_json::json!({"tool": "Edit"}), serde_json::json!({}));
        let set = |from: u64, until: u64| std::fs::write(home.join(NOTE_TEST), json!({"seed": "s", "from": from, "until": until}).to_string()).unwrap();
        let spoke = |sid: &str| {
            let input = json!({"tool_name": "Edit", "tool_input": {"file_path": "/x/a.rs"}, "cwd": "/x", "session_id": sid, "tool_use_id": "call-1"});
            !run_hook_script((NUDGE, 4.0), &home, &input.to_string()).is_empty()
        };
        set(now() - 10, now() + 100);
        let told = (0..200).filter(|n| spoke(&format!("t{n}"))).count();
        assert!((75..=125).contains(&told), "{told} of 200");
        let rows = |file: &str| -> Vec<Value> { std::fs::read_to_string(home.join(file)).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect() };
        let log = rows(NOTE_TEST_LOG);
        assert_eq!((log.len(), log.iter().filter(|r| r["shown"] == true).count()), (200, told));
        assert_eq!(log[0]["call"], "call-1");
        let kept = rows(".claude/i-dream/would-fire.jsonl").iter().filter(|r| r["kept"] == true).count();
        assert_eq!(kept, 200 - told, "a note kept back is a match, and not one that was shown");
        let quiet = log.iter().find(|r| r["shown"] == false).unwrap()["sid"].as_str().unwrap();
        assert!(!spoke(quiet), "a session keeps its side");
        set(now() - 100, now() - 1);
        age_recent_markers(&home);
        assert!(spoke("u1") && !spoke("u2"), "over: a note is said again, and waits its hours between sessions");
        assert_eq!(rows(NOTE_TEST_LOG).len(), 200);
    }

    #[test]
    fn a_session_shown_a_note_by_an_older_version_is_not_shown_it_again() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        intervention_fixture(&home);
        // The marker the Python hook wrote: the first 16 letters of the id's sha1.
        let marker = home.join(".claude/.inject-once/idream-nudge/s-old/4b39e8b52936d023");
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(marker, "").unwrap();
        let input = serde_json::json!({"tool_name": "Bash", "tool_input": {"command": "rg -rn x ."}, "cwd": "/x/proj", "session_id": "old"});
        assert_eq!(run_hook_script((NUDGE, 0.0), &home, &input.to_string()), "");
    }

    #[test]
    fn a_pattern_written_for_python_means_the_same_here() {
        let yes = |p: &str, s: &str| matches!(finds(p, s, false), Found::Yes);
        assert!(yes(r"\.html$", "/x/a.html\n"), "$ also matches before a closing newline");
        assert!(!yes(r"\.html$", "/x/a.html\nmore"));
        assert!(yes(r"^a\Z", "a") && !yes(r"^a\Z", "a\n"));
        assert!(yes(r"^x{,2}y", "y"));
        assert!(yes(r"[[x]", "[") && yes(r"[a&&b]", "&"), "plain characters in a class");
        assert!(yes(r"^git commit(?!.*--amend)", "GIT COMMIT -m x") && !yes(r"^git commit(?!.*--amend)", "git commit --amend"));
        assert!(yes("(?m)^git push$", "git push\npwd"), "each line has its own end");
        assert!(yes(r"(?a)\bapproved\b", "approved") && yes(r"(?ai)^x", "X"), "alphabet flags change nothing");
        assert!(matches!(finds("([unclosed", "x", false), Found::Broken));
    }

    #[test]
    fn the_text_a_heredoc_writes_is_taken_out_however_long_it_is() {
        let cut = without_written_text;
        assert_eq!(cut("cat > a <<'EOF'\ngit add -A\n  EOF\ngit push"), "cat > a <<'EOF'\n\ngit push");
        assert_eq!(cut("a <<X\n1\nXY\n2\nX\nb <<Y\n3\nY"), "a <<X\n\nb <<Y\n");
        assert_eq!(cut("cat <<EOF\nnever closed"), "cat <<EOF\nnever closed");
        let long = format!("cat <<EOF\n{}x\nEOF", "\n".repeat(50_000));
        assert_eq!(cut(&long), "cat <<EOF\n", "blank lines once crashed this");
    }

    #[test]
    fn the_daemons_rules_come_with_the_prompt_and_a_tool_is_reported() {
        use std::io::{BufRead, Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("d.sock");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let daemon = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut asked = String::new();
            std::io::BufReader::new(conn.try_clone().unwrap()).read_line(&mut asked).unwrap();
            conn.write_all(b"[i-dream rule] Reconcile ledger exports").unwrap();
            drop(conn);
            let mut told = String::new();
            listener.accept().unwrap().0.read_to_string(&mut told).unwrap();
            [asked, told].map(|s| serde_json::from_str::<serde_json::Value>(&s).unwrap())
        });
        // No interventions file in this home: hints are absent, rules still arrive.
        let at = Surface { home: dir.path(), priming_hours: 0.0 };
        let prompt = r#"{"prompt":"reconcile the ledger exports, then what is left to do?","session_id":"s","cwd":"/x"}"#;
        let shown = on_prompt(&at, &sock, Some("cli"), prompt).unwrap();
        assert_eq!(shown["hookSpecificOutput"]["additionalContext"], "[i-dream rule] Reconcile ledger exports");
        let activity = dir.path().join("active");
        after_tool(&sock, &activity, r#"{"tool_name":"Bash","tool_input":{}}"#);
        assert!(activity.exists());
        let [asked, told] = daemon.join().unwrap();
        assert_eq!((asked["event"].as_str(), asked["entrypoint"].as_str()), (Some("prompt_rules"), Some("cli")));
        assert!(asked["prompt_words"].as_array().unwrap().iter().any(|w| w == "ledger"), "{asked}");
        assert_eq!(asked["asks"], serde_json::json!(["status"]));
        assert_eq!((told["event"].as_str(), told["tool"].as_str()), (Some("tool_use"), Some("Bash")));
    }
}
