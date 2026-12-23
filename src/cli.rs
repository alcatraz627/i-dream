use clap::builder::styling::{AnsiColor, Styles};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

/// A command's own help, coloured like the front page (`help.rs`). clap draws it
/// plain when piped, and has one style for commands and flags.
const HELP_STYLES: Styles = Styles::styled()
    .header(AnsiColor::BrightWhite.on_default().bold())
    .usage(AnsiColor::BrightWhite.on_default().bold())
    .literal(AnsiColor::Cyan.on_default())
    .placeholder(AnsiColor::Green.on_default());

/// i-dream: learns from your Claude Code sessions and reminds new ones
#[derive(Parser)]
#[command(name = "i-dream", version, about, styles = HELP_STYLES)]
pub struct Cli {
    /// Path to config file
    #[arg(short, long, default_value = "~/.claude/subconscious/config.toml")]
    pub config: PathBuf,

    /// Log level (debug, info, warn, error)
    #[arg(long)]
    pub log_level: Option<String>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Start the daemon
    Start {
        /// Run as a background daemon
        #[arg(short, long)]
        daemonize: bool,
    },

    /// Stop the daemon
    Stop,

    /// Is the daemon up, and is each part healthy
    Status {
        /// Deep diagnosis: full lane table, scheduled-job fires, log
        /// noise counts, and binary/daemon freshness checks.
        #[arg(short, long)]
        verbose: bool,
        /// Emit the full report (verbose sections included) as JSON.
        #[arg(long)]
        json: bool,
    },

    /// Everything i-dream knows about, as one searchable list
    ///
    /// The menu's ⌘K reads the JSON.
    Index {
        /// Emit the full list as JSON; without it, print counts per kind.
        #[arg(long)]
        json: bool,
    },

    /// Does the pipeline produce its results; exits 1 on a failing row
    ///
    /// The rows are described in docs/35-outcome-contract.md.
    Verify {
        /// Replay the journal-backed rows for every day the journal covers
        #[arg(long)]
        history: bool,
        /// Emit the report as JSON
        #[arg(long)]
        json: bool,
    },

    /// Run a dream cycle now (paid)
    Dream {
        /// Run specific phase only (sws, rem, wake, or all)
        #[arg(default_value = "all")]
        phase: DreamPhase,

        /// Reprocess all sessions from scratch (resets processed state).
        /// Without --modules, resets all modules. With --modules, resets only
        /// the specified modules before running.
        #[arg(long)]
        backlog: bool,

        /// Modules to reset when using --backlog (comma-separated).
        /// Options: dreaming, introspection, metacog, valence, all.
        /// Defaults to "all" if --backlog is used without --modules.
        #[arg(long, value_delimiter = ',')]
        modules: Option<Vec<String>>,
    },

    /// One module's stored state
    Inspect {
        /// Module name: dreaming, metacog, intuition, introspection, prospective
        module: String,
    },

    /// Connect i-dream to Claude Code, or take it out
    Hooks {
        #[command(subcommand)]
        action: HookAction,
    },

    /// Keep the daemon running across restarts (launchd)
    ///
    /// Installs a LaunchAgent that starts the daemon at login, restarts it after a crash
    /// and keeps its errors in the log folder.
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },

    /// The first dashboard, as one HTML page
    Dashboard {
        /// Suppress opening the dashboard in the default browser.
        #[arg(long)]
        no_open: bool,
        /// Run the test suite and bake pass/fail results into the dashboard.
        #[arg(long)]
        run_tests: bool,
    },

    /// Recount the patterns graph: links, hubs, lone patterns
    ///
    /// Writes dreams/graph-metrics.json, which both dashboards read.
    GraphMetrics {
        /// Also write a snapshot of the current patterns + associations
        /// to dreams/snapshots/<ts>.json (enables cycle-diff in the UI).
        #[arg(long)]
        snapshot: bool,
    },

    /// How often each mistake came back, over time
    ///
    /// Reads the atone ledger and writes ~/.claude/i-dream/derived/curves.json.
    Curves,

    /// Find where sessions quoted a lesson they were shown
    ///
    /// A quoted lesson counts as used; one shown and never quoted is recorded as unused.
    /// Each session is read once. The daemon also runs this every cycle.
    FiringsScan,

    /// Turn repeated mistakes into hints and nudges (paid when new)
    ///
    /// A mistake qualifies once it was recorded twice and has a check written for it.
    /// The result starts in the shadow state. The daemon also runs this every cycle.
    Compile,

    /// Grade new insights harshly with a second model (paid when new)
    ///
    /// Grades how specific, actionable, new and well founded each one is, and appends to
    /// derived/smell.jsonl. It is not on a schedule.
    Smell,

    /// Hints and nudges: which are live, and switch one
    ///
    /// A hint goes live once enough sessions would have seen it. A nudge waits for a
    /// switch here, unless two weekly pages in a row went unanswered.
    Promotions {
        /// Promote an intervention to live by id (8-char prefix ok).
        #[arg(long)]
        promote: Option<String>,
        /// Demote an intervention back to shadow by id (8-char prefix ok).
        #[arg(long)]
        demote: Option<String>,
        /// Make a live nudge hold the call once a session, by id (8-char prefix ok).
        #[arg(long)]
        gate: Option<String>,
        /// Make a gate a note again, by id (8-char prefix ok).
        #[arg(long)]
        ungate: Option<String>,
        /// Render the browsable HTML view (dark/light, filter chips,
        /// click-to-copy flip commands) and open it in the browser.
        #[arg(long)]
        html: bool,
    },

    /// Write the brief each project's sessions start with (paid)
    ///
    /// Covers every project with three patterns or more.
    BriefProjects {
        /// Generate only the brief for this specific cwd / project_id.
        /// Accepts both "/Users/.../path" and "-Users-...-path" forms.
        #[arg(long)]
        cwd: Option<String>,
        /// Only delete briefs for seat paths, short-name twins and vanished
        /// directories; generate nothing (no model calls).
        #[arg(long)]
        prune: bool,
    },

    /// Retired 2026-10; see docs/29 §2.6.
    #[command(hide = true)]
    Briefing {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        rest: Vec<String>,
    },

    /// What keeps going wrong, found across every local record
    ///
    /// With no action it prints the latest findings.
    Reader {
        #[command(subcommand)]
        action: Option<ReaderAction>,
        /// Print the latest findings as JSON
        #[arg(long)]
        json: bool,
    },

    /// Run a scheduled job early, or hold it
    Jobs {
        #[command(subcommand)]
        action: JobsAction,
    },

    /// Reconnect insights to the patterns they came from
    ///
    /// Drops links to patterns that are gone and archives insights with no evidence left.
    /// The daemon does this every cycle.
    Relink {
        /// Report what would change without writing
        #[arg(long)]
        dry_run: bool,
    },

    /// Whose sessions i-dream reads: people, headless runs, seats
    ///
    /// Only people's sessions feed what it learns.
    Transcripts {
        /// Print the counts as JSON
        #[arg(long)]
        json: bool,
    },

    /// The settings, and change one
    Config {
        /// Print the settings report as JSON
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        action: Option<ConfigAction>,
    },

    /// The menu bar app: install, open, remove
    Widget {
        #[command(subcommand)]
        action: WidgetAction,
    },

    /// The sources i-dream reads, and switch one on or off
    Domain {
        #[command(subcommand)]
        action: DomainAction,
    },

    /// Retired 2026-10; see docs/29 §2.6.
    #[command(hide = true)]
    Digest {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        rest: Vec<String>,
    },

    /// Retired 2026-10; see docs/29 §2.6.
    #[command(hide = true)]
    InsightDigest {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        rest: Vec<String>,
    },

    /// Retired 2026-10; see docs/29 §2.6.
    #[command(hide = true)]
    DreamPass {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        rest: Vec<String>,
    },

    /// Rebuild the per-type lists other tools read
    ///
    /// Writes ~/.claude/i-dream/derived/views/. Every item has a stable id, its age and its
    /// near-duplicates, and every file states its real total.
    Views,

    /// How another tool sends its events to i-dream
    ///
    /// Point that tool's agent here. --install writes it to ~/.claude/i-dream/CONTRACT.md
    Contract {
        /// Write the contract to ~/.claude/i-dream/CONTRACT.md instead of stdout.
        #[arg(long)]
        install: bool,
    },

    /// Retired 2026-10; see docs/29 §2.6.
    #[command(hide = true)]
    Cron {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        rest: Vec<String>,
    },

    /// Save an insight from this session for the next dream
    ///
    /// Writes to ~/.claude/pinned/events.jsonl. The /pin-for-dream skill uses it.
    /// Format: docs/18-pinned-insights-build.md
    Pin {
        #[command(subcommand)]
        action: PinAction,
    },

    /// Open questions carried from day to day
    ///
    /// A question closes when its file is edited, or after 14 days.
    Thread {
        #[command(subcommand)]
        action: ThreadAction,
    },

    /// Retired 2026-10; see docs/29 §2.6.
    #[command(hide = true)]
    Board {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        rest: Vec<String>,
    },

    /// Is the guidance working: each mistake, rising or falling
    Reflect {
        /// Emit machine-readable JSON (summary counts + per-pattern rows)
        /// instead of the table. Consumed by the menu-bar widget.
        #[arg(long)]
        json: bool,
    },

    /// Retired 2026-10; see docs/29 §2.6.
    #[command(hide = true)]
    Review {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        rest: Vec<String>,
    },

    /// Retired 2026-10; see docs/29 §2.6.
    #[command(hide = true)]
    Audit {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        rest: Vec<String>,
    },

    /// What the last dream cycle changed
    ///
    /// Compares two snapshots written by graph-metrics --snapshot.
    SnapshotDiff {
        /// First snapshot — accepts a bare timestamp like "20260502T143000"
        /// (matches a file in dreams/snapshots/) or a full path. If
        /// omitted, defaults to the second-most-recent snapshot.
        #[arg(long)]
        from: Option<String>,
        /// Second snapshot. If omitted, defaults to the most-recent
        /// snapshot in dreams/snapshots/.
        #[arg(long)]
        to: Option<String>,
        /// Confidence shift threshold (absolute). Patterns whose
        /// confidence moved by less than this are not reported as shifts.
        #[arg(long, default_value_t = 0.05)]
        shift_threshold: f64,
    },

    /// Which kinds of insight lost confidence this week
    ///
    /// Compares the last seven days with the seven before.
    Drift {
        /// Drop threshold as a fraction (0.10 = 10% relative drop).
        #[arg(long, default_value_t = 0.10)]
        threshold: f64,
        /// Emit one JSON object per drift event (machine-readable).
        #[arg(long)]
        json: bool,
    },

    /// Turn strong insights into rules for new sessions
    ///
    /// Each insight becomes a rule once.
    AutoIntentions {
        /// Preview without writing intentions or mutating associations.
        #[arg(long)]
        dry_run: bool,
        /// Confidence threshold. Below this, associations are skipped.
        #[arg(long, default_value_t = 0.85)]
        min_confidence: f64,
    },

    /// Clear out old, weak patterns; a backup is kept
    ///
    /// By default: confidence under 0.4 and not seen for 60 days. The removed ones go to
    /// dreams/pruned/ first, and --restore brings them back.
    PrunePatterns {
        /// Preview without modifying patterns.json.
        #[arg(long)]
        dry_run: bool,
        /// Confidence cutoff. Patterns at or above are kept.
        #[arg(long, default_value_t = 0.4)]
        max_confidence: f64,
        /// Dormancy cutoff in days. Patterns seen within this window are kept.
        #[arg(long, default_value_t = 60)]
        days: i64,
        /// Restore patterns from a previously-written backup file. Accepts
        /// either a bare timestamp ("20260502-1310") matching a file in
        /// dreams/pruned/, or a full path to a backup JSON.
        #[arg(long)]
        restore: Option<String>,
    },

    /// Trim the oldest log lines
    Prune {
        /// Preview what would be removed without actually modifying any files.
        #[arg(long)]
        dry_run: bool,

        /// Maximum hook events to keep in logs/events.jsonl.
        #[arg(long, default_value_t = 10_000)]
        keep_events: usize,

        /// Maximum metacog activity entries to keep in metacog/activity.jsonl.
        #[arg(long, default_value_t = 10_000)]
        keep_activity: usize,

        /// Maximum signal entries to keep in logs/signals.jsonl.
        #[arg(long, default_value_t = 5_000)]
        keep_signals: usize,

        /// Maximum dream journal entries to keep in dreams/journal.jsonl.
        #[arg(long, default_value_t = 100)]
        keep_journal: usize,
    },
}

#[derive(Clone, Debug, clap::ValueEnum)]
pub enum DreamPhase {
    Sws,
    Rem,
    Wake,
    All,
}

#[derive(Subcommand)]
pub enum HookAction {
    /// Install hooks into Claude Code settings
    Install,
    /// Remove hooks from Claude Code settings
    Uninstall,
    /// Show hook status
    Status,
}

#[derive(Subcommand)]
pub enum ServiceAction {
    /// Install the LaunchAgent and bootstrap it into launchd
    Install,
    /// Bootout the LaunchAgent and remove the plist
    Uninstall,
    /// Start (or restart) the installed service via launchctl kickstart
    Start,
    /// Stop the service via launchctl stop (the agent will NOT auto-restart)
    Stop,
    /// Show launchctl print + PID-file liveness
    Status,
    /// Tail the latest rolling log file
    Logs {
        /// Number of lines to show from the end (default: 50)
        #[arg(short, long, default_value_t = 50)]
        lines: usize,
    },
}

#[derive(Subcommand)]
pub enum WidgetAction {
    /// Launch the installed widget, or the in-tree build
    Start,
    /// Quit the widget cleanly so launchd does not relaunch it
    Stop,
    /// Stop then start the widget
    Restart,
    /// Compile tools/widget2 into tools/widget2/build/
    Build,
    /// Show build freshness, install, running and at-login state
    Status,
    /// Tail ~/Library/Logs/i-dream-bar/i-dream-bar.log
    Logs {
        /// Number of lines to show (default: 50)
        #[arg(short, long, default_value_t = 50)]
        lines: usize,
    },
    /// Register as a LaunchAgent (auto-start on login)
    Install,
    /// Remove the LaunchAgent registration
    Uninstall,
}

#[derive(Subcommand)]
pub enum ConfigAction {
    /// Change one setting a UI may change (run with a wrong key to list them)
    Set {
        /// Dotted key, e.g. modules.metacog.enabled
        key: String,
        /// New value
        value: String,
    },
}

#[derive(clap::Subcommand, Debug)]
pub enum PinAction {
    /// Add a new pinned insight. Required: text (or --from-json).
    Add {
        /// Brief description of the insight (omit when using --from-json).
        text: Option<String>,
        /// Session id (auto-set by skill from $CLAUDE_SESSION_ID).
        #[arg(long)]
        session_id: Option<String>,
        /// Path to the originating session transcript.
        #[arg(long)]
        transcript: Option<String>,
        /// Working directory at pin time.
        #[arg(long)]
        cwd: Option<String>,
        /// Files referenced — "path" or "path:lineA-lineB". Repeat for multiple.
        #[arg(long = "file")]
        files: Vec<String>,
        /// One of: investigate (default) | monitor | graduate | note.
        #[arg(long)]
        framing: Option<String>,
        /// Tool-signature hints for the dream pass — e.g. "Edit:*.rs".
        #[arg(long = "tool-signature")]
        tool_signatures: Vec<String>,
        /// Dream cycles before auto-archive (default 2).
        #[arg(long, default_value_t = 2)]
        decay_cycles: u32,
        /// Read full PinEvent JSON from stdin (skill mode).
        #[arg(long = "from-json")]
        from_json: bool,
        /// Mark the whole session as worth a read; the text says why, in one line.
        /// The session is the one this runs in unless --session-id names another.
        #[arg(long, conflicts_with_all = ["from_json", "framing"])]
        session: bool,
        /// With --session: what kind of session it was, e.g. "correction-loop".
        #[arg(long = "trait", requires = "session")]
        session_trait: Option<String>,
        /// With --session: how soon it should be read.
        #[arg(long, requires = "session", value_parser = ["low", "normal", "high"])]
        priority: Option<String>,
    },
    /// List active pins. With --include-archived, also shows archived count.
    List {
        #[arg(long)]
        include_archived: bool,
    },
    /// Print one pin's full JSON.
    Show { id: String },
    /// Mark a pin for archival on next consolidate.sh run.
    Resolve { id: String },
    /// List archived pins (decayed past 2 cycles).
    Archived {
        /// Only show archives from this date forward (YYYY-MM-DD).
        #[arg(long)]
        since: Option<String>,
    },
}

#[derive(clap::Subcommand, Debug)]
pub enum ThreadAction {
    /// Open a new thread (a loose end to keep visible across days).
    Add {
        /// The loose end, one line.
        text: String,
        /// Optional file whose edit (after now) auto-resolves the thread.
        #[arg(long)]
        target_file: Option<String>,
    },
    /// List open threads (add --all to include resolved).
    List {
        #[arg(long)]
        all: bool,
    },
    /// Resolve a thread by id.
    Resolve { id: String },
    /// Reopen a resolved thread by id.
    Reopen { id: String },
}

#[derive(clap::Subcommand, Debug)]
pub enum ReaderAction {
    /// The daily job: read every record and join it, then the paid parts
    ///
    /// Writes reader/daily/<date>.json, picks up answered decision pages, and retries
    /// a weekly run the usage gate held back.
    Recon {
        /// How far back to read, in days
        #[arg(long, default_value_t = 28)]
        since_days: i64,
        /// How many clusters to print
        #[arg(long, default_value_t = 20)]
        top: usize,
        /// Do not write the recon or touch decision pages
        #[arg(long)]
        dry_run: bool,
    },
    /// The weekly job: name the strongest problems and put them on a page (paid)
    ///
    /// Reads every record first, then makes one bounded model call.
    Run {
        /// How far back to read, in days
        #[arg(long, default_value_t = 28)]
        since_days: i64,
        /// Name the clusters but build no page and file nothing
        #[arg(long)]
        dry_run: bool,
        /// Run even when the usage gate is closed
        #[arg(long)]
        force: bool,
    },
    /// Rebuild a weekly page from its saved run, without a model call
    Page {
        /// ISO week, e.g. 2026w41
        week: String,
    },
    /// Apply the answers given on any decision page now
    Apply {
        /// Apply every pending page as agreed, without waiting for a Submit
        #[arg(long)]
        agree_all: bool,
    },
    /// Changes to the Stop gates: store one, list them, build an accepted one
    ///
    /// A stored change waits for a ruling on the weekly page.
    Gate {
        #[command(subcommand)]
        action: GateAction,
    },
}

#[derive(clap::Subcommand, Debug)]
pub enum GateAction {
    /// Store a change for a ruling, with what a replay showed
    ///
    /// Refused when it reaches outside scripts/hooks or stops more clean
    /// replies than the gate does today.
    Propose {
        /// The commit subject and the card's heading, at most 72 characters
        #[arg(long)]
        title: String,
        /// What changes for the owner, in plain words
        #[arg(long)]
        fix: String,
        /// The hook file, relative to ~/.claude (scripts/hooks/<name>.sh)
        #[arg(long)]
        gate: String,
        /// The gate's test script, relative to ~/.claude
        #[arg(long)]
        test: String,
        /// A unified diff against ~/.claude, as `git diff` prints it
        #[arg(long)]
        patch: std::path::PathBuf,
        /// Corrected replies kept out of tuning
        #[arg(long)]
        held_back: u32,
        /// Held-back replies the gate catches today
        #[arg(long)]
        caught_before: u32,
        /// Held-back replies it catches with the change
        #[arg(long)]
        caught_after: u32,
        /// Clean replies replayed
        #[arg(long)]
        clean: u32,
        /// Clean replies the gate wrongly stops today
        #[arg(long)]
        wrong_before: u32,
        /// Clean replies it wrongly stops with the change
        #[arg(long)]
        wrong_after: u32,
    },
    /// Every stored change and where it stands.
    List,
    /// Apply an accepted change and commit it when the gate's tests pass
    ///
    /// A failing test puts the hook back.
    Build {
        /// The change id, as `list` shows it
        id: String,
    },
}

#[derive(clap::Subcommand, Debug)]
pub enum JobsAction {
    /// Run a job now through the gcc scheduler, clearing any hold on it.
    Run { name: String },
    /// Hold a job and run it later instead: give --hours or --until.
    Delay {
        name: String,
        /// Hours from now
        #[arg(long, conflicts_with = "until")]
        hours: Option<f64>,
        /// Local time, YYYY-MM-DDTHH:MM
        #[arg(long)]
        until: Option<String>,
    },
    /// Drop a job's hold; it runs at its next regular time.
    Cancel { name: String },
    /// Run by the one-shot a delay creates. Clears the hold, then runs the job.
    #[command(hide = true)]
    Fire { name: String },
}

#[derive(clap::Subcommand, Debug)]
pub enum DomainAction {
    /// Every source, built in or added by another tool
    List {
        /// Print JSON, as the menu reads it
        #[arg(long)]
        json: bool,
    },
    /// Read an added source again
    ///
    /// A built-in one is switched in the config file: modules.<name>.enabled
    Enable { name: String },
    /// Stop reading an added source, until it is enabled again
    Disable { name: String },
}
