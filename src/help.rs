//! The help pages: what i-dream can do, on one screen.
//!
//! The front page shows the commands a person types, grouped by why they would,
//! and `help more` the sources and the upkeep. A command says what it does once,
//! in the first line of its comment in `cli.rs`.

use clap::CommandFactory;
use std::io::IsTerminal;

const WHAT: &str = "i-dream: learns from your Claude Code sessions and reminds new ones";

const FRONT: [(&str, &[&str]); 4] = [
    ("LOOK", &["status", "reader", "reflect", "verify"]),
    ("WHAT SESSIONS ARE TOLD", &["promotions", "thread", "pin", "brief-projects"]),
    ("RUN", &["start", "stop", "dream", "jobs"]),
    ("SET UP", &["hooks", "service", "widget", "config"]),
];
const MORE: [(&str, &[&str]); 3] = [
    ("SOURCES", &["index", "transcripts", "domain", "contract"]),
    ("SEE WHAT CHANGED", &["snapshot-diff", "drift", "curves", "inspect", "dashboard"]),
    (
        "UPKEEP",
        &["compile", "smell", "firings-scan", "relink", "auto-intentions", "graph-metrics", "views", "prune-patterns", "prune"],
    ),
];
const EXAMPLES: [(&str, &[(&str, &str)]); 3] = [
    (
        "LOOK",
        &[
            ("status", "daemon, parts, scheduled jobs"),
            ("reader", "what keeps going wrong"),
            ("reflect", "which mistakes are rising"),
            ("status --json", "the same for a script"),
        ],
    ),
    (
        "WHAT SESSIONS ARE TOLD",
        &[
            ("promotions", "every hint and nudge, and its state"),
            ("promotions --demote 8c24512f", "switch one off"),
            ("promotions --gate 469cc32b", "let one hold a call, once a session"),
        ],
    ),
    (
        "RUN",
        &[
            ("reader recon", "read every record now, then the paid parts"),
            ("reader run --dry-run", "name this week's problems, no page"),
            ("snapshot-diff", "what the last dream changed"),
            ("prune --dry-run", "what would be trimmed"),
        ],
    ),
];

/// The page for this command line, and its exit code. None when clap should answer.
pub fn page(args: &[String]) -> Option<(String, i32)> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        [] => Some((front(), 2)),
        ["-h" | "--help" | "help"] => Some((front(), 0)),
        ["help", "more"] => Some((commands(&format!("{WHAT}\n"), &MORE), 0)),
        ["examples"] => Some((examples(), 0)),
        _ => None,
    }
}

/// Print a page, in colour only when both streams are a terminal that wants it.
pub fn print(page: &str) {
    let plain = !(std::io::stdout().is_terminal() && std::io::stderr().is_terminal())
        || std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty())
        || std::env::var_os("TERM").is_some_and(|v| v == "dumb");
    let text = if plain { page.replace(TITLE, "").replace(NAME, "").replace(END, "") } else { page.to_string() };
    // A reader that closes early, such as head, is not a failure.
    let _ = std::io::Write::write_all(&mut std::io::stdout(), text.as_bytes());
}

const TITLE: &str = "\x1b[1;37m";
const NAME: &str = "\x1b[36m";
const END: &str = "\x1b[0m";

/// Where a command's description starts, past the longest name.
const COLUMN: usize = 19;

fn title(text: &str) -> String {
    format!("\n{TITLE}{text}{END}\n")
}

fn row(name: &str, what: &str, column: usize) -> String {
    format!("  {NAME}{name}{END}{}{what}\n", " ".repeat(column.saturating_sub(name.chars().count()).max(2)))
}

fn front() -> String {
    let head = format!(
        "{WHAT}\n{}  i-dream <command> [options]\n{}{}{}{}",
        title("USAGE"),
        title("EXAMPLES"),
        row("i-dream status", "is it working", 24),
        row("i-dream reader", "what keeps going wrong", 24),
        row("i-dream promotions", "what sessions are told", 24),
    );
    let mut out = commands(&head, &FRONT);
    out += &title("HELP");
    out += &row("<command> -h", "one command and its options", COLUMN);
    out += &row("help more", "sources, changes and upkeep", COLUMN);
    out += &row("examples", "worked commands", COLUMN);
    out += &row("-c, --config FILE", "another settings file", COLUMN);
    out += &row("-V", "the version", COLUMN);
    out
}

fn commands(head: &str, groups: &[(&str, &[&str])]) -> String {
    let cli = crate::cli::Cli::command();
    let mut out = head.to_string();
    for (name, members) in groups {
        out += &title(name);
        for member in *members {
            let what = cli.find_subcommand(member).and_then(|c| c.get_about()).map(|a| a.to_string()).unwrap_or_default();
            out += &row(member, &what, COLUMN);
        }
    }
    out
}

fn examples() -> String {
    let mut out = "i-dream examples: worked commands, grouped by job\n".to_string();
    for (name, rows) in EXAMPLES {
        out += &title(name);
        for (command, what) in rows {
            out += &row(&format!("i-dream {command}"), what, 40);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn text(args: &[&str]) -> String {
        page(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>()).unwrap().0
    }

    #[test]
    fn every_command_is_on_a_page_once_and_says_what_it_does_in_one_line() {
        let mut listed: Vec<&str> = FRONT.iter().chain(&MORE).flat_map(|(_, names)| names.iter().copied()).collect();
        let cli = crate::cli::Cli::command();
        let mut real: Vec<&str> = cli.get_subcommands().filter(|c| !c.is_hide_set()).map(|c| c.get_name()).collect();
        listed.sort_unstable();
        real.sort_unstable();
        assert_eq!(listed, real);
        let mut bad = vec![];
        let mut open: Vec<(String, usize, &clap::Command)> = vec![("i-dream".into(), 64, &cli)];
        while let Some((name, limit, command)) = open.pop() {
            for c in command.get_subcommands().filter(|c| !c.is_hide_set()) {
                let what = c.get_about().map(|a| a.to_string()).unwrap_or_default();
                if what.is_empty() || what.chars().count() > limit {
                    bad.push(format!("{name} {}: {what:?}", c.get_name()));
                }
                open.push((format!("{name} {}", c.get_name()), 80, c));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn the_front_page_fits_a_screen_and_names_the_others() {
        let front = text(&["-h"]);
        assert!(front.starts_with("i-dream: "));
        assert!(front.lines().count() <= 40, "{} lines", front.lines().count());
        assert!(front.contains("help more") && front.contains("examples"));
        assert_eq!(page(&[]).unwrap().1, 2, "nothing typed is a mistake, and still gets the page");
        assert!(page(&["status".into(), "-h".into()]).is_none(), "clap answers for one command");
    }

    #[test]
    fn every_example_is_a_command_it_accepts() {
        for (command, _) in EXAMPLES.iter().flat_map(|(_, rows)| rows.iter()) {
            let words = std::iter::once("i-dream").chain(command.split(' '));
            assert!(crate::cli::Cli::try_parse_from(words).is_ok(), "{command}");
        }
    }
}
