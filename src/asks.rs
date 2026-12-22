//! What a prompt asks for, and which rules are about that.
//!
//! Sharing two words is not being on topic: "access" and "internal" sit in a
//! question about cloud permissions and in a rule about clear writing. So a rule
//! also has to be about the kind of thing the prompt asks for. The prompt side
//! runs in the hook, which has the words in order; the rule side runs here.

/// (kind, a regex over the prompt, phrases found in a rule of that kind)
const KINDS: [(&str, &str, &[&str]); 7] = [
    (
        "status",
        concat!(
            r"\b(status|task list|work list|to-?do list|open (threads|items|work)|pending work|state of (work|things)|latest state|next steps",
            r"|what('s| is| are| all| else)?\b[^.?\n]{0,30}\b(next|left|done|pending|remaining)",
            r"|things to do next|unfinished|finish up|catch ?up on)\b|^\s*/catchup\b",
        ),
        &[
            "task list", "task-list", "open items", "open obligations", "obligations", "open callouts", "completion audit",
            "completion checklist", "completion claim", "reconcile", "background jobs", "background work", "declaring any",
            "declaring done", "visible reply", "visible layer", "cannot see",
        ],
    ),
    (
        "writing",
        concat!(
            r"\b(write|draft|rewrite|document|summari[sz]e)\b",
            r"|\b(readme|claude\.md|changelog|release notes|pr description|proposal|blog post)\b",
        ),
        &[
            "prose", "em dash", "em-dash", "bold", "the reader", "drafting", "document exists", "format", "framing", "gloss",
            "plain-language", "human-readable", "reply or doc",
        ],
    ),
    (
        "ui",
        r"\b(ui|ux|screen|layout|sidebar|modal|dashboard|mock-?ups?|mocks?|visual(ly|s)?|css|colou?rs?|theme)\b",
        &["visual", "hierarchy", " ui ", "layout", "render", "shared component"],
    ),
    (
        "change",
        r"\b(implement|refactor|migrate|rename|restore|ensure [^.\n]{0,40}(updated|implemented))\b",
        &["surface", "affected by", "verification script", "gate checks", "gate scripts", "smoke", "shared layer", "shared component"],
    ),
    (
        "claim",
        r"\b(audit|verify|fact.?check|is it true|are you sure|double.?check)\b",
        &["structural claims", "verify claims", "primary source", "reading the relevant source"],
    ),
    (
        "drive",
        r"\b(keep going|carry on|continue|through the night|overnight|finish (it|all|everything|up))\b",
        &["end a turn", "ending a turn", "turn boundary", "commitment", "future intent", "follow-through", "stop condition"],
    ),
    ("keepwarm", r"\bkeep.?warm\b", &["idle-warm", "keep-warm"]),
];

/// The prompt side as a Python dict of regexes, for the hook script.
pub fn prompt_patterns() -> String {
    let map: serde_json::Map<String, serde_json::Value> = KINDS.iter().map(|(k, p, _)| (k.to_string(), (*p).into())).collect();
    serde_json::Value::Object(map).to_string()
}

/// Is this rule about something the prompt asked for? A rule of no known kind is
/// about nothing in particular, so it never is.
pub fn rule_answers(rule: &str, asked: &[String]) -> bool {
    let rule = format!(" {} ", rule.to_lowercase());
    KINDS.iter().any(|(kind, _, phrases)| asked.iter().any(|a| a == kind) && phrases.iter().any(|p| rule.contains(p)))
}
