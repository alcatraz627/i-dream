use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize, Deserialize)]
pub struct Config {
    pub idle: IdleConfig,
    pub budget: BudgetConfig,
    pub modules: ModulesConfig,
    pub hooks: HooksConfig,
    #[serde(default)]
    pub ingestion: IngestionConfig,
    #[serde(default)]
    pub limits: LimitsConfig,
}

/// Rolling-window Claude Code session-token limits.
///
/// When Claude Code usage (measured by output tokens in recent transcripts)
/// exceeds `warn_pct` of either threshold, i-dream will skip automatic
/// consolidation cycles and warn before manual triggers.
///
/// Set thresholds to 0 to disable limit checking entirely (the default).
#[derive(Debug, Serialize, Deserialize)]
pub struct LimitsConfig {
    /// Max output tokens allowed in the rolling 5-hour window.
    /// 0 = disabled. Suggested: 40000 for Claude Pro subscribers.
    #[serde(default)]
    pub output_tokens_5h: u64,
    /// Max output tokens allowed in the rolling 7-day window.
    /// 0 = disabled. Suggested: 500000 for Claude Pro subscribers.
    #[serde(default)]
    pub output_tokens_7d: u64,
    /// Fraction of the threshold at which to start warning (0.0–1.0).
    #[serde(default = "default_warn_pct")]
    pub warn_pct: f64,
}

fn default_warn_pct() -> f64 {
    0.80
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            output_tokens_5h: 0,
            output_tokens_7d: 0,
            warn_pct: default_warn_pct(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct IngestionConfig {
    /// Root directory where Claude Code stores per-project session transcripts.
    /// Each subdirectory is one project; each `.jsonl` file is one session.
    pub projects_dir: PathBuf,
    /// Cap on how many sessions a single scan will process. Prevents runaway
    /// work if the user has thousands of historical transcripts.
    pub max_sessions_per_scan: u64,
}

impl Default for IngestionConfig {
    fn default() -> Self {
        Self {
            projects_dir: PathBuf::from("~/.claude/projects"),
            max_sessions_per_scan: 50,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct IdleConfig {
    pub threshold_hours: u64,
    pub check_interval_minutes: u64,
    pub activity_signal: PathBuf,
    /// The longest the daemon goes without a cycle when there is new work,
    /// idle or not. This machine is rarely idle for hours, so waiting for
    /// idle alone starved the learner. 0 turns the backstop off.
    #[serde(default = "default_max_gap_hours")]
    pub max_gap_hours: u64,
}

fn default_max_gap_hours() -> u64 {
    24
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BudgetConfig {
    pub max_tokens_per_cycle: u64,
    pub max_runtime_minutes: u64,
    pub model: String,
    pub model_heavy: String,
    /// Use the local `claude` CLI instead of the Anthropic API directly.
    /// Billing goes through your Claude.ai subscription rather than API credits.
    /// Set `claude_code_cli_path` if `claude` is not on the daemon's PATH.
    #[serde(default)]
    pub use_claude_code_cli: bool,
    /// Path to the `claude` binary. Defaults to `"claude"` (uses PATH).
    /// Override with the full path if the daemon doesn't inherit your shell PATH,
    /// e.g. `"/Users/you/.local/bin/claude"`.
    #[serde(default = "default_claude_path")]
    pub claude_code_cli_path: String,
}

fn default_claude_path() -> String {
    "claude".to_string()
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ModulesConfig {
    pub dreaming: DreamingConfig,
    pub metacog: MetacogConfig,
    pub intuition: IntuitionConfig,
    pub introspection: IntrospectionConfig,
    pub prospective: ProspectiveConfig,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DreamingConfig {
    pub enabled: bool,
    pub sws_enabled: bool,
    pub rem_enabled: bool,
    pub wake_enabled: bool,
    pub min_sessions_since_last: u64,
    /// Minimum confidence score for Wake phase to promote an association to insights.md.
    #[serde(default = "default_wake_threshold")]
    pub wake_promotion_threshold: f64,
    /// D17 daemon-side weekly auto-prune. When true, the daemon runs
    /// `prune-patterns` once per ISO week with the conservative defaults
    /// (confidence < 0.40, dormant > 60 days). Backups are still always
    /// written, so re-running --restore is the recovery path. Off by
    /// default — opt-in.
    #[serde(default)]
    pub auto_prune_weekly: bool,
    /// D8 daemon — automatically run `auto-intentions` after each
    /// consolidation cycle. Idempotent (Association.auto_intention_id
    /// guards against duplicates). Off by default — opt-in until the
    /// user has watched manual auto-intentions behave correctly on
    /// their data.
    #[serde(default)]
    pub auto_intentions_after_cycle: bool,
    /// D8 daemon — confidence threshold used by the daemon-side
    /// auto-promotion. Mirrors the CLI default.
    #[serde(default = "default_auto_intention_threshold")]
    pub auto_intention_threshold: f64,
    /// D19 daemon — log a tracing::warn line each cycle for any
    /// category with ≥10% week-over-week confidence drop. Off by
    /// default; opt-in surfaces drift events in the daemon log
    /// without spamming when the dataset is too small to be reliable.
    #[serde(default)]
    pub drift_warnings: bool,
    /// M17 daemon — write a graph snapshot after each cycle so
    /// `snapshot-diff` always has fresh data. Snapshots are pruned to
    /// the most recent 30 to keep the dir bounded. Cheap (single
    /// JSON serialization). On by default — observability is more
    /// valuable than the disk cost (~50KB per snapshot at typical sizes).
    #[serde(default = "default_true")]
    pub auto_snapshot_each_cycle: bool,
}

fn default_auto_intention_threshold() -> f64 {
    0.85
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MetacogConfig {
    pub enabled: bool,
    pub sample_rate: f64,
    pub max_samples_per_session: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct IntuitionConfig {
    pub enabled: bool,
    pub min_occurrences: u64,
    pub decay_halflife_days: f64,
    pub priming_decay_hours: f64,
    pub max_valence_entries: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct IntrospectionConfig {
    pub enabled: bool,
    pub report_interval_days: u64,
    pub min_chains_for_report: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ProspectiveConfig {
    pub enabled: bool,
    pub max_active_intentions: u64,
    pub default_expiry_days: u64,
    pub match_threshold: f64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct HooksConfig {
    pub session_start: bool,
    pub post_tool_use: bool,
    pub stop: bool,
    /// Install the UserPromptSubmit hook for sentiment analysis (frustration,
    /// corrections, positive feedback) on each user message.
    #[serde(default = "default_true")]
    pub user_prompt_submit: bool,
    /// Install the PreToolUse hook that delivers compiled-intervention
    /// nudges (advisory additionalContext only; shadow ones just log
    /// would-fires). Felt-metabolism Phase 2.
    #[serde(default = "default_true")]
    pub pre_tool_use: bool,
    /// Install the synchronous UserPromptSubmit hook that delivers compiled
    /// hints as additionalContext when the prompt matches their trigger.
    #[serde(default = "default_true")]
    pub user_prompt_hint: bool,
}

fn default_true() -> bool {
    true
}

fn default_wake_threshold() -> f64 {
    0.5
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let path = expand_tilde(path);

        if path.exists() {
            let content = std::fs::read_to_string(&path)
                .with_context(|| format!("Failed to read config at {}", path.display()))?;
            Self::parse(&content)
        } else {
            Ok(Self::default())
        }
    }

    /// The owner's file over the defaults: a file may hold only the lines that differ.
    pub fn parse(content: &str) -> Result<Self> {
        fn lay(over: toml::Table, base: &mut toml::Table) {
            for (k, v) in over {
                match (v, base.get_mut(&k)) {
                    (toml::Value::Table(o), Some(toml::Value::Table(b))) => lay(o, b),
                    (v, _) => {
                        base.insert(k, v);
                    }
                }
            }
        }
        let mut all = toml::Table::try_from(Self::default())?;
        lay(content.parse().with_context(|| "Failed to parse config TOML")?, &mut all);
        all.try_into().with_context(|| "Failed to parse config TOML")
    }

    /// Serialize the Config to TOML and write to disk. Creates parent
    /// directories if needed. Used by CLI commands and tests.
    #[allow(dead_code)] // Used in tests; will be wired to CLI config commands
    pub fn save(&self, path: &Path) -> Result<()> {
        let path = expand_tilde(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self)?;
        std::fs::write(&path, content)?;
        Ok(())
    }

    pub fn data_dir(&self) -> PathBuf {
        expand_tilde(Path::new("~/.claude/subconscious"))
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            idle: IdleConfig {
                threshold_hours: 4,
                check_interval_minutes: 15,
                activity_signal: PathBuf::from("~/.claude/subconscious/.last-activity"),
                max_gap_hours: default_max_gap_hours(),
            },
            budget: BudgetConfig {
                max_tokens_per_cycle: 70_000,
                max_runtime_minutes: 10,
                model: "claude-sonnet-4-6".into(),
                model_heavy: "claude-opus-4-6".into(),
                use_claude_code_cli: false,
                claude_code_cli_path: "claude".into(),
            },
            modules: ModulesConfig {
                dreaming: DreamingConfig {
                    enabled: true,
                    sws_enabled: true,
                    rem_enabled: true,
                    wake_enabled: true,
                    min_sessions_since_last: 1,
                    wake_promotion_threshold: 0.5,
                    auto_prune_weekly: false,
                    auto_intentions_after_cycle: false,
                    auto_intention_threshold: 0.85,
                    drift_warnings: false,
                    auto_snapshot_each_cycle: true,
                },
                metacog: MetacogConfig {
                    enabled: true,
                    sample_rate: 0.25,
                    max_samples_per_session: 50,
                },
                intuition: IntuitionConfig {
                    enabled: true,
                    min_occurrences: 3,
                    decay_halflife_days: 30.0,
                    priming_decay_hours: 4.0,
                    max_valence_entries: 1000,
                },
                introspection: IntrospectionConfig {
                    enabled: true,
                    report_interval_days: 7,
                    min_chains_for_report: 10,
                },
                prospective: ProspectiveConfig {
                    enabled: true,
                    max_active_intentions: 50,
                    default_expiry_days: 30,
                    match_threshold: 0.7,
                },
            },
            hooks: HooksConfig {
                session_start: true,
                post_tool_use: true,
                stop: true,
                user_prompt_submit: true,
                pre_tool_use: true,
                user_prompt_hint: true,
            },
            ingestion: IngestionConfig::default(),
            limits: LimitsConfig::default(),
        }
    }
}

/// Expand ~ to the user's home directory
pub fn expand_tilde(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if s.starts_with("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(&s[2..]);
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── expand_tilde ──────────────────────────────────────────
    // Tests the path expansion utility that's used by every module
    // to resolve config paths. Critical because wrong expansion
    // means the daemon writes state to the wrong location.

    #[test]
    fn expand_tilde_home_prefix() {
        let result = expand_tilde(Path::new("~/some/path"));
        let home = dirs::home_dir().unwrap();
        assert_eq!(result, home.join("some/path"));
    }

    #[test]
    fn expand_tilde_nested_path() {
        let result = expand_tilde(Path::new("~/a/b/c/d.toml"));
        let home = dirs::home_dir().unwrap();
        assert_eq!(result, home.join("a/b/c/d.toml"));
    }

    #[test]
    fn expand_tilde_absolute_path_unchanged() {
        let result = expand_tilde(Path::new("/usr/local/bin"));
        assert_eq!(result, PathBuf::from("/usr/local/bin"));
    }

    #[test]
    fn expand_tilde_relative_path_unchanged() {
        let result = expand_tilde(Path::new("relative/path"));
        assert_eq!(result, PathBuf::from("relative/path"));
    }

    #[test]
    fn expand_tilde_bare_tilde_unchanged() {
        // Just "~" without "/" should NOT expand (the function checks "~/")
        let result = expand_tilde(Path::new("~"));
        assert_eq!(result, PathBuf::from("~"));
    }

    // ── Config::default ───────────────────────────────────────
    // Validates that default config values are sane. These defaults
    // are what new users get — wrong defaults mean the daemon either
    // never triggers (threshold too high) or burns API budget (too low).

    #[test]
    fn default_config_idle_threshold_is_4_hours() {
        let config = Config::default();
        assert_eq!(config.idle.threshold_hours, 4);
    }

    #[test]
    fn default_config_budget_is_70k_tokens() {
        let config = Config::default();
        assert_eq!(config.budget.max_tokens_per_cycle, 70_000);
    }

    #[test]
    fn default_config_metacog_sample_rate_is_25_percent() {
        let config = Config::default();
        assert!((config.modules.metacog.sample_rate - 0.25).abs() < f64::EPSILON);
    }

    #[test]
    fn default_config_all_modules_enabled() {
        let config = Config::default();
        assert!(config.modules.dreaming.enabled);
        assert!(config.modules.metacog.enabled);
        assert!(config.modules.intuition.enabled);
        assert!(config.modules.introspection.enabled);
        assert!(config.modules.prospective.enabled);
    }

    #[test]
    fn default_config_all_hooks_enabled() {
        let config = Config::default();
        assert!(config.hooks.session_start);
        assert!(config.hooks.post_tool_use);
        assert!(config.hooks.stop);
    }

    // ── TOML round-trip ───────────────────────────────────────
    // The config is persisted as TOML. If serialization loses data,
    // users lose their custom settings after a save+reload cycle.

    #[test]
    fn config_toml_roundtrip() {
        let config = Config::default();
        let toml_str = toml::to_string_pretty(&config).unwrap();
        let parsed: Config = toml::from_str(&toml_str).unwrap();

        // Compare key fields (no PartialEq on Config, so spot-check)
        assert_eq!(parsed.idle.threshold_hours, config.idle.threshold_hours);
        assert_eq!(
            parsed.budget.max_tokens_per_cycle,
            config.budget.max_tokens_per_cycle
        );
        assert_eq!(parsed.budget.model, config.budget.model);
        assert_eq!(
            parsed.modules.metacog.sample_rate,
            config.modules.metacog.sample_rate
        );
        assert_eq!(
            parsed.modules.intuition.decay_halflife_days,
            config.modules.intuition.decay_halflife_days
        );
        assert_eq!(
            parsed.modules.prospective.max_active_intentions,
            config.modules.prospective.max_active_intentions
        );
    }

    #[test]
    fn a_file_with_one_changed_line_keeps_every_other_default() {
        let c = Config::parse("[modules.metacog]\nsample_rate = 0.5\n").unwrap();
        assert_eq!(c.modules.metacog.sample_rate, 0.5);
        assert_eq!(c.modules.metacog.max_samples_per_session, 50);
        assert_eq!(c.idle.threshold_hours, 4);
        assert!(Config::parse("[idle]\nthreshold_hours = \"four\"\n").is_err());
    }

    #[test]
    fn a_file_that_still_holds_a_removed_key_loads() {
        let c = Config::parse(
            "[daemon]\nsocket_path = \"/tmp/x.sock\"\nlog_level = \"debug\"\n\
             [modules.dreaming]\njournal_max_entries = 100\nrem_enabled = false\n\
             [modules.introspection]\nsample_rate = 0.1\nreport_interval_days = 9\n",
        )
        .unwrap();
        assert!(!c.modules.dreaming.rem_enabled);
        assert_eq!(c.modules.introspection.report_interval_days, 9);
        let written = toml::Value::try_from(&c).unwrap();
        assert!(written.get("daemon").is_none());
        assert!(written["modules"]["dreaming"].get("journal_max_entries").is_none());
        assert!(written["modules"]["introspection"].get("sample_rate").is_none());
    }

    // ── Config::load / save with tempdir ──────────────────────
    // Tests the full persistence cycle: save to disk, load back.
    // This catches issues like TOML field naming mismatches between
    // Serialize and Deserialize impls.

    #[test]
    fn config_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test-config.toml");

        let mut config = Config::default();
        config.idle.threshold_hours = 8;
        config.budget.max_tokens_per_cycle = 100_000;
        config.save(&path).unwrap();

        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.idle.threshold_hours, 8);
        assert_eq!(loaded.budget.max_tokens_per_cycle, 100_000);
    }

    #[test]
    fn config_load_missing_file_returns_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nonexistent.toml");

        let config = Config::load(&path).unwrap();
        assert_eq!(config.idle.threshold_hours, 4); // default
    }
}
