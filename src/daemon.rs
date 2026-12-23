//! Daemon lifecycle — start, stop, status, idle detection, consolidation orchestration.

use crate::api::ClaudeClient;
use crate::cli::DreamPhase;
use crate::config::Config;
use crate::dream_trace::{DreamTracer, EventKind, Phase as TracePhase};
use crate::events::{HookEvent, HookEventRecord};
use crate::modules::{
    Module,
    dreaming::DreamingModule,
    introspection::{IntrospectionModule, ReasoningPatterns},
    intuition::IntuitionModule,
    metacog::{MetacogModule, ToolActivitySample},
    prospective::{FiredRecord, Intention, Priority, ProspectiveModule, Trigger},
    registry::DomainRegistry,
    user_settings::UserSettings,
};
use crate::store::Store;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal;
use tokio::signal::unix::{SignalKind, signal as unix_signal};
use tracing::{debug, error, info, warn};

/// Relative path (under the data dir) of the hook-event log.
const EVENTS_LOG: &str = "logs/events.jsonl";

/// Dedicated log for UserSignal events from the UserPromptSubmit hook.
/// Separate from EVENTS_LOG so the dreaming module can scan sentiment
/// trends without filtering the general event stream.
const SIGNALS_LOG: &str = "logs/signals.jsonl";


/// Relative path of the metacog real-time tool-activity log. Written on
/// each `ToolUse` hook event as a lightweight heartbeat — counterpart to
/// the deep-sampling batch file `metacog/samples.jsonl`.
const METACOG_ACTIVITY_LOG: &str = "metacog/activity.jsonl";

/// Persistent daemon state, saved between consolidation cycles.
#[derive(Debug, Serialize, Deserialize, Default)]
pub struct DaemonState {
    pub last_consolidation: Option<DateTime<Utc>>,
    pub total_cycles: u64,
    pub total_tokens_used: u64,
    pub last_activity: Option<DateTime<Utc>>,
    /// Populated after each usage check — nil when limits are disabled.
    #[serde(default)]
    pub usage: Option<UsageLimitStatus>,
}

impl DaemonState {
    /// Adopt whichever side has made more progress, field by field. The
    /// counters and timestamps here are all monotonic in intent, so "more
    /// progress" is simply the larger value; `usage` keeps the in-memory
    /// side when present (it is refreshed often and never regresses in a
    /// way that matters).
    ///
    /// Known tradeoff: under genuinely CONCURRENT writers (not the
    /// sequential generation-handoff this exists for), max() collapses
    /// independent additions instead of summing them — one side's token
    /// spend is undercounted. Strictly better than the full clobber it
    /// replaced; a true additive ledger would need a delta log.
    pub fn merge_newer(&mut self, disk: DaemonState) {
        self.total_cycles = self.total_cycles.max(disk.total_cycles);
        self.total_tokens_used = self.total_tokens_used.max(disk.total_tokens_used);
        self.last_consolidation = match (self.last_consolidation, disk.last_consolidation) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        self.last_activity = match (self.last_activity, disk.last_activity) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        if self.usage.is_none() {
            self.usage = disk.usage;
        }
    }
}

/// Rolling-window Claude Code token usage measured from session transcripts.
/// Written to state.json so the menubar widget can display it without
/// re-scanning transcripts on every refresh.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageLimitStatus {
    /// Output tokens used by Claude Code sessions in the last 5 hours.
    pub output_tokens_5h: u64,
    /// Output tokens used in the last 7 days.
    pub output_tokens_7d: u64,
    /// Configured 5h threshold (0 = disabled).
    pub limit_5h: u64,
    /// Configured 7d threshold (0 = disabled).
    pub limit_7d: u64,
    /// Fraction of the 5h limit consumed (0.0–∞; 0.0 when disabled).
    pub pct_5h: f64,
    /// Fraction of the 7d limit consumed (0.0–∞; 0.0 when disabled).
    pub pct_7d: f64,
    /// True when either enabled window is at or above `warn_pct`.
    pub over_warn_threshold: bool,
    pub checked_at: DateTime<Utc>,
}

pub struct Daemon {
    config: Config,
    store: Store,
    /// Wrapped in a blocking `Mutex` for interior mutability across
    /// `&self` — the hook handler, consolidation loop, and signal
    /// shutdown all need to mutate it through the same `&self`.
    /// We use `std::sync::Mutex` (not `tokio::sync::Mutex`) because the
    /// critical sections are tiny field pokes with no `.await` inside.
    state: Mutex<DaemonState>,
    client: Option<ClaudeClient>,
    /// Guard against concurrent consolidation cycles. The periodic timer
    /// fires every `check_interval` minutes, but if the API call takes
    /// longer than `check_interval`, two cycles can overlap and burn
    /// double tokens. A CAS on this flag in `check_and_run` prevents it.
    cycle_in_progress: Arc<AtomicBool>,
}

impl Daemon {
    pub async fn new(config: Config) -> Result<Self> {
        let store = Store::new(config.data_dir())?;
        store.init_dirs()?;

        let state = if store.exists("state.json") {
            store.read_json("state.json").unwrap_or_default()
        } else {
            DaemonState::default()
        };

        // API client is optional — some commands don't need it.
        // When use_claude_code_cli is set, shell out to `claude --print`
        // instead of the direct API (no ANTHROPIC_API_KEY needed).
        let client = if config.budget.use_claude_code_cli {
            Some(ClaudeClient::new_subprocess(
                &config.budget.claude_code_cli_path,
            ))
        } else {
            ClaudeClient::new().ok()
        };

        Ok(Self {
            config,
            store,
            state: Mutex::new(state),
            client,
            cycle_in_progress: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Mutate the in-memory state and persist the new snapshot to
    /// `state.json`. Callers pass a closure so the mutation and the
    /// write are paired — nothing updates `state` without flushing.
    ///
    /// Before applying the mutation, any progress a sibling writer landed
    /// on disk is adopted (`merge_newer`). Daemon generations overlap: a
    /// SIGTERM'd daemon's in-flight cycle can finish and write AFTER its
    /// successor booted, and the successor's eventual shutdown flush would
    /// otherwise clobber that cycle back off the record (the 1311→1310
    /// step-back, root-caused 2026-07-18).
    fn update_state<F>(&self, f: F) -> Result<()>
    where
        F: FnOnce(&mut DaemonState),
    {
        let snapshot = {
            let mut state = self
                .state
                .lock()
                .map_err(|e| anyhow::anyhow!("daemon state mutex poisoned: {e}"))?;
            match self.store.read_json::<DaemonState>("state.json") {
                Ok(disk) => state.merge_newer(disk),
                // Missing file: first write ever, nothing to adopt. An
                // EXISTING file we can't parse is different — skipping the
                // merge silently would let this generation's stale memory
                // clobber whatever a sibling was mid-writing (gate finding
                // 2026-07-18); say so loudly before overwriting.
                Err(e) if self.store.exists("state.json") => warn!(
                    "state.json exists but is unreadable — writing without \
                     adopting disk progress: {e:#}"
                ),
                Err(_) => {}
            }
            f(&mut state);
            serde_json::to_value(&*state)?
        };
        self.store.write_json("state.json", &snapshot)?;
        Ok(())
    }

    /// Lightweight, disk-free state touch. Used on the hot path (every
    /// hook event) to keep `last_activity` fresh without hammering
    /// `state.json` — the disk snapshot is taken at coarser intervals
    /// (end of each consolidation cycle, graceful shutdown).
    fn touch_last_activity(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.last_activity = Some(Utc::now());
        }
    }

    /// Run in the foreground (blocking).
    ///
    /// Three concurrent responsibilities, multiplexed via `tokio::select!`:
    ///   1. Ctrl-C handler (graceful shutdown)
    ///   2. Periodic idle check → consolidation
    ///   3. Unix socket listener for hook events
    ///
    /// The listener is bound once before the loop so we can clean up
    /// the socket file deterministically on exit.
    ///
    /// PID file management lives here (not in `daemonize`) so the file
    /// is written regardless of how the daemon is launched — whether via
    /// `i-dream start --daemonize`, a launchd plist, or plain foreground
    /// mode. Without this, `i-dream dashboard` and `i-dream status` see
    /// a missing PID file and falsely report STOPPED.
    pub async fn run_foreground(&self) -> Result<()> {
        info!("i-dream daemon running in foreground (Ctrl+C to stop)");

        // ── PID file ─────────────────────────────────────────────
        let pid_path = self.config.data_dir().join("daemon.pid");
        match read_pid_file(&pid_path) {
            Some(existing)
                if is_process_alive(existing)
                    && crate::status::process_exe_path(existing)
                        .is_none_or(|exe| exe.file_name().is_some_and(|n| n == "i-dream")) =>
            {
                // Identity-checked: a recycled PID belonging to some other
                // process must not block startup forever (ps lookup failure
                // conservatively counts as "could be us").
                anyhow::bail!(
                    "Daemon already running (PID {existing}). \
                     Run `i-dream stop` first, or remove {} if you're sure it's stale.",
                    pid_path.display()
                );
            }
            Some(existing) => {
                warn!(
                    "Removing stale PID file at {} (PID {existing} is not a live i-dream process)",
                    pid_path.display()
                );
                let _ = std::fs::remove_file(&pid_path);
            }
            None => {}
        }
        let pid = std::process::id();
        write_pid_file(&pid_path, pid)?;
        info!("Daemon started with PID {pid}");

        let check_interval = Duration::from_secs(self.config.idle.check_interval_minutes * 60);

        // Bind Unix socket for hook events.
        let socket_path = self.config.data_dir().join("daemon.sock");
        bind_socket(&socket_path)?;
        let listener = UnixListener::bind(&socket_path)
            .with_context(|| format!("Failed to bind {}", socket_path.display()))?;
        info!("Hook socket listening on {}", socket_path.display());

        // Install a SIGTERM handler for supervisor-driven shutdown.
        //
        // `signal::ctrl_c()` only catches SIGINT, which is what the
        // terminal sends on Ctrl+C. Any supervisor — launchd, systemd,
        // Docker, even a manual `kill $PID` — uses SIGTERM instead,
        // and without this handler tokio falls back to the process
        // default (instant termination) and the cleanup code below
        // never runs. That means a stale PID file, a stale socket
        // file, and a missed `state.json` flush after every restart.
        //
        // The stream is constructed outside the loop so the handler
        // stays installed for the whole daemon lifetime — dropping
        // the `Signal` would reset the signal disposition back to
        // the default.
        let mut sigterm =
            unix_signal(SignalKind::terminate()).context("Failed to install SIGTERM handler")?;

        // Retention runs once a day on its own clock, so a daemon that never
        // finds the machine idle still bounds its stores. The first tick fires at startup.
        let mut timers = LoopTimers::new(check_interval);
        let mut last_extractor_retry = None;
        raise_file_limit();
        let mut refusing = false;

        let result: Result<()> = loop {
            tokio::select! {
                tick = timers.next() => match tick {
                    Tick::Retention => run_daily_retention().await,
                    Tick::ExtractorRetry => retry_extractors_if_due(&mut last_extractor_retry),
                    Tick::IdleCheck => self.check_and_run().await,
                },
                _ = signal::ctrl_c() => {
                    info!("Received SIGINT (Ctrl+C), shutting down");
                    break Ok(());
                }
                _ = sigterm.recv() => {
                    info!("Received SIGTERM (supervisor shutdown), shutting down");
                    break Ok(());
                }
                accept = listener.accept() => {
                    match accept {
                        Ok((stream, _addr)) => {
                            refusing = false;
                            // Touch in-memory activity before handling —
                            // we count "connection received" as activity
                            // whether or not the event parses.
                            self.touch_last_activity();
                            // Spawn the handler so the accept loop stays
                            // responsive to the next connection and to
                            // consolidation-timer wakeups.
                            let store = self.store.clone();
                            let settings = MatchSettings::from_config(&self.config);
                            tokio::spawn(async move {
                                if let Err(e) = handle_hook_connection(stream, &store, settings).await {
                                    warn!("Hook event handler failed: {e:#}");
                                }
                            });
                        }
                        Err(e) => {
                            // Out of file handles, accept fails again at once. Say it
                            // once, then wait for a handler to finish and free one.
                            if !std::mem::replace(&mut refusing, true) {
                                error!("Socket accept failed: {e:#}");
                            }
                            tokio::time::sleep(Duration::from_millis(100)).await;
                        }
                    }
                }
            }
        };

        // Best-effort cleanup — don't let a missing file block shutdown.
        if let Err(e) = std::fs::remove_file(&socket_path) {
            debug!("Failed to remove socket file on shutdown: {e}");
        }

        // Always attempt to clean the PID file on exit — whether the
        // foreground loop returned Ok or Err. Best-effort: if the file
        // already vanished (someone ran `i-dream stop`), that's fine.
        if let Err(e) = std::fs::remove_file(&pid_path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            debug!("Failed to remove PID file on shutdown: {e}");
        }

        // Flush the in-memory state snapshot one last time so `status`
        // sees the final `last_activity` after a graceful SIGTERM.
        if let Err(e) = self.update_state(|_| {}) {
            debug!("Failed to persist state on shutdown: {e:#}");
        }

        info!("Daemon stopped");
        result
    }

    /// Start the daemon — now just delegates to `run_foreground`, which
    /// handles PID file management itself.
    ///
    /// Kept for backwards compatibility with callers that pass
    /// `--daemonize`; the actual work (PID locking, socket binding, idle
    /// loop) is all in `run_foreground`.
    pub async fn daemonize(&self) -> Result<()> {
        self.run_foreground().await
    }


    /// Check idle state and run consolidation if appropriate.
    ///
    /// Uses a CAS on `cycle_in_progress` to ensure at most one consolidation
    /// cycle runs at a time. Without this guard, a slow API call (>check_interval)
    /// causes the timer to fire again while the previous cycle is still running,
    /// doubling or tripling token consumption.
    async fn check_and_run(&self) {
        let home = dirs::home_dir().unwrap_or_default();
        if !self.upkeep_due(&home) {
            return;
        }
        // Atomically claim the cycle slot. If another cycle is already in
        // progress, skip: the running cycle will do the work.
        if self
            .cycle_in_progress
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            debug!("Consolidation already in progress, skipping this check");
            return;
        }
        info!("Idle threshold reached, starting consolidation cycle");
        // The transcript-count limits only gate when the account-wide gate is
        // missing; the check still runs so status stays fresh.
        let over_local = self.check_usage_limit();
        if over_local && !shared_usage_gate_script().exists() {
            warn!("Usage over warn threshold — skipping automatic consolidation cycle. Trigger manually to override.");
            self.cycle_in_progress.store(false, Ordering::SeqCst);
            return;
        }
        let result = self.run_consolidation().await;
        self.cycle_in_progress.store(false, Ordering::SeqCst);
        if let Err(e) = result {
            error!("Consolidation cycle failed: {e:#}");
        }
    }

    /// Whether the upkeep cycle should run now. It makes no model calls, so
    /// only the owner's pause and the idle rules hold it back.
    fn upkeep_due(&self, home: &Path) -> bool {
        if crate::pause::current(home).is_some() {
            debug!("Paused by the owner, skipping this check");
            crate::pause::note_seen(home, Utc::now());
            return false;
        }
        match self.should_consolidate() {
            Ok(due) => due,
            Err(e) => {
                warn!("Failed to check idle state: {e:#}");
                false
            }
        }
    }

    /// Determine if we should run a consolidation cycle.
    fn should_consolidate(&self) -> Result<bool> {
        let activity_path = crate::config::expand_tilde(&self.config.idle.activity_signal);

        let last_activity = if activity_path.exists() {
            let metadata = std::fs::metadata(&activity_path)?;
            let modified = metadata.modified()?;
            DateTime::<Utc>::from(modified)
        } else {
            // No activity file means no recent activity
            Utc::now() - chrono::Duration::hours(self.config.idle.threshold_hours as i64 + 1)
        };

        // Re-read user settings on every check so widget frequency changes
        // take effect without a daemon restart.
        let settings = UserSettings::load(&self.config.data_dir());
        let threshold_hours = settings.effective_threshold_hours(self.config.idle.threshold_hours);
        let threshold_secs = (threshold_hours * 3600.0) as i64;

        // One dream per idle period. Without this, a long idle stretch
        // re-ran the cycle every check interval, and each run archived a
        // fresh snapshot even when nothing new had happened.
        let already_dreamt = self
            .state
            .lock()
            .map(|s| s.last_consolidation.is_some_and(|t| t >= last_activity))
            .unwrap_or(false);
        if already_dreamt {
            debug!("Already consolidated since the last activity, waiting for new work");
            return Ok(false);
        }

        // Backstop: a busy machine never reaches the idle threshold, so a cycle
        // also runs once the last one is older than max_gap_hours. The check
        // above already skips this when nothing new has happened.
        let max_gap = self.config.idle.max_gap_hours;
        if max_gap > 0 {
            let last_cycle = self.state.lock().ok().and_then(|s| s.last_consolidation);
            let overdue = match last_cycle {
                Some(t) => (Utc::now() - t).num_hours() >= max_gap as i64,
                None => true,
            };
            if overdue {
                info!("No consolidation in {max_gap}h, running without waiting for idle");
                return Ok(true);
            }
        }

        let idle_secs = (Utc::now() - last_activity).num_seconds();

        let next_dream_secs = threshold_secs - idle_secs;
        if next_dream_secs > 0 {
            let h = next_dream_secs / 3600;
            let m = (next_dream_secs % 3600) / 60;
            debug!("Next dream in {h}h {m}m (threshold: {threshold_hours:.1}h)");
        }

        Ok(idle_secs >= threshold_secs)
    }

    /// Scan recent Claude Code session transcripts and compute rolling-window
    /// token usage. Writes the result into `state.json` so the menubar can
    /// display it without re-scanning.
    ///
    /// Returns `true` when usage is over the configured warn threshold and
    /// consolidation should be skipped or confirmed.
    fn check_usage_limit(&self) -> bool {
        let cfg = &self.config.limits;
        // Both thresholds disabled — skip the scan entirely.
        if cfg.output_tokens_5h == 0 && cfg.output_tokens_7d == 0 {
            return false;
        }

        let projects_dir = crate::config::expand_tilde(&self.config.ingestion.projects_dir);
        let now = Utc::now();
        let cutoff_5h = now - chrono::Duration::hours(5);
        let cutoff_7d = now - chrono::Duration::days(7);

        let mut tokens_5h: u64 = 0;
        let mut tokens_7d: u64 = 0;

        let Ok(projects) = std::fs::read_dir(&projects_dir) else {
            return false;
        };

        for project in projects.flatten() {
            let Ok(sessions) = std::fs::read_dir(project.path()) else {
                continue;
            };
            for session in sessions.flatten() {
                let path = session.path();
                if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                    continue;
                }
                // Quick mtime check to skip files untouched in 7 days.
                if let Ok(meta) = session.metadata()
                    && let Ok(modified) = meta.modified()
                {
                    let age = std::time::SystemTime::now()
                        .duration_since(modified)
                        .unwrap_or_default();
                    if age.as_secs() > 7 * 86_400 + 3600 {
                        continue;
                    }
                }
                let Ok(content) = std::fs::read_to_string(&path) else {
                    continue;
                };
                for line in content.lines() {
                    // Parse only assistant entries (they carry usage).
                    let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
                        continue;
                    };
                    if val.get("type").and_then(|t| t.as_str()) != Some("assistant") {
                        continue;
                    }
                    let out_tokens = assistant_output_tokens(&val);
                    if out_tokens == 0 {
                        continue;
                    }
                    let ts_str = val.get("timestamp").and_then(|t| t.as_str()).unwrap_or("");
                    let ts = ts_str.parse::<DateTime<Utc>>().unwrap_or(now);
                    if ts >= cutoff_7d {
                        tokens_7d += out_tokens;
                        if ts >= cutoff_5h {
                            tokens_5h += out_tokens;
                        }
                    }
                }
            }
        }

        let pct_5h = if cfg.output_tokens_5h > 0 {
            tokens_5h as f64 / cfg.output_tokens_5h as f64
        } else {
            0.0
        };
        let pct_7d = if cfg.output_tokens_7d > 0 {
            tokens_7d as f64 / cfg.output_tokens_7d as f64
        } else {
            0.0
        };
        let over = pct_5h >= cfg.warn_pct || pct_7d >= cfg.warn_pct;

        let status = UsageLimitStatus {
            output_tokens_5h: tokens_5h,
            output_tokens_7d: tokens_7d,
            limit_5h: cfg.output_tokens_5h,
            limit_7d: cfg.output_tokens_7d,
            pct_5h,
            pct_7d,
            over_warn_threshold: over,
            checked_at: now,
        };

        info!(
            "Usage check: 5h={tokens_5h}/{} ({:.0}%), 7d={tokens_7d}/{} ({:.0}%), over={}",
            cfg.output_tokens_5h,
            pct_5h * 100.0,
            cfg.output_tokens_7d,
            pct_7d * 100.0,
            over
        );

        // Persist into state.json for the menubar to read.
        let _ = self.update_state(|s| {
            s.usage = Some(status);
        });

        over
    }

    /// Run the full consolidation cycle, respecting budget and timeouts.
    async fn run_consolidation(&self) -> Result<()> {
        let client = self.client.as_ref().context(
            "API client unavailable — set ANTHROPIC_API_KEY or enable budget.use_claude_code_cli",
        )?;

        // Enumerate the subconscious-domain registry. Today the registry is
        // observation-only — native modules still flow through the
        // module-specific phases below. Stage 2+ of docs/14-dreaming-plugins.md
        // will move dispatch into the registry; building it here on every
        // cycle catches construction failures early and surfaces the
        // registered domain set in logs.
        let registry = DomainRegistry::boot(&self.config, &self.store);
        debug!(
            "Domain registry: {} native domains [{}]",
            registry.len(),
            registry
                .iter()
                .map(|d| d.name())
                .collect::<Vec<_>>()
                .join(", ")
        );

        // The idle cycle spends no model tokens (ruling D9): the LLM extractors
        // run in the reader's daily recon (`run_extractors`).
        let budget = self.config.budget.max_tokens_per_cycle;
        info!("Starting consolidation (no-API phases only)");

        // Phase 4: Intuition (no API budget — pure local transcript analysis)
        if self.config.modules.intuition.enabled {
            let module = IntuitionModule::new(&self.config, &self.store);
            if module.should_run()? {
                info!("Running intuition module (valence collection)");
                match module.run(client, 0).await {
                    Ok(_) => {
                        info!("Intuition complete");
                        // Backfill implicit feedback on surfaced insights
                        // now that valence outcomes are fresh.
                        match module.backfill_insight_feedback() {
                            Ok(n) if n > 0 => info!("Backfilled {n} insight feedback records"),
                            Ok(_) => {}
                            Err(e) => warn!("Insight feedback backfill failed: {e:#}"),
                        }
                    }
                    Err(e) => error!("Intuition failed: {e:#}"),
                }
            }
        }

        // Phase 6: Housekeeping (no API budget)
        let prospective = ProspectiveModule::new(&self.config, &self.store);
        prospective.cleanup_expired()?;

        // Phase 7 (Wave 1 item 6): engine-driven cadence — run every declared
        // external domain's consolidation that has come due (pin decay, atone
        // consolidate, …). Replaces the hand-written per-domain launchd
        // plists. Runs before the lane-health reading below so this cycle's
        // verdict already reflects the dispatch.
        self.dispatch_domain_consolidations(&registry);

        // Record the cycle in persistent state. `used` is derived from
        // the original budget minus whatever's left — saturates at zero
        // if modules somehow overspent (shouldn't, but defensive).
        let used = self
            .config
            .budget
            .max_tokens_per_cycle
            .saturating_sub(budget);
        let cycle_num = {
            let s = self
                .state
                .lock()
                .map_err(|e| anyhow::anyhow!("daemon state mutex poisoned: {e}"))?;
            s.total_cycles + 1
        };
        self.update_state(|s| {
            s.last_consolidation = Some(Utc::now());
            s.total_cycles += 1;
            s.total_tokens_used += used;
        })?;

        info!(
            "[cycle {cycle_num}] complete — used {used} tokens ({budget} remaining of {})",
            self.config.budget.max_tokens_per_cycle
        );

        // A1 firing detection — join injection receipts against finished
        // sessions' transcripts and turn tag echoes into honored feedback.
        // Runs before reinforcement so a firing potentiates in the same
        // cycle that detects it. Never fails the cycle.
        // Logged every cycle, zeros included, so a silent scan is visible.
        match crate::firings::scan(&self.store) {
            Ok(r) => info!(
                "Firing scan: {} session(s) scanned, {} fired, {} present-unused, {} pending, {} expired",
                r.sessions_scanned, r.fired, r.present_unused, r.pending, r.expired
            ),
            Err(e) => warn!("Firing scan failed: {e:#}"),
        }

        // Reinforcement: fade patterns once per elapsed day, feed
        // this cycle's honored/rejected feedback back onto the source patterns,
        // and evict the weakest so the store keeps what it uses. Runs after
        // dreaming (fresh patterns/associations) and intuition (fresh feedback),
        // and is the single writer of patterns.json's strength dimension.
        let reinforce_result = crate::consolidation::reinforce::run_cycle(&self.store);
        if let Ok(r) = &reinforce_result {
            info!(
                "Relink: {} live link(s), {} relinked, {} dropped, {} association(s) archived (dangling before {}/{})",
                r.links.live_links,
                r.links.relinked,
                r.links.dropped,
                r.links.archived,
                r.links.dangling_before,
                r.links.links_before
            );
        }
        match reinforce_result {
            Ok(r) if r.reactivated
                + r.weakened
                + r.stale_skipped
                + r.known_skipped
                + r.evicted
                + r.forgotten
                > 0 =>
            {
                info!(
                    "Reinforcement: {} reactivated, {} weakened, {} stale-skipped, {} known-skipped, {} forgotten, {} evicted, {} surviving",
                    r.reactivated,
                    r.weakened,
                    r.stale_skipped,
                    r.known_skipped,
                    r.forgotten,
                    r.evicted,
                    r.surviving
                )
            }
            Ok(_) => {}
            Err(e) => warn!("Reinforcement pass failed: {e:#}"),
        }

        // Retention also runs here, ahead of the lane-health reading, so this
        // cycle's verdict reflects the reap. Each store's own cap lives in
        // `registry::RETENTION`; the daemon's daily timer runs the same pass
        // even when no cycle does.
        for r in crate::modules::registry::run_retention() {
            if r.archived > 0 {
                info!(
                    "Retention: {} → {} overflow entries archived",
                    r.store, r.archived
                );
            }
        }

        // Wave 0: measure every experience lane and record a red/yellow/green
        // reading to dreams/lane-health.jsonl, so a dead lane names itself on
        // the menubar instead of rotting silently. Never fails the cycle.
        if let Err(e) = crate::modules::registry::write_lane_health(&self.store, cycle_num) {
            warn!("Lane-health computation failed: {e:#}");
        }

        // Run post-consolidation hooks (dream-metrics refresh, etc.)
        Self::run_post_wake_hooks();

        // D17 daemon-side weekly auto-prune (opt-in via config).
        if self.config.modules.dreaming.auto_prune_weekly
            && let Err(e) = Self::weekly_auto_prune_patterns(&self.store)
        {
            tracing::warn!("auto-prune (D17) failed: {e:#}");
        }

        // D8 daemon-side — opt-in. Idempotent via Association.auto_intention_id
        // so re-running across cycles only acts on newly-eligible associations.
        if self.config.modules.dreaming.auto_intentions_after_cycle
            && let Err(e) = self.cycle_auto_intentions()
        {
            tracing::warn!("auto-intentions (D8) failed: {e:#}");
        }

        // D19 daemon-side — opt-in drift warnings. Just logs to tracing,
        // doesn't write any files. Surfaces in the daemon's normal log
        // stream so the user notices via existing observability.
        if self.config.modules.dreaming.drift_warnings
            && let Err(e) = Self::cycle_drift_warnings(&self.store)
        {
            tracing::warn!("drift check (D19) failed: {e:#}");
        }

        // M17 daemon-side — auto-snapshot. On by default. Lets
        // `snapshot-diff` answer "what changed last cycle?" without
        // any manual snapshot command. Older snapshots move to
        // `_archived` (see cycle_auto_snapshot); nothing deletes them.
        if self.config.modules.dreaming.auto_snapshot_each_cycle
            && let Err(e) = Self::cycle_auto_snapshot(&self.store)
        {
            tracing::warn!("auto-snapshot (M17) failed: {e:#}");
        }

        Ok(())
    }

    /// Wave 1 item 6 — the engine drives every declared domain cadence.
    ///
    /// External domains declare `[consolidation] cadence` in their manifest,
    /// but until now only hand-written launchd plists actually ran any of
    /// them (atone had one; pinned never did, so pins never decayed). Each
    /// cycle this walks the registry and runs `consolidate()` for every
    /// external domain whose cadence has elapsed, tracking last-run stamps in
    /// `dreams/domain-cadence.json`. Failures log and leave the stamp
    /// unadvanced so the next cycle retries; nothing here fails the cycle.
    fn dispatch_domain_consolidations(&self, registry: &DomainRegistry) {
        let mut state: DomainCadenceState = if self.store.exists(DOMAIN_CADENCE_STATE) {
            self.store
                .read_json(DOMAIN_CADENCE_STATE)
                .unwrap_or_default()
        } else {
            DomainCadenceState::default()
        };
        let (ran, failed) = dispatch_due_consolidations(registry, &mut state, Utc::now());
        if ran > 0 || failed > 0 {
            info!("Domain cadence dispatch: {ran} consolidations ran, {failed} failed");
        }
        if ran > 0
            && let Err(e) = self.store.write_json(DOMAIN_CADENCE_STATE, &state)
        {
            warn!("Cannot persist domain-cadence state: {e:#}");
        }
    }

    /// M17 daemon hook — write the snapshot that `snapshot-diff` reads.
    ///
    /// Writing only. Bounding this directory belongs to retention, which
    /// archives old snapshots instead of deleting them; this used to hard-delete
    /// everything past the newest 30, which the plan of record forbids (archive
    /// before delete). Two owners of one directory, one of them destructive, is
    /// how a store quietly loses history — so there is now one owner.
    fn cycle_auto_snapshot(store: &Store) -> Result<()> {
        let _ = crate::graph_metrics::snapshot_for_diff(store)?;
        Ok(())
    }

    /// D8 daemon hook — promote eligible associations using the configured
    /// threshold. Reuses ProspectiveModule::auto_promote_associations so the
    /// CLI and daemon paths share one implementation.
    fn cycle_auto_intentions(&self) -> Result<()> {
        let mut associations: Vec<crate::modules::dreaming::Association> = self
            .store
            .read_json("dreams/associations.json")
            .unwrap_or_default();
        let patterns: Vec<crate::modules::dreaming::ExtractedPattern> = self
            .store
            .read_json("dreams/patterns.json")
            .unwrap_or_default();
        let pm = crate::modules::prospective::ProspectiveModule::new(&self.config, &self.store);
        let threshold = self.config.modules.dreaming.auto_intention_threshold;
        let (created, _skipped) =
            pm.auto_promote_associations(&mut associations, &patterns, threshold, false)?;
        if created > 0 {
            self.store
                .write_json("dreams/associations.json", &associations)?;
            tracing::info!(
                created,
                threshold,
                "D8 daemon: promoted associations to intentions"
            );
        }
        Ok(())
    }

    /// D19 daemon hook — emit a tracing::warn for each category whose
    /// average confidence dropped ≥10% week-over-week. Mirrors the
    /// `drift` CLI command's logic (sample-size floor of 3 per window).
    fn cycle_drift_warnings(store: &Store) -> Result<()> {
        use chrono::{DateTime, Duration, Utc};
        let patterns: Vec<crate::modules::dreaming::ExtractedPattern> =
            store.read_json("dreams/patterns.json").unwrap_or_default();
        let now = Utc::now();
        let cutoff_recent = now - Duration::days(7);
        let cutoff_prior = now - Duration::days(14);
        let mut recent: std::collections::HashMap<&str, (f64, usize)> =
            std::collections::HashMap::new();
        let mut prior: std::collections::HashMap<&str, (f64, usize)> =
            std::collections::HashMap::new();
        for p in &patterns {
            let Ok(ts) = DateTime::parse_from_rfc3339(&p.last_seen) else {
                continue;
            };
            let ts = ts.with_timezone(&Utc);
            let bucket = if ts >= cutoff_recent {
                Some(&mut recent)
            } else if ts >= cutoff_prior {
                Some(&mut prior)
            } else {
                None
            };
            if let Some(b) = bucket {
                let e = b.entry(p.category.as_str()).or_insert((0.0, 0));
                e.0 += p.confidence;
                e.1 += 1;
            }
        }
        let mut drifted: Vec<(String, f64, f64, f64)> = Vec::new();
        for (cat, (sum_p, n_p)) in &prior {
            if *n_p < 3 {
                continue;
            }
            let prior_avg = sum_p / *n_p as f64;
            let (sum_r, n_r) = recent.get(cat).copied().unwrap_or((0.0, 0));
            if n_r < 3 {
                continue;
            }
            let recent_avg = sum_r / n_r as f64;
            let rel_drop = (prior_avg - recent_avg) / prior_avg.max(1e-9);
            if rel_drop >= 0.10 {
                tracing::warn!(
                    category = cat,
                    prior_avg,
                    recent_avg,
                    relative_drop = rel_drop,
                    n_prior = n_p,
                    n_recent = n_r,
                    "D19: category-level confidence drift detected (≥10% week-over-week drop)",
                );
                drifted.push((cat.to_string(), prior_avg, recent_avg, rel_drop));
            }
        }
        Self::notify_drift(&drifted);
        Ok(())
    }

    /// Fire an osascript notification for D19 drift events. Batches multiple
    /// drifted categories into one notification to avoid spamming the user.
    /// Uses osascript instead of UNUserNotificationCenter — the latter crashes
    /// for unbundled processes (no bundle ID). Errors are non-fatal.
    fn notify_drift(drifted: &[(String, f64, f64, f64)]) {
        if drifted.is_empty() {
            return;
        }
        let body = if drifted.len() == 1 {
            let (cat, prior_avg, recent_avg, rel_drop) = &drifted[0];
            format!(
                "{cat}: {:.0}% drop (prior {:.2}, recent {:.2})",
                rel_drop * 100.0,
                prior_avg,
                recent_avg
            )
        } else {
            let cats: Vec<&str> = drifted.iter().map(|(c, _, _, _)| c.as_str()).collect();
            format!("{} categories drifted: {}", drifted.len(), cats.join(", "))
        };
        // Sanitize for embedding in an AppleScript string literal.
        let body = body
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', " ")
            .replace('\r', " ");
        let script = format!(
            "display notification \"{body}\" with title \"i-dream \u{2014} drift detected\" sound name \"Glass\""
        );
        match std::process::Command::new("osascript")
            .args(["-e", &script])
            .spawn()
        {
            Ok(mut child) => {
                if let Err(e) = child.wait() {
                    tracing::warn!("D19: osascript wait failed: {e}");
                }
            }
            Err(e) => {
                tracing::warn!("D19: osascript spawn failed: {e}");
            }
        }
    }

    /// D17 — runs at most once per ISO week. State tracked in
    /// dreams/auto-prune-state.json (last_run_iso). Conservative defaults:
    /// confidence < 0.40 AND last_seen older than 60 days. Backups are
    /// always written to dreams/pruned/<ts>.json so the user can restore
    /// via `i-dream prune-patterns --restore <ts>`.
    fn weekly_auto_prune_patterns(store: &Store) -> Result<()> {
        use chrono::{DateTime, Datelike, Duration, Utc};

        #[derive(serde::Serialize, serde::Deserialize, Default)]
        struct State {
            last_run_iso_week: String,
            last_run_ts: String,
            last_pruned: usize,
        }

        let now = Utc::now();
        let iso = now.iso_week();
        let this_week = format!("{}-W{:02}", iso.year(), iso.week());
        let state: State = store
            .read_json("dreams/auto-prune-state.json")
            .unwrap_or_default();
        if state.last_run_iso_week == this_week {
            return Ok(());
        }

        let cutoff = now - Duration::days(60);
        let all: Vec<crate::modules::dreaming::ExtractedPattern> =
            store.read_json("dreams/patterns.json").unwrap_or_default();
        let (to_prune, to_keep): (Vec<_>, Vec<_>) = all.into_iter().partition(|p| {
            if p.confidence >= 0.40 {
                return false;
            }
            let last_seen = DateTime::parse_from_rfc3339(&p.last_seen)
                .map(|dt| dt.with_timezone(&Utc))
                .unwrap_or(cutoff - Duration::days(1));
            last_seen < cutoff
        });

        // Even when nothing is pruned, advance the iso-week marker so we
        // don't re-scan every cycle within the same week.
        let stamp = now.format("%Y%m%d-%H%M%S").to_string();
        if !to_prune.is_empty() {
            let backup_rel = format!("dreams/pruned/{}.json", stamp);
            if let Some(parent) = store.path(&backup_rel).parent() {
                std::fs::create_dir_all(parent)?;
            }
            store.write_json(&backup_rel, &to_prune)?;
            store.write_json("dreams/patterns.json", &to_keep)?;
            tracing::info!(pruned = to_prune.len(), backup = %store.path(&backup_rel).display(),
                "D17 auto-prune (weekly) ran");
        }
        let new_state = State {
            last_run_iso_week: this_week,
            last_run_ts: now.to_rfc3339(),
            last_pruned: to_prune.len(),
        };
        store.write_json("dreams/auto-prune-state.json", &new_state)?;
        Ok(())
    }


    /// Manually trigger a dream cycle.
    ///
    /// The `All` case delegates to `module.run`, which owns its own
    /// tracer. Single-phase runs (`Sws`/`Rem`/`Wake`) create a tracer
    /// here and bracket the call with CycleStart/CycleEnd so their
    /// trace files look structurally identical to a full-cycle trace on
    /// the dashboard.
    pub async fn run_dream(&self, phase: DreamPhase) -> Result<()> {
        let client = self.client.as_ref().context(
            "API client unavailable — set ANTHROPIC_API_KEY or enable budget.use_claude_code_cli",
        )?;

        // Check usage limits before spending API tokens. The CLI and menubar
        // both surface this as a warning rather than a hard block, but the
        // daemon records the status so callers can display it.
        if self.check_usage_limit() {
            warn!(
                "Usage over warn threshold ({:.0}% of 5h limit, {:.0}% of 7d limit). \
                 Proceeding with manual trigger.",
                self.store
                    .read_json::<DaemonState>("state.json")
                    .ok()
                    .and_then(|s| s.usage)
                    .map(|u| u.pct_5h * 100.0)
                    .unwrap_or(0.0),
                self.store
                    .read_json::<DaemonState>("state.json")
                    .ok()
                    .and_then(|s| s.usage)
                    .map(|u| u.pct_7d * 100.0)
                    .unwrap_or(0.0),
            );
        }

        let module = DreamingModule::new(&self.config, &self.store);
        let budget = self.config.budget.max_tokens_per_cycle;

        match phase {
            DreamPhase::All => {
                // Run the full consolidation pipeline (all modules) so
                // manual dream cycles don't silently skip InsightDigest,
                // Metacog, and Intuition.
                self.run_consolidation().await?;
                return Ok(());
            }
            DreamPhase::Sws => {
                let tracer = DreamTracer::new(&self.store);
                tracer.emit(
                    TracePhase::Init,
                    EventKind::CycleStart,
                    "manual: sws only".to_string(),
                    vec![],
                    vec![tracer.trace_rel_path().to_string()],
                )?;
                let (tokens, _, _) = module.run_sws(client, budget, &tracer).await?;
                tracer.note(
                    TracePhase::Done,
                    EventKind::CycleEnd,
                    format!("total_tokens={tokens}"),
                )?;
            }
            DreamPhase::Rem => {
                let tracer = DreamTracer::new(&self.store);
                tracer.emit(
                    TracePhase::Init,
                    EventKind::CycleStart,
                    "manual: rem only".to_string(),
                    vec![],
                    vec![tracer.trace_rel_path().to_string()],
                )?;
                let (tokens, _) = module.run_rem(client, budget, &tracer).await?;
                tracer.note(
                    TracePhase::Done,
                    EventKind::CycleEnd,
                    format!("total_tokens={tokens}"),
                )?;
            }
            DreamPhase::Wake => {
                let tracer = DreamTracer::new(&self.store);
                tracer.emit(
                    TracePhase::Init,
                    EventKind::CycleStart,
                    "manual: wake only".to_string(),
                    vec![],
                    vec![tracer.trace_rel_path().to_string()],
                )?;
                let (tokens, _) = module.run_wake(client, budget, &tracer).await?;
                tracer.note(
                    TracePhase::Done,
                    EventKind::CycleEnd,
                    format!("total_tokens={tokens}"),
                )?;
                Self::run_post_wake_hooks();
            }
        }

        Ok(())
    }

    /// Refresh the dream metrics after a cycle. Failures are logged, never
    /// fatal. The post-wake writers that put "auto-insights" into the gcc
    /// runtime notes and filed proposals from insights are retired (docs/29
    /// §5): text injection is not the lever, and the reader lands findings.
    fn run_post_wake_hooks() {
        let home = match dirs::home_dir() {
            Some(h) => h,
            None => return,
        };

        let hooks = [home.join(".claude/scripts/dream-metrics.sh")];

        for hook in &hooks {
            if hook.exists() {
                info!("Running post-wake hook: {}", hook.display());
                match std::process::Command::new("bash")
                    .arg(hook)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                {
                    Ok(mut child) => {
                        // Wait briefly for the script — these are lightweight.
                        match child.wait() {
                            Ok(status) if status.success() => {
                                info!("Post-wake hook succeeded: {}", hook.display());
                            }
                            Ok(status) => {
                                let stderr = child.stderr.take().map(|mut s| {
                                    let mut buf = String::new();
                                    std::io::Read::read_to_string(&mut s, &mut buf).ok();
                                    buf
                                });
                                warn!(
                                    "Post-wake hook exited {}: {} ({})",
                                    status,
                                    hook.display(),
                                    stderr.unwrap_or_default().trim()
                                );
                            }
                            Err(e) => warn!("Post-wake hook wait failed: {e:#}"),
                        }
                    }
                    Err(e) => warn!("Failed to spawn post-wake hook {}: {e:#}", hook.display()),
                }
            }
        }
    }

    /// Stop a running daemon, verifying liveness and waiting for exit.
    ///
    /// Protocol:
    ///   1. If no PID file → nothing to do.
    ///   2. If PID file exists but process is dead → clean stale file,
    ///      report, return. **Never signal a stale PID** — it may have
    ///      been recycled by an unrelated process.
    ///   3. Send SIGTERM, poll for up to 3 s for the process to exit.
    ///   4. If still alive, fall back to SIGKILL and give it 200 ms.
    ///   5. Remove the PID file as the final step (the daemon's own
    ///      shutdown path also tries to remove it, whichever wins is
    ///      fine — `NotFound` is ignored).
    pub async fn stop() -> Result<()> {
        let pid_path = pid_file_path();
        let pid = match read_pid_file(&pid_path) {
            Some(p) => p,
            None => {
                println!("No daemon running (no PID file found)");
                return Ok(());
            }
        };

        if !is_process_alive(pid) {
            println!("Stale PID file (PID {pid} is not alive), cleaning up");
            let _ = std::fs::remove_file(&pid_path);
            return Ok(());
        }

        // Liveness is not identity: a recycled PID can belong to any
        // process, and signaling a stranger is the one unrecoverable
        // mistake here. Only signal a process VERIFIED to be i-dream —
        // identity-unknown (ps unavailable) fails CLOSED, mirroring the
        // start guard; not stopping is recoverable, a killed stranger
        // is not (gate finding A1, 2026-07-18).
        match crate::status::process_exe_path(pid) {
            Some(exe) if exe.file_name().is_some_and(|n| n == "i-dream") => {}
            Some(exe) => {
                println!(
                    "PID file points at PID {pid}, but that process is {} — \
                     not signaling it. Cleaning up the stale PID file.",
                    exe.display()
                );
                let _ = std::fs::remove_file(&pid_path);
                return Ok(());
            }
            None => {
                println!(
                    "Cannot verify PID {pid}'s identity (ps unavailable) — refusing to \
                     signal it. If you're sure it's stale, remove {} yourself.",
                    pid_path.display()
                );
                return Ok(());
            }
        }

        // Send SIGTERM. Safety: we verified the PID is alive and the
        // kill(2) syscall with a valid signal is always well-defined.
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }

        // Poll for graceful exit (30 × 100 ms = 3 s).
        let exited = wait_for_exit(pid, 30, Duration::from_millis(100)).await;

        if !exited {
            warn!("Daemon (PID {pid}) did not exit on SIGTERM, sending SIGKILL");
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
            // Give the kernel a moment to reap.
            tokio::time::sleep(Duration::from_millis(200)).await;
            let _ = std::fs::remove_file(&pid_path);
            println!("Force-stopped daemon (PID {pid})");
        } else {
            let _ = std::fs::remove_file(&pid_path);
            println!("Stopped daemon (PID {pid})");
        }
        Ok(())
    }

}

/// Read and parse the daemon PID file, returning `None` if the file
/// doesn't exist or the contents are unparseable. Broken contents get
/// logged but produce `None` so callers can treat it as "no daemon".
pub(crate) fn read_pid_file(path: &Path) -> Option<i32> {
    let content = std::fs::read_to_string(path).ok()?;
    match content.trim().parse::<i32>() {
        Ok(pid) => Some(pid),
        Err(e) => {
            warn!("PID file at {} is corrupt: {e}", path.display());
            None
        }
    }
}

/// Atomically write a PID to the PID file. Uses tmp+rename so a
/// reader will never observe a half-written file.
fn write_pid_file(path: &Path, pid: u32) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("pid.tmp");
    std::fs::write(&tmp, pid.to_string())
        .with_context(|| format!("Failed to write PID file tmp at {}", tmp.display()))?;
    std::fs::rename(&tmp, path)
        .with_context(|| format!("Failed to rename PID file to {}", path.display()))?;
    Ok(())
}

/// Check whether a PID refers to a process we could signal.
///
/// Uses `kill(pid, 0)` — the null signal, which performs the usual
/// permission and existence checks without actually delivering a
/// signal. Returns `true` iff the process exists. This is the portable
/// Unix idiom and is exactly what `systemctl` / `docker` do.
pub(crate) fn is_process_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    // Safety: kill(2) with sig=0 is always safe — it performs checks
    // but delivers no signal, and has no side effects on the target.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Relative path (under the data dir) of the engine-dispatch cadence ledger.
const DOMAIN_CADENCE_STATE: &str = "dreams/domain-cadence.json";

/// When each external domain's consolidation last ran under engine dispatch.
/// Persisted at `dreams/domain-cadence.json` so cadences survive daemon
/// restarts.
#[derive(Debug, Default, Serialize, Deserialize)]
struct DomainCadenceState {
    #[serde(default)]
    last_run: std::collections::HashMap<String, DateTime<Utc>>,
}

/// Output tokens on one assistant transcript record. Claude Code nests usage
/// under `message`; the top-level forms are kept for older transcripts.
fn assistant_output_tokens(val: &serde_json::Value) -> u64 {
    [
        "/message/usage/output_tokens",
        "/usage/output_tokens",
        "/usage/outputTokens",
    ]
    .iter()
    .find_map(|p| val.pointer(p).and_then(|v| v.as_u64()))
    .unwrap_or(0)
}

/// Where the account-wide usage gate lives. It holds paid work; where it is
/// missing, the transcript-count limits in `[limits]` hold the daemon's cycle.
fn shared_usage_gate_script() -> std::path::PathBuf {
    usage_gate_script_in(&dirs::home_dir().unwrap_or_default())
}

fn usage_gate_script_in(home: &Path) -> std::path::PathBuf {
    home.join(".claude/scripts/cron/usage-gate.sh")
}

/// Ask the account-wide usage gate whether background work may spend tokens.
///
/// The same gate the nightly residue review uses, so the daemon stands down
/// when the owner's 5-hour or weekly window is nearly spent. Returns the gate's
/// detail line when it is closed, `None` when open or when the gate script is
/// missing or unreadable (a broken gate must not silently stop dreaming).
pub(crate) fn shared_usage_gate_closed() -> Option<String> {
    usage_gate_closed_in(&dirs::home_dir()?)
}

fn usage_gate_closed_in(home: &Path) -> Option<String> {
    let script = usage_gate_script_in(home);
    if !script.exists() {
        return None;
    }
    let out = std::process::Command::new("bash").arg(&script).output().ok()?;
    if out.status.code() == Some(1) {
        let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Some(line.replace('\t', " "));
    }
    None
}

/// Parse a manifest cadence word into a period. Vocabulary in the wild:
/// "daily", "weekly", "every-2-days" (plus "hourly"/"every-N-hours" for
/// symmetry). Unknown values yield None — the caller warns and skips, so a
/// typo'd manifest can't silently settle on some default rhythm.
fn parse_cadence(s: &str) -> Option<chrono::Duration> {
    let s = s.trim().to_ascii_lowercase();
    match s.as_str() {
        "hourly" => return Some(chrono::Duration::hours(1)),
        "daily" => return Some(chrono::Duration::days(1)),
        "weekly" => return Some(chrono::Duration::weeks(1)),
        _ => {}
    }
    let rest = s.strip_prefix("every-")?;
    if let Some(n) = rest.strip_suffix("-days") {
        return n.parse::<i64>().ok().map(chrono::Duration::days);
    }
    if let Some(n) = rest.strip_suffix("-hours") {
        return n.parse::<i64>().ok().map(chrono::Duration::hours);
    }
    None
}

/// Run `consolidate()` for every external domain whose cadence has elapsed.
/// Returns `(ran, failed)`. Success advances the domain's last-run stamp;
/// failure leaves it, so the next cycle retries. Native modules (their
/// synthetic manifests carry no script) and disabled specs are skipped.
fn dispatch_due_consolidations(
    registry: &DomainRegistry,
    state: &mut DomainCadenceState,
    now: DateTime<Utc>,
) -> (usize, usize) {
    let (mut ran, mut failed) = (0usize, 0usize);
    for d in registry.iter() {
        let spec = &d.manifest().consolidation;
        if !spec.enabled || spec.script.is_none() {
            continue;
        }
        let Some(period) = parse_cadence(&spec.cadence) else {
            warn!(
                "Domain '{}' has unparseable consolidation cadence '{}' — skipping",
                d.name(),
                spec.cadence
            );
            continue;
        };
        if let Some(last) = state.last_run.get(d.name())
            && now - *last < period
        {
            continue;
        }
        match d.consolidate() {
            Ok(report) => {
                info!(
                    "Domain '{}' consolidated: {} events, {}ms{}",
                    d.name(),
                    report.events_processed,
                    report.runtime_ms,
                    report
                        .note
                        .as_deref()
                        .map(|n| format!(" ({n})"))
                        .unwrap_or_default()
                );
                state.last_run.insert(d.name().to_string(), now);
                ran += 1;
            }
            Err(e) => {
                warn!("Domain '{}' consolidation failed: {e:#}", d.name());
                failed += 1;
            }
        }
    }
    (ran, failed)
}

/// How often the daemon runs retention on its own, apart from any cycle.
const RETENTION_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Which of the daemon's clocks came due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tick {
    Retention,
    ExtractorRetry,
    IdleCheck,
}

/// The daemon's three clocks: daily cleanup, the nightly-run retry, and the
/// idle check.
///
/// Each keeps its own schedule across calls to `next`. A timer built fresh on
/// every pass of the daemon loop restarts whenever anything else fires, and
/// hook events and the retry clock fire more often than the idle check, so it
/// would never come due.
struct LoopTimers {
    retention: tokio::time::Interval,
    extractor_retry: tokio::time::Interval,
    idle_check: tokio::time::Interval,
}

impl LoopTimers {
    /// Cleanup and the retry look fire at once and then on their period; the
    /// idle check first fires one full interval after startup.
    fn new(check_interval: Duration) -> Self {
        use tokio::time::{interval, interval_at, Instant, MissedTickBehavior};
        let mut timers = Self {
            retention: interval(RETENTION_INTERVAL),
            extractor_retry: interval(EXTRACTOR_RETRY_CHECK),
            idle_check: interval_at(Instant::now() + check_interval, check_interval),
        };
        for t in [&mut timers.retention, &mut timers.extractor_retry, &mut timers.idle_check] {
            t.set_missed_tick_behavior(MissedTickBehavior::Delay);
        }
        timers
    }

    /// Wait for whichever clock comes due next. Safe to drop mid-wait.
    async fn next(&mut self) -> Tick {
        tokio::select! {
            _ = self.retention.tick() => Tick::Retention,
            _ = self.extractor_retry.tick() => Tick::ExtractorRetry,
            _ = self.idle_check.tick() => Tick::IdleCheck,
        }
    }
}

/// Trim every bounded store and the launchd log, off the async threads since
/// the pass walks directories and shells out to `trash`. Never fails the daemon.
async fn run_daily_retention() {
    match tokio::task::spawn_blocking(crate::modules::registry::run_retention).await {
        Ok(reports) => {
            for r in reports.iter().filter(|r| r.archived > 0) {
                info!("Retention (daily): {} → {} overflow entries archived", r.store, r.archived);
            }
        }
        Err(e) => warn!("Daily retention task failed: {e}"),
    }
}

/// Poll `is_process_alive` up to `attempts` times waiting `interval`
/// between each check. Returns `true` as soon as the process is gone,
/// `false` if it was still alive at the final check.
async fn wait_for_exit(pid: i32, attempts: u32, interval: Duration) -> bool {
    for _ in 0..attempts {
        if !is_process_alive(pid) {
            return true;
        }
        tokio::time::sleep(interval).await;
    }
    !is_process_alive(pid)
}

pub(crate) fn pid_file_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".claude/subconscious/daemon.pid")
}

/// Remove any stale socket file before binding, but only if no live daemon
/// is already listening on it.
///
/// Strategy:
///   1. If the socket file exists, try connecting to it.
///   2. If the connect succeeds, a daemon is alive — return an error so the
///      caller knows not to proceed (duplicate-start prevention).
///   3. If the connect fails (ECONNREFUSED / ENOENT / similar), the socket
///      is stale — remove it and proceed normally.
///   4. If no file exists, just ensure the parent directory is present.
fn bind_socket(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if path.exists() {
        // Probe: if another daemon is listening, connecting will succeed.
        match std::os::unix::net::UnixStream::connect(path) {
            Ok(_) => {
                anyhow::bail!(
                    "A daemon is already running on socket {}. \
                     Use `i-dream stop` first.",
                    path.display()
                );
            }
            Err(_) => {
                // Socket file is stale — safe to remove.
                std::fs::remove_file(path).with_context(|| {
                    format!("Failed to remove stale socket at {}", path.display())
                })?;
            }
        }
    }
    Ok(())
}

/// D6 v2: refresh per-project briefs that have new pattern activity
/// since the last brief generation. Compares each project's most
/// recent pattern last_seen against the brief file's mtime; if newer,
/// regenerates the brief.
pub async fn regen_dirty_project_briefs(config: &Config, store: &Store, client: &ClaudeClient) -> u64 {
    use crate::modules::dreaming::ExtractedPattern;
    use std::collections::HashMap;
    let patterns: Vec<ExtractedPattern> = store
        .read_json("dreams/patterns.json")
        .unwrap_or_default();
    if patterns.is_empty() {
        return 0;
    }
    // Map project_id → max(last_seen) across its patterns.
    let mut latest: HashMap<String, chrono::DateTime<chrono::Utc>> = HashMap::new();
    for p in &patterns {
        for proj in &p.source_projects {
            if let Ok(ts) = chrono::DateTime::parse_from_rfc3339(&p.last_seen) {
                let ts_utc = ts.with_timezone(&chrono::Utc);
                latest
                    .entry(proj.clone())
                    .and_modify(|cur| {
                        if ts_utc > *cur {
                            *cur = ts_utc;
                        }
                    })
                    .or_insert(ts_utc);
            }
        }
    }
    let pbm =
        crate::modules::project_briefs::ProjectBriefsModule::new(config, store);
    let mut regen = 0u32;
    let mut spent = 0u64;
    let cwds = pbm.project_cwds();
    if let Err(e) = pbm.prune_unreachable(&cwds) {
        warn!("project briefs: prune failed: {e:#}");
    }
    for (proj, ts) in latest {
        let Some(cwd) =
            crate::modules::project_briefs::ProjectBriefsModule::real_cwd_for(&proj, &cwds)
        else {
            continue;
        };
        let brief_path = store.path(&format!("dreams/project-briefs/{proj}.md"));
        // Regenerate if missing OR pattern activity is newer than the brief mtime.
        let needs = !brief_path.exists()
            || std::fs::metadata(&brief_path)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|sys| chrono::DateTime::<chrono::Utc>::from(sys) < ts)
                .unwrap_or(true);
        if !needs {
            continue;
        }
        match pbm.generate_for_project(client, &proj, &cwd).await {
            Ok((tokens, _)) => {
                info!("D6 v2: regenerated brief for {proj} ({tokens} tokens)");
                regen += 1;
                spent += tokens;
            }
            Err(e) => warn!("D6 v2: brief regen failed for {proj}: {e:#}"),
        }
    }
    if regen > 0 {
        info!("D6 v2: refreshed {regen} project brief(s) post-cycle");
    }
    spent
}

/// What one extractor run has spent against its token budget. The spend is
/// the true sum, so a run that overshoots its budget reads as an overshoot;
/// only the room left for the next stage floors at zero.
struct SpendTally {
    budget: u64,
    spent: u64,
}

impl SpendTally {
    fn new(budget: u64) -> Self {
        Self { budget, spent: 0 }
    }

    fn add(&mut self, tokens: u64) {
        self.spent += tokens;
    }

    fn remaining(&self) -> u64 {
        self.budget.saturating_sub(self.spent)
    }
}

/// The model-spending extractors over the owner's interactive sessions:
/// dreaming (SWS, REM, wake), metacog and introspection. Ruling D9 keeps
/// them out of the idle cycle; the reader's daily recon runs them, inside
/// the per-cycle token budget and runtime cap. A module that fails does not
/// stop the others; the result names it.
pub async fn run_extractors(config: &Config, store: &Store, client: &ClaudeClient) -> Result<ExtractorRun> {
    let mut failed: Vec<&'static str> = Vec::new();
    let mut tally = SpendTally::new(config.budget.max_tokens_per_cycle);
    let deadline = tokio::time::Instant::now()
        + Duration::from_secs(config.budget.max_runtime_minutes * 60);
    // Phase 1: Dreaming (50% of budget)
    if config.modules.dreaming.enabled {
        let module = DreamingModule::new(config, store);
        if module.should_run()? {
            let dreaming_budget = tally.remaining() / 2;
            info!("Running dreaming module (budget: {dreaming_budget} tokens)");
            match tokio::time::timeout(
                deadline - tokio::time::Instant::now(),
                module.run(client, dreaming_budget),
            )
            .await
            {
                Ok(Ok(tokens)) => {
                    tally.add(tokens);
                    info!("Dreaming complete ({tokens} tokens used)");
                }
                Ok(Err(e)) => {
                    error!("Dreaming failed: {e:#}");
                    failed.push("dreaming");
                }
                Err(_) => {
                    warn!("Dreaming timed out");
                    failed.push("dreaming");
                }
            }
        }
    }

    // Phase 2: Metacognitive analysis (25% of remaining budget)
    if config.modules.metacog.enabled && tally.remaining() > 0 {
        let module = MetacogModule::new(config, store);
        if module.should_run()? {
            let metacog_budget = tally.remaining() / 2;
            info!("Running metacog module (budget: {metacog_budget} tokens)");
            match tokio::time::timeout(
                deadline - tokio::time::Instant::now(),
                module.run(client, metacog_budget),
            )
            .await
            {
                Ok(Ok(tokens)) => {
                    tally.add(tokens);
                    info!("Metacog complete ({tokens} tokens used)");
                }
                Ok(Err(e)) => {
                    error!("Metacog failed: {e:#}");
                    failed.push("metacog");
                }
                Err(_) => {
                    warn!("Metacog timed out");
                    failed.push("metacog");
                }
            }
        }
    }

    // Phase 3: Introspection (remaining budget)
    if config.modules.introspection.enabled && tally.remaining() > 0 {
        let module = IntrospectionModule::new(config, store);
        if module.should_run()? {
            info!("Running introspection module (budget: {} tokens)", tally.remaining());
            match tokio::time::timeout(
                deadline - tokio::time::Instant::now(),
                module.run(client, tally.remaining()),
            )
            .await
            {
                Ok(Ok(tokens)) => {
                    tally.add(tokens);
                    info!("Introspection complete ({tokens} tokens used)");
                }
                Ok(Err(e)) => {
                    error!("Introspection failed: {e:#}");
                    failed.push("introspection");
                }
                Err(_) => {
                    warn!("Introspection timed out");
                    failed.push("introspection");
                }
            }
        }
    }

    let used = tally.spent;
    record_extractor_spend(store, used, config.budget.max_tokens_per_cycle, &failed, Utc::now())?;
    info!(
        "[extractors] finished: used {used} tokens of {}, {} module(s) failed",
        config.budget.max_tokens_per_cycle,
        failed.len()
    );
    Ok(ExtractorRun { tokens: used, failed })
}

/// What one nightly extractor run spent and which modules did not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractorRun {
    pub tokens: u64,
    pub failed: Vec<&'static str>,
}

/// How often the daemon looks for a nightly run that still needs another try.
const EXTRACTOR_RETRY_CHECK: Duration = Duration::from_secs(5 * 60);

/// The shortest gap between two retries started by the daemon, long enough
/// for the previous one to finish and record its result.
const EXTRACTOR_RETRY_SPACING: Duration = Duration::from_secs(20 * 60);

/// How many files and connections the daemon may hold open. launchd starts a
/// program with 256, and a few dozen sessions' hooks calling at once use that up.
const OPEN_FILES: libc::rlim_t = 4096;

/// Lets the daemon hold more connections at once, as far as the system allows.
fn raise_file_limit() -> libc::rlim_t {
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: both calls only read or write the struct passed to them.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) == 0 && lim.rlim_cur < OPEN_FILES {
            let want = libc::rlimit { rlim_cur: OPEN_FILES.min(lim.rlim_max), rlim_max: lim.rlim_max };
            if libc::setrlimit(libc::RLIMIT_NOFILE, &want) == 0 {
                return want.rlim_cur;
            }
        }
    }
    lim.rlim_cur
}

/// Whether the nightly run may be started again now. `since_last` is how long ago
/// this daemon last started one. The questions that start a program come last.
fn retry_is_due(
    home: &Path,
    retry: &crate::reader::ExtractorRetry,
    since_last: Option<Duration>,
    asleep: impl FnOnce() -> bool,
    now: DateTime<Utc>,
) -> bool {
    // The gcc daily run retries this job itself; a second retry here would pay twice.
    !crate::settings::daily_run_is_on_in(home)
        && now >= retry.not_before
        && since_last.is_none_or(|t| t >= EXTRACTOR_RETRY_SPACING)
        && !asleep()
        && usage_gate_closed_in(home).is_none()
        && crate::pause::current(home).is_none()
}

/// Run the nightly job again if it was held back or failed, and the machine
/// can now finish it.
///
/// The scheduler fires each job once per day, even when that moment is a dark
/// wake, so the retry lives here: the daemon is running whenever the Mac is
/// truly awake. The child is the full nightly job, which updates or clears the
/// retry record itself.
fn retry_extractors_if_due(last_spawn: &mut Option<tokio::time::Instant>) {
    let Some(retry) = crate::reader::ReaderState::load().extractors_retry else {
        return;
    };
    let home = dirs::home_dir().unwrap_or_default();
    let asleep = || crate::power::sleep_bound_reason().is_some();
    if !retry_is_due(&home, &retry, last_spawn.map(|t| t.elapsed()), asleep, Utc::now()) {
        return;
    }
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            warn!("cannot retry the nightly run: {e}");
            return;
        }
    };
    *last_spawn = Some(tokio::time::Instant::now());
    info!("retrying the nightly run ({}; {} failure(s) so far)", retry.reason, retry.failures);
    match tokio::process::Command::new(exe)
        .args(["reader", "recon"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
        }
        Err(e) => warn!("cannot retry the nightly run: {e}"),
    }
}

/// One row per extractor run: what it spent against its budget. `verify`
/// judges the budget from the newest row.
pub const EXTRACTOR_SPEND_LOG: &str = "logs/extractor-spend.jsonl";

/// Record what the daily extractors spent, so the running token total and
/// the budget check include it.
///
/// The extractors run in the reader's own process, not the daemon's, so this
/// adds to `state.json` on disk; the daemon adopts the larger total the next
/// time it writes (`merge_newer`).
pub fn record_extractor_spend(
    store: &Store,
    tokens: u64,
    budget: u64,
    failed: &[&str],
    now: DateTime<Utc>,
) -> Result<()> {
    let mut row = serde_json::json!({"ts": now.to_rfc3339(), "tokens": tokens, "budget": budget});
    if !failed.is_empty() {
        row["failed"] = serde_json::json!(failed);
    }
    store.append_jsonl(EXTRACTOR_SPEND_LOG, &row)?;
    if tokens > 0 {
        let mut state: DaemonState = if store.exists("state.json") {
            store.read_json("state.json")?
        } else {
            DaemonState::default()
        };
        state.total_tokens_used += tokens;
        store.write_json("state.json", &state)?;
    }
    Ok(())
}

/// Handle a single hook-script connection.
///
/// Protocol: the client writes one JSON line and closes the write half.
/// We parse it into a `HookEvent`, append to `logs/events.jsonl`, touch
/// the activity signal via the `last_activity` field (task #6 will wire
/// this into state.json), and write an empty response.
///
/// Task #4 (SessionStart response injection) will populate the response
/// body with matched intuitions/intentions for `SessionStart` events.
async fn handle_hook_connection(stream: UnixStream, store: &Store, settings: MatchSettings) -> Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);

    // Read a single line — the hook scripts send exactly one JSON object,
    // newline-terminated. The timeout bounds a client that connects and
    // then neither terminates its line nor closes (each such connection
    // would otherwise pin a task indefinitely).
    let mut line = String::new();
    let bytes_read = match tokio::time::timeout(
        Duration::from_secs(10),
        reader.read_line(&mut line),
    )
    .await
    {
        Ok(read) => read?,
        Err(_) => {
            debug!("Hook connection sent no complete line within 10s, dropping");
            return Ok(());
        }
    };
    if bytes_read == 0 {
        debug!("Empty hook connection, ignoring");
        return Ok(());
    }

    let trimmed = line.trim();
    let event: HookEvent = serde_json::from_str(trimmed)
        .with_context(|| format!("Invalid hook event payload: {trimmed}"))?;
    debug!("Received hook event: {event:?}");

    let record = HookEventRecord::new(event.clone());
    store.append_jsonl(EVENTS_LOG, &record)?;

    // Per-event side effects. `ToolUse` gets a lightweight realtime
    // sample written to metacog/activity.jsonl — the per-tool heartbeat
    // that complements the deep batch sampling done during consolidation.
    // Best-effort: a failed activity write must not drop the event ack.
    if let HookEvent::ToolUse { tool, ts } = &event {
        let sample = ToolActivitySample {
            received_at: record.received_at,
            tool: tool.clone(),
            hook_ts: *ts,
        };
        if let Err(e) = store.append_jsonl(METACOG_ACTIVITY_LOG, &sample) {
            warn!("Failed to write metacog activity sample: {e:#}");
        }
    }

    // `UserSignal` gets a secondary write to logs/signals.jsonl so the
    // dreaming module can query sentiment trends independently of the
    // general event stream. Best-effort like the metacog activity write.
    if let HookEvent::UserSignal { .. } = &event
        && let Err(e) = store.append_jsonl(SIGNALS_LOG, &record)
    {
        warn!("Failed to write user signal to signals log: {e:#}");
    }

    // D3 v2 (2026-05-01): if this user prompt is a correction and any
    // dream-spawned intention fired in the recent past, infer that the
    // surfaced intention was unhelpful and write an auto-downvote into
    // insight-feedback.jsonl. The next Wake cycle will apply it; per D3 v1,
    // confidence dropping below 0.2 then marks the source association
    // dismissed permanently.
    if let HookEvent::UserSignal {
        correction,
        positive,
        session_id,
        entrypoint,
        prompt_words,
        ..
    } = &event
    {
        // A prompt that both corrects and praises says nothing clear.
        let rating = match (*correction, *positive) {
            (true, false) => Some(("down", "auto-correction")),
            (false, true) => Some(("up", "auto-positive")),
            _ => None,
        };
        if let Some((rating, source)) = rating
            && let Err(e) = vote_on_surfaced_intentions(
                store,
                session_id.as_deref(),
                entrypoint.as_deref(),
                rating,
                source,
                prompt_words,
            )
        {
            warn!("feedback vote failed: {e:#}");
        }
    }

    // SessionStart is the only event that gets a non-empty response —
    // the hook script echoes whatever we write back into Claude's context.
    // For all other events we just ack with an empty body.
    let build_started = std::time::Instant::now();
    let (response, shown, shown_to) = match &event {
        HookEvent::SessionStart {
            cwd, entrypoint, ..
        } if crate::transcript::classify_fields(entrypoint.as_deref(), cwd.as_deref())
            != crate::transcript::TranscriptKind::Interactive =>
        {
            // A headless run (juror, linter, reviewer) or an agent seat in a
            // scratch or worktree directory gets no briefing, so it spends no
            // intention budget and can cast no vote. Same classifier as the
            // learning modules use.
            (String::new(), vec![], None)
        }
        HookEvent::SessionStart { cwd, session_id, .. } => {
            let (text, ids, _has_introspection) = build_session_start_response_for(
                store,
                cwd.as_deref(),
                session_id.as_deref(),
                false,
            );
            (text, ids, session_id.clone())
        }
        HookEvent::PromptRules { cwd, entrypoint, .. }
            if crate::transcript::classify_fields(entrypoint.as_deref(), cwd.as_deref())
                != crate::transcript::TranscriptKind::Interactive =>
        {
            (String::new(), vec![], None)
        }
        HookEvent::PromptRules { session_id, prompt_words, asks, .. } => {
            let (text, ids) = rules_for_prompt(store, session_id.as_deref(), prompt_words, asks.as_deref(), settings);
            (text, ids, session_id.clone())
        }
        _ => (String::new(), vec![], None),
    };
    if !response.is_empty() {
        // A hung-up client (its recv timeout beat our build) is a delivery
        // miss, not a malfunction — log it as such, with the latency that
        // caused it, instead of the generic handler-failed warn.
        let write_result = async {
            writer.write_all(response.as_bytes()).await?;
            writer.shutdown().await
        }
        .await;
        if let Err(e) = write_result {
            if e.kind() == std::io::ErrorKind::BrokenPipe {
                debug!(
                    "SessionStart briefing undeliverable — client hung up first \
                     (briefing {} bytes, built in {}ms)",
                    response.len(),
                    build_started.elapsed().as_millis()
                );
                return Ok(());
            }
            return Err(e.into());
        }
        // Delivered: only now do the shown rules count as surfaced, spend a
        // fire, and become what a later correction or praise votes on.
        record_surfacings(store, &shown, shown_to.as_deref());
    }

    Ok(())
}

/// When the owner corrects or praises Claude, vote on the dream-made rules that
/// session was shown.
///
/// A fire is recorded only once a rule's text was handed over, so the session's
/// own fired records are exactly what it saw; there is no time window. Each
/// (session, intention, rating) is voted once, however many times the owner
/// repeats themselves. Only interactive sessions vote: a known headless
/// entrypoint never does, and an absent one (an older hook) can only match
/// fires from a session that passed SessionStart's own filter.
/// Words that carry no topic in a chat prompt, on top of the rule-order words.
const PROMPT_FILLER_WORDS: &[&str] = &[
    "please", "again", "like", "want", "need", "okay", "thanks", "going", "doing", "think",
    "know", "said", "wrong", "right", "something", "thing", "still", "really", "because",
    "were", "been", "much", "some", "back", "work", "works", "good", "same", "does", "didn",
];

/// The most votes one correction or praise may cast.
const MAX_VOTES_PER_SIGNAL: usize = 3;

fn is_topic_word(w: &str) -> bool {
    w.len() >= 4
        && !crate::modules::dreaming::GENERIC_RULE_WORDS.contains(&w)
        && !PROMPT_FILLER_WORDS.contains(&w)
}

/// Is this prompt machine input (a sub-agent's task notification) rather than
/// the owner speaking? Its words arrive with the hook event.
fn is_machine_prompt(prompt_words: &[String]) -> bool {
    prompt_words.iter().any(|w| w == "task-notification")
}

/// Does a rule share two topic words (four letters or more, not filler) with
/// the prompt that corrected or praised the session? One shared word is
/// chance, and no words means no relevance.
fn touches_prompt(message: &str, prompt_words: &[String]) -> bool {
    let words: std::collections::HashSet<&str> = prompt_words.iter().map(String::as_str).collect();
    let shared: std::collections::HashSet<String> = message
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| is_topic_word(w) && words.contains(w.as_str()))
        .collect();
    shared.len() >= 2
}

fn vote_on_surfaced_intentions(
    store: &Store,
    session_id: Option<&str>,
    entrypoint: Option<&str>,
    rating: &str,
    source: &str,
    prompt_words: &[String],
) -> Result<usize> {
    use serde_json::json;

    let Some(session_id) = session_id.filter(|s| !s.is_empty()) else {
        return Ok(0);
    };
    if entrypoint.is_some_and(|ep| !crate::events::is_interactive_entrypoint(ep)) {
        return Ok(0);
    }
    if is_machine_prompt(prompt_words) {
        return Ok(0);
    }
    let fired: Vec<FiredRecord> = store
        .read_jsonl("intentions/fired.jsonl")
        .unwrap_or_default();
    let shown: Vec<&str> = {
        let mut v: Vec<&str> = fired
            .iter()
            .filter(|r| r.session_id == session_id)
            .map(|r| r.intention_id.as_str())
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    if shown.is_empty() {
        return Ok(0);
    }

    let registry: Vec<Intention> = store
        .read_jsonl("intentions/registry.jsonl")
        .unwrap_or_default();
    let intention_by_id: std::collections::HashMap<&str, &Intention> =
        registry.iter().map(|i| (i.id.as_str(), i)).collect();

    // Votes already cast by this session, so a repeat signal is a no-op.
    let already: std::collections::HashSet<(String, String)> = store
        .read_jsonl::<serde_json::Value>("dreams/insight-feedback.jsonl")
        .unwrap_or_default()
        .into_iter()
        .filter(|v| v.get("sid").and_then(|s| s.as_str()) == Some(session_id))
        .filter_map(|v| {
            Some((
                v.get("intention_id")?.as_str()?.to_string(),
                v.get("rating")?.as_str()?.to_string(),
            ))
        })
        .collect();

    let mut voted = 0usize;
    for intention_id in shown {
        if voted >= MAX_VOTES_PER_SIGNAL {
            break;
        }
        if already.contains(&(intention_id.to_string(), rating.to_string())) {
            continue;
        }
        let Some(intent) = intention_by_id.get(intention_id) else {
            continue;
        };
        // A correction about something else says nothing about this rule.
        if !touches_prompt(&intent.action.message, prompt_words) {
            continue;
        }
        let Some(assoc_id) = intent.action.source.strip_prefix("dream-wake:") else {
            continue;
        };
        let entry = json!({
            "insight_id": assoc_id,
            "rating": rating,
            "source": source,
            "ts": Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
            "intention_id": intention_id,
            "sid": session_id,
        });
        store.append_jsonl("dreams/insight-feedback.jsonl", &entry)?;
        voted += 1;
    }
    if voted > 0 {
        info!("feedback: {rating}-voted {voted} intention(s) shown to session {session_id}");
    }
    Ok(voted)
}

/// Compose the markdown briefing the hook echoes into Claude's context
/// at session start.
///
/// SessionStart carries no message text (only a timestamp), so we can
/// only surface context-free signal:
///   1. Broadcast intentions — `Trigger::Time` entries where the
///      `after` gate has passed and `keywords` is empty. Context-gated
///      intentions (Event/Context triggers) need the first user prompt
///      to match against and are deferred until we can hook
///      UserPromptSubmit.
///   2. Reasoning patterns from the latest introspection report —
///      recent strengths, weaknesses, and common assumptions.
///
/// Returns an empty string when nothing is worth surfacing. An empty
/// body is the correct no-op signal for the shell hook — it writes
/// nothing into Claude's context.
#[cfg(test)]
fn build_session_start_response(store: &Store, cwd: Option<&str>) -> (String, Vec<String>, bool) {
    build_session_start_response_for(store, cwd, None, true)
}

/// The session-start briefing. With `record`, the shown intentions are
/// counted as surfaced at once; the hook path passes false and records only
/// after delivery.

fn build_session_start_response_for(
    store: &Store,
    cwd: Option<&str>,
    session_id: Option<&str>,
    record: bool,
) -> (String, Vec<String>, bool) {
    let mut sections: Vec<String> = Vec::new();
    let mut surfaced_ids: Vec<String> = Vec::new();
    let mut has_introspection = false;

    // ── 0. D6 — per-project brief if cwd provided and brief exists ──
    if let Some(cwd_str) = cwd {
        // We don't have a Config here, so build the module without one —
        // generation needs config but read_for_cwd doesn't. Construct a
        // minimal stand-in: pass the same Store; the read path doesn't
        // touch config.
        let id = crate::modules::project_briefs::ProjectBriefsModule::encode_cwd(cwd_str);
        let path = store.path(&format!("dreams/project-briefs/{id}.md"));
        // A brief goes stale as the project moves; past two weeks it misleads.
        let fresh = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age <= std::time::Duration::from_secs(14 * 86_400));
        if fresh && let Ok(brief) = std::fs::read_to_string(&path) {
            let trimmed = brief.trim();
            if !trimmed.is_empty() {
                sections.push(format!("## Project brief\n\n{trimmed}"));
            }
        }
    }

    // ── 1. Broadcast intentions ─────────────────────────────
    if let Some((section, ids)) = broadcast_intentions_section_for(store, session_id, record) {
        sections.push(section);
        surfaced_ids = ids;
    }

    // ── 2. Introspection patterns ───────────────────────────
    if let Some(section) = introspection_patterns_section(store) {
        sections.push(section);
        has_introspection = true;
    }

    if sections.is_empty() {
        return (String::new(), Vec::new(), false);
    }

    let mut out = String::from("# i-dream briefing\n\n");
    out.push_str(&sections.join("\n\n"));
    out.push('\n');
    (out, surfaced_ids, has_introspection)
}

/// Surface active intentions from the registry into the session briefing.
///
/// Includes both broadcast-ready (Time triggers with no keywords) and
/// Context-trigger intentions. Context triggers are behavioral rules
/// derived from dream insights — they don't need keyword matching against
/// a specific message because they apply broadly to session behavior.
/// Surfacing them here closes the dream→session feedback loop.
///
/// Each surfaced intention gets its fire_count incremented and a
/// FiredRecord logged so we can track engagement.
/// Serializes the registry read-modify-write below. Each socket connection
/// runs on its own task, so simultaneous session starts used to race on
/// one shared tmp file and lose fire counts.
static REGISTRY_REWRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Count one surfacing of each id: bump its fire count in the registry and
/// log a fired record for the session. Caller holds `REGISTRY_REWRITE`.
fn persist_fires(
    store: &Store,
    registry: &mut [Intention],
    ids: &[String],
    session_id: Option<&str>,
    now: DateTime<Utc>,
) {
    for intent in registry.iter_mut() {
        if ids.contains(&intent.id) {
            intent.fire_count += 1;
            intent.last_fired = Some(now);
        }
    }
    let registry_path = store.path("intentions/registry.jsonl");
    let tmp_path = registry_path.with_extension("tmp");
    let lines: String = registry
        .iter()
        .filter_map(|i| serde_json::to_string(i).ok())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    if let Err(e) =
        std::fs::write(&tmp_path, &lines).and_then(|_| std::fs::rename(&tmp_path, &registry_path))
    {
        warn!("Failed to update intention fire counts: {e:#}");
    }
    for id in ids {
        let record = FiredRecord {
            intention_id: id.clone(),
            fired_at: now,
            session_id: session_id.unwrap_or_default().to_string(),
            was_relevant: None,
        };
        let _ = store.append_jsonl("intentions/fired.jsonl", &record);
    }
}

/// Record that `ids` reached a session's context. Called only after the
/// briefing was written, so a briefing the client gave up on spends no fire
/// and attracts no vote.
///
/// Claude Code sends SessionStart twice for one session, so a rule this
/// session already counted is skipped: one session spends one fire.
fn record_surfacings(store: &Store, ids: &[String], session_id: Option<&str>) {
    if ids.is_empty() {
        return;
    }
    let _guard = REGISTRY_REWRITE.lock().unwrap_or_else(|p| p.into_inner());
    let fresh: Vec<String> = match session_id.filter(|s| !s.is_empty()) {
        Some(sid) => {
            let seen: std::collections::HashSet<String> = store
                .read_jsonl::<FiredRecord>("intentions/fired.jsonl")
                .unwrap_or_default()
                .into_iter()
                .filter(|r| r.session_id == sid)
                .map(|r| r.intention_id)
                .collect();
            ids.iter().filter(|id| !seen.contains(*id)).cloned().collect()
        }
        None => ids.to_vec(),
    };
    if fresh.is_empty() {
        return;
    }
    let mut registry: Vec<Intention> = store
        .read_jsonl("intentions/registry.jsonl")
        .unwrap_or_default();
    persist_fires(store, &mut registry, &fresh, session_id, Utc::now());
}

/// The most rules one prompt may bring into context.
const MAX_RULES_PER_PROMPT: usize = 2;

/// A prompt word in the form rule keywords are stored in: a plural folded to
/// its singular, and nothing at all for a word that carries no topic.
fn topic_word(word: &str) -> Option<String> {
    let mut w = word.to_lowercase();
    if !is_topic_word(&w) {
        return None;
    }
    if w.len() > 4 && w.ends_with('s') && !w.ends_with("ss") {
        w.pop();
    }
    is_topic_word(&w).then_some(w)
}

/// How rules are matched to prompts, from the owner's config.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MatchSettings {
    /// The score a rule must reach to be shown (see `match_score`).
    threshold: f64,
    /// Hours before a rule shown in one session may appear in another.
    priming_hours: f64,
}

impl MatchSettings {
    fn from_config(config: &Config) -> Self {
        Self {
            threshold: config.modules.prospective.match_threshold,
            priming_hours: config.modules.intuition.priming_decay_hours,
        }
    }
}

#[cfg(test)]
impl Default for MatchSettings {
    /// Lenient, because a test registry of two or three rules makes every word
    /// look common. No priming window, so tests see per-session behaviour alone.
    fn default() -> Self {
        Self { threshold: 0.4, priming_hours: 0.0 }
    }
}

/// A word cut down to a rough root, so "merging", "merged" and "merge" count
/// as the same word. Only the common English endings are handled, and a root
/// must keep four letters, so short words pass through unchanged.
pub(crate) fn word_root(word: &str) -> String {
    const ENDINGS: [&str; 19] = [
        "ications", "ication", "ations", "ation", "ings", "ates", "ions", "ing", "ate", "ion",
        "ied", "ies", "ers", "ed", "er", "es", "e", "s", "y",
    ];
    ENDINGS
        .iter()
        .find_map(|ending| word.strip_suffix(ending).filter(|root| root.len() >= 4))
        .unwrap_or(word)
        .to_string()
}

/// The roots of a rule's keywords, without the words that carry no topic.
fn keyword_roots(keywords: &[String]) -> std::collections::HashSet<String> {
    keywords.iter().filter_map(|k| topic_root(k)).collect()
}

/// The root of a word that carries a topic, before and after the cut.
fn topic_root(word: &str) -> Option<String> {
    topic_word(word).map(|w| word_root(&w)).filter(|root| is_topic_word(root))
}

/// How strongly a prompt matches a rule, from 0 to 1.
///
/// Each shared word adds evidence, and a word few rules use adds more than one
/// most rules use. A long prompt shares words with almost anything by chance,
/// so each word counts for less once a prompt passes `FOCUSED_PROMPT_WORDS`.
/// This compares word forms, not meaning: an embedding model cannot answer
/// inside the hook's one-second limit when it is cold.
fn match_score<'a>(
    shared: impl Iterator<Item = &'a String>,
    rules_using: &std::collections::HashMap<String, usize>,
    rule_count: usize,
    prompt_topic_words: usize,
) -> f64 {
    let spread = rule_count.saturating_sub(1).max(1) as f64;
    let focus = (FOCUSED_PROMPT_WORDS / prompt_topic_words.max(1) as f64).min(1.0).sqrt();
    let unexplained: f64 = shared
        .map(|root| {
            let others = rules_using.get(root).copied().unwrap_or(1).saturating_sub(1) as f64;
            1.0 - (0.25 + 0.30 * (1.0 - others / spread)) * focus
        })
        .product();
    1.0 - unexplained
}

/// The prompt length, in topic words, up to which every word counts in full.
const FOCUSED_PROMPT_WORDS: f64 = 25.0;

/// The behavioural rules this prompt is about, for the hook to put into context.
///
/// A rule's keywords describe behaviour, so the owner's words are what can match
/// them. Two shared topic words are always needed, because one is chance, and
/// together they must reach the configured score. The rule must also be about the
/// kind of thing the prompt asks for (`asks`). A session sees a rule once, a
/// rule just shown elsewhere waits out the priming window, and the strongest
/// matches win the two places. Spending a fire is left to the caller, once the
/// text has been handed over.
fn rules_for_prompt(
    store: &Store,
    session_id: Option<&str>,
    prompt_words: &[String],
    asks: Option<&[String]>,
    settings: MatchSettings,
) -> (String, Vec<String>) {
    let said: std::collections::HashSet<String> =
        prompt_words.iter().filter_map(|w| topic_root(w)).collect();
    if said.len() < 2 {
        return (String::new(), vec![]);
    }
    let _guard = REGISTRY_REWRITE.lock().unwrap_or_else(|p| p.into_inner());
    let registry: Vec<Intention> = store
        .read_jsonl("intentions/registry.jsonl")
        .unwrap_or_default();
    let seen: std::collections::HashSet<String> = match session_id.filter(|s| !s.is_empty()) {
        Some(sid) => store
            .read_jsonl::<FiredRecord>("intentions/fired.jsonl")
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.session_id == sid)
            .map(|r| r.intention_id)
            .collect(),
        None => Default::default(),
    };
    let now = Utc::now();
    let standing = std::cell::LazyCell::new(crate::modules::dreaming::standing_rules);
    let priming_window = chrono::Duration::minutes((settings.priming_hours * 60.0) as i64);
    let candidates: Vec<(&Intention, std::collections::HashSet<String>, usize)> = registry
        .iter()
        .filter(|i| i.expires > now && i.fire_count < i.max_fires)
        .filter_map(|i| {
            let Trigger::Context { keywords, min_keyword_matches } = &i.trigger else {
                return None;
            };
            Some((i, keyword_roots(keywords), *min_keyword_matches))
        })
        .collect();
    let mut rules_using: std::collections::HashMap<String, usize> = Default::default();
    for root in candidates.iter().flat_map(|(_, roots, _)| roots) {
        *rules_using.entry(root.clone()).or_default() += 1;
    }
    let mut matched: Vec<(f64, &Intention)> = candidates
        .iter()
        .filter(|(i, _, _)| !seen.contains(&i.id))
        .filter(|(i, _, _)| asks.is_none_or(|asked| crate::asks::rule_answers(&i.action.message, asked)))
        .filter(|(i, _, _)| i.last_fired.is_none_or(|fired| now - fired >= priming_window))
        .filter_map(|(i, roots, min_matches)| {
            let shared: Vec<&String> = roots.intersection(&said).collect();
            let score = match_score(shared.iter().copied(), &rules_using, candidates.len(), said.len());
            (shared.len() >= (*min_matches).max(2) && score >= settings.threshold).then_some((score, *i))
        })
        .filter(|(_, i)| {
            !(i.action.source.starts_with("dream-wake:")
                && crate::modules::dreaming::restates_standing_rule(&i.action.message, &standing))
        })
        .collect();
    matched.sort_by(|(score_a, a), (score_b, b)| {
        let rank = |i: &Intention| match i.action.priority {
            Priority::High => 0,
            Priority::Medium => 1,
            Priority::Low => 2,
        };
        score_b.total_cmp(score_a).then_with(|| rank(a).cmp(&rank(b)))
    });
    matched.truncate(MAX_RULES_PER_PROMPT);
    let lines: Vec<String> = matched
        .iter()
        .map(|(_, i)| format!("[i-dream rule] {} {}", i.action.message, crate::firings::intention_tag(&i.id)))
        .collect();
    let ids = matched.iter().map(|(_, i)| i.id.clone()).collect();
    (lines.join("\n"), ids)
}

fn broadcast_intentions_section_for(
    store: &Store,
    session_id: Option<&str>,
    record: bool,
) -> Option<(String, Vec<String>)> {
    let _guard = REGISTRY_REWRITE.lock().unwrap_or_else(|p| p.into_inner());
    let mut registry: Vec<Intention> = store
        .read_jsonl("intentions/registry.jsonl")
        .unwrap_or_default();
    if registry.is_empty() {
        return None;
    }

    let now = Utc::now();
    let standing = std::cell::LazyCell::new(crate::modules::dreaming::standing_rules);
    let surfaced_ids: Vec<String> = registry
        .iter()
        .filter(|intent| intent.expires > now)
        // A rule Claude already loads from its standing rules is not worth a fire.
        .filter(|intent| {
            !(intent.action.source.starts_with("dream-wake:")
                && crate::modules::dreaming::restates_standing_rule(&intent.action.message, &standing))
        })
        .filter(|intent| intent.fire_count < intent.max_fires)
        .filter(|intent| match &intent.trigger {
            // Broadcast Time triggers (original behavior)
            Trigger::Time { after, keywords } => *after <= now && keywords.is_empty(),
            // Behavioural rules arrive with the prompt they are about, where
            // the briefing's size cap cannot drop them.
            Trigger::Context { .. } => false,
            // Event triggers need keyword matching — skip at session start
            Trigger::Event { .. } => false,
        })
        .map(|i| i.id.clone())
        .collect();

    if surfaced_ids.is_empty() {
        return None;
    }

    if record {
        persist_fires(store, &mut registry, &surfaced_ids, session_id, now);
    }

    // Build the output section, sorted by priority.
    let mut to_surface: Vec<&Intention> = registry
        .iter()
        .filter(|i| surfaced_ids.contains(&i.id))
        .collect();
    to_surface.sort_by_key(|i| match i.action.priority {
        Priority::High => 0,
        Priority::Medium => 1,
        Priority::Low => 2,
    });

    let mut s = format!(
        "## Behavioral rules ({})\nWhen a rule changes what you do, cite its tag (e.g. {}) in your reply.",
        to_surface.len(),
        crate::firings::intention_tag("0a1b2c3d")
    );
    for intent in to_surface {
        let tag = match intent.action.priority {
            Priority::High => "high",
            Priority::Medium => "medium",
            Priority::Low => "low",
        };
        s.push_str(&format!(
            "\n- [{tag}] {} {}",
            intent.action.message,
            crate::firings::intention_tag(&intent.id)
        ));
    }
    Some((s, surfaced_ids))
}

/// Surface strengths/weaknesses/assumptions from the latest
/// introspection report, if one exists.
fn introspection_patterns_section(store: &Store) -> Option<String> {
    if !store.exists("introspection/patterns.json") {
        return None;
    }
    let patterns: ReasoningPatterns = store.read_json("introspection/patterns.json").ok()?;

    let strengths = patterns.strength_patterns.join(", ");
    let weaknesses = patterns.weakness_patterns.join(", ");
    let assumptions = patterns.common_assumptions.join(", ");

    // If every field is empty there's nothing worth surfacing.
    if strengths.is_empty() && weaknesses.is_empty() && assumptions.is_empty() {
        return None;
    }

    let mut s = String::from("## Self-awareness");
    if !strengths.is_empty() {
        s.push_str(&format!("\nRecent strengths: {strengths}"));
    }
    if !weaknesses.is_empty() {
        s.push_str(&format!("\nWatch for: {weaknesses}"));
    }
    if !assumptions.is_empty() {
        s.push_str(&format!("\nCommon assumptions: {assumptions}"));
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::introspection::Trend;
    use crate::modules::prospective::Action;
    use tempfile::TempDir;
    use tokio::io::AsyncReadExt;

    // ── Engine-driven cadence dispatch (Wave 1 item 6) ────────

    #[test]
    fn session_start_gates_on_the_shared_classifier() {
        use crate::transcript::{TranscriptKind as K, classify_fields};
        assert_ne!(classify_fields(None, Some("/private/tmp")), K::Interactive);
        assert_ne!(classify_fields(None, Some("/private/var/folders/t8/x/T/seat-review/ws")), K::Interactive);
        assert_ne!(classify_fields(None, Some("/Users/me/Code/x/.claude/worktrees/agent-a1")), K::Interactive);
        assert_ne!(classify_fields(Some("cli"), Some("/private/tmp/claude-501/x/scratchpad/wt")), K::Interactive);
        assert_eq!(classify_fields(Some("cli"), Some("/Users/me/Code/x/.claude/worktrees/feat")), K::Interactive);
        assert_eq!(classify_fields(None, Some("/Users/me/tmpfiles")), K::Interactive);
    }

    #[test]
    fn cadence_words_parse() {
        assert_eq!(parse_cadence("daily"), Some(chrono::Duration::days(1)));
        assert_eq!(parse_cadence("weekly"), Some(chrono::Duration::weeks(1)));
        assert_eq!(
            parse_cadence("every-2-days"),
            Some(chrono::Duration::days(2))
        );
        assert_eq!(
            parse_cadence("Every-12-Hours"),
            Some(chrono::Duration::hours(12))
        );
        assert_eq!(parse_cadence("manifest"), None);
        assert_eq!(parse_cadence(""), None);
    }

    /// Build a throwaway external domain whose consolidate script appends a
    /// line to `ran.log`, exiting with `exit_code`.
    fn test_external_domain(root: &Path, exit_code: i32) -> crate::modules::external_domain::ExternalDomain {
        use std::os::unix::fs::PermissionsExt;
        let script = root.join("consolidate.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho ran >> {}\nexit {exit_code}\n",
                root.join("ran.log").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(root.join("events.jsonl"), "").unwrap();
        let manifest_path = root.join("dom.toml");
        std::fs::write(
            &manifest_path,
            format!(
                r#"
[domain]
name = "testdom"
version = "0"
description = "cadence-dispatch test domain"
root = "{root}"

[event_stream]
path = "{root}/events.jsonl"
format = "jsonl"
id_field = "id"
ts_field = "ts"

[consolidation]
enabled = true
type = "external_script"
script = "{root}/consolidate.sh"
cadence = "daily"
timeout = "10s"
"#,
                root = root.display()
            ),
        )
        .unwrap();
        let m = crate::modules::external_domain::load_manifest(&manifest_path).unwrap();
        crate::modules::external_domain::ExternalDomain::from_manifest(m).unwrap()
    }

    #[test]
    fn dispatch_runs_due_domain_then_waits_out_its_cadence() {
        let dir = TempDir::new().unwrap();
        let ed = test_external_domain(dir.path(), 0);
        let registry = DomainRegistry::from_domains(vec![Box::new(ed)]);
        let mut state = DomainCadenceState::default();
        let t0 = Utc::now();

        // No prior stamp → due → runs.
        assert_eq!(dispatch_due_consolidations(&registry, &mut state, t0), (1, 0));
        // Immediately again → inside the daily cadence → skipped.
        assert_eq!(dispatch_due_consolidations(&registry, &mut state, t0), (0, 0));
        // A day and change later → due again.
        let t1 = t0 + chrono::Duration::hours(25);
        assert_eq!(dispatch_due_consolidations(&registry, &mut state, t1), (1, 0));
        let runs = std::fs::read_to_string(dir.path().join("ran.log")).unwrap();
        assert_eq!(runs.lines().count(), 2);
    }

    #[test]
    fn dispatch_failure_leaves_stamp_unset_for_retry() {
        let dir = TempDir::new().unwrap();
        let ed = test_external_domain(dir.path(), 1);
        let registry = DomainRegistry::from_domains(vec![Box::new(ed)]);
        let mut state = DomainCadenceState::default();
        assert_eq!(
            dispatch_due_consolidations(&registry, &mut state, Utc::now()),
            (0, 1)
        );
        assert!(
            state.last_run.is_empty(),
            "failed run must not advance the stamp"
        );
    }

    // Live one-shot: boot the REAL registry and run pinned's consolidation —
    // the docs/24 item-6 validation target (pins finally decay, active.md
    // regenerates). Ignored by default: it touches live pin data, with the
    // same effects as one daemon dispatch.
    // Run: cargo test dispatch_pinned_consolidation_live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn dispatch_pinned_consolidation_live() {
        let home = PathBuf::from(std::env::var("HOME").unwrap());
        let config = Config::default();
        let store = Store::new(home.join(".claude/subconscious")).unwrap();
        let registry = DomainRegistry::boot(&config, &store);
        let pinned = registry
            .get("pinned")
            .expect("pinned domain must be discovered from its inline manifest");
        let report = pinned.consolidate().expect("pinned consolidation runs");
        println!(
            "pinned consolidated: events={}, runtime={}ms, note={:?}",
            report.events_processed, report.runtime_ms, report.note
        );
        let decay = home.join(".claude/pinned/_decay-state.json");
        let age = std::fs::metadata(&decay)
            .and_then(|m| m.modified())
            .map(|t| {
                std::time::SystemTime::now()
                    .duration_since(t)
                    .unwrap_or_default()
            })
            .expect("decay state exists");
        assert!(
            age.as_secs() < 300,
            "decay state should be freshly rewritten, is {}s old",
            age.as_secs()
        );
    }

    #[test]
    fn dispatch_skips_native_domains() {
        struct Stub;
        impl crate::modules::Module for Stub {
            fn should_run(&self) -> Result<bool> {
                Ok(false)
            }
            fn run(
                &self,
                _client: &ClaudeClient,
                _budget_tokens: u64,
            ) -> impl std::future::Future<Output = Result<u64>> + Send {
                async { Ok(0) }
            }
        }
        let registry = DomainRegistry::from_domains(vec![Box::new(
            crate::modules::NativeAdapter::new("native-stub", Stub),
        )]);
        let mut state = DomainCadenceState::default();
        assert_eq!(
            dispatch_due_consolidations(&registry, &mut state, Utc::now()),
            (0, 0)
        );
        assert!(state.last_run.is_empty());
    }

    // ── Socket listener end-to-end ────────────────────────────
    // This is the only test in the project that actually spins up
    // a real Unix socket. It verifies the full round-trip of the
    // hook-script protocol:
    //   client writes a JSON line → daemon parses → event lands
    //   in logs/events.jsonl with a daemon-side timestamp.
    //
    // If this breaks, hook-to-daemon communication is dead even
    // though the event schema tests still pass.

    #[tokio::test]
    async fn handle_hook_connection_persists_event_to_jsonl() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        // Bind a throwaway socket inside the tempdir
        let socket_path = dir.path().join("test.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();

        // Client task: connect and write a real session_start payload.
        // We read the response to EOF as the sync point — explicit
        // shutdown() races with the server's close on macOS.
        let client_path = socket_path.clone();
        let client = tokio::spawn(async move {
            let mut stream = UnixStream::connect(&client_path).await.unwrap();
            let payload = r#"{"event":"session_start","ts":42}"#;
            stream.write_all(payload.as_bytes()).await.unwrap();
            stream.write_all(b"\n").await.unwrap();
            let mut buf = Vec::new();
            let _ = stream.read_to_end(&mut buf).await;
        });

        // Server side: accept + handle
        let (stream, _) = listener.accept().await.unwrap();
        handle_hook_connection(stream, &store, MatchSettings::default()).await.unwrap();
        client.await.unwrap();

        // Verify persistence
        let records: Vec<HookEventRecord> = store.read_jsonl(EVENTS_LOG).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(
            records[0].event,
            HookEvent::SessionStart { ts: 42, cwd: None, session_id: None, entrypoint: None }
        );
    }

    #[tokio::test]
    async fn handle_hook_connection_rejects_malformed_payload() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let socket_path = dir.path().join("bad.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();

        let client_path = socket_path.clone();
        let client = tokio::spawn(async move {
            let mut stream = UnixStream::connect(&client_path).await.unwrap();
            // Not valid JSON for any HookEvent variant
            stream.write_all(b"not json\n").await.unwrap();
            let mut buf = Vec::new();
            let _ = stream.read_to_end(&mut buf).await;
        });

        let (stream, _) = listener.accept().await.unwrap();
        let result = handle_hook_connection(stream, &store, MatchSettings::default()).await;
        client.await.unwrap();

        assert!(result.is_err(), "Bad payload should produce an error");
        // And nothing should have been written
        assert_eq!(store.count_jsonl(EVENTS_LOG).unwrap(), 0);
    }

    #[tokio::test]
    async fn handle_hook_connection_handles_multiple_events_in_sequence() {
        // The listener calls handle_hook_connection once per accept.
        // This test verifies that multiple sequential events all land
        // in order — the order guarantee is what lets the metacog
        // module correlate tool_use events with their session bounds.
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let socket_path = dir.path().join("seq.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();

        let payloads = [
            r#"{"event":"session_start","ts":100}"#,
            r#"{"event":"tool_use","tool":"Read","ts":101}"#,
            r#"{"event":"tool_use","tool":"Edit","ts":102}"#,
            r#"{"event":"session_end","ts":103}"#,
        ];

        for payload in payloads {
            let client_path = socket_path.clone();
            let payload_owned = payload.to_string();
            let client = tokio::spawn(async move {
                let mut stream = UnixStream::connect(&client_path).await.unwrap();
                stream.write_all(payload_owned.as_bytes()).await.unwrap();
                stream.write_all(b"\n").await.unwrap();
                let mut buf = Vec::new();
                let _ = stream.read_to_end(&mut buf).await;
            });
            let (stream, _) = listener.accept().await.unwrap();
            handle_hook_connection(stream, &store, MatchSettings::default()).await.unwrap();
            client.await.unwrap();
        }

        let records: Vec<HookEventRecord> = store.read_jsonl(EVENTS_LOG).unwrap();
        assert_eq!(records.len(), 4);
        assert_eq!(
            records[0].event,
            HookEvent::SessionStart { ts: 100, cwd: None, session_id: None, entrypoint: None }
        );
        assert_eq!(
            records[1].event,
            HookEvent::ToolUse {
                tool: "Read".into(),
                ts: 101
            }
        );
        assert_eq!(
            records[2].event,
            HookEvent::ToolUse {
                tool: "Edit".into(),
                ts: 102
            }
        );
        assert_eq!(records[3].event, HookEvent::SessionEnd { ts: 103 });

        // Task #6: the two tool_use events should ALSO have been sampled
        // to metacog/activity.jsonl as real-time heartbeat records. The
        // session_start/session_end events must NOT appear there.
        let activity: Vec<ToolActivitySample> = store.read_jsonl(METACOG_ACTIVITY_LOG).unwrap();
        assert_eq!(
            activity.len(),
            2,
            "Only the two tool_use events should land in the activity log"
        );
        assert_eq!(activity[0].tool, "Read");
        assert_eq!(activity[0].hook_ts, 101);
        assert_eq!(activity[1].tool, "Edit");
        assert_eq!(activity[1].hook_ts, 102);
    }

    // ── PostToolUse → metacog activity sampling (Task #6) ─────
    // Every tool_use event from the shell hook must land in
    // metacog/activity.jsonl as a lightweight heartbeat sample.
    // This is the realtime counterpart to the deep post-session
    // sampling that happens during consolidation. If this breaks,
    // metacog loses its per-tool heartbeat signal and the daemon
    // has no way to prioritize which sessions to deep-sample.

    #[tokio::test]
    async fn tool_use_writes_metacog_activity_sample() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let socket_path = dir.path().join("tool.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();

        let client_path = socket_path.clone();
        let client = tokio::spawn(async move {
            let mut stream = UnixStream::connect(&client_path).await.unwrap();
            let payload = r#"{"event":"tool_use","tool":"Grep","ts":777}"#;
            stream.write_all(payload.as_bytes()).await.unwrap();
            stream.write_all(b"\n").await.unwrap();
            let mut buf = Vec::new();
            let _ = stream.read_to_end(&mut buf).await;
        });

        let (stream, _) = listener.accept().await.unwrap();
        let before = Utc::now();
        handle_hook_connection(stream, &store, MatchSettings::default()).await.unwrap();
        let after = Utc::now();
        client.await.unwrap();

        let samples: Vec<ToolActivitySample> = store.read_jsonl(METACOG_ACTIVITY_LOG).unwrap();
        assert_eq!(samples.len(), 1, "tool_use must produce exactly one sample");
        assert_eq!(samples[0].tool, "Grep");
        assert_eq!(samples[0].hook_ts, 777);
        assert!(
            samples[0].received_at >= before && samples[0].received_at <= after,
            "received_at must be set to the daemon-side receive time"
        );
    }

    #[tokio::test]
    async fn session_start_does_not_write_activity_sample() {
        // Only tool_use events produce activity samples. SessionStart
        // and SessionEnd must not pollute the activity log — they're
        // not tool heartbeats.
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let socket_path = dir.path().join("start.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();

        let client_path = socket_path.clone();
        let client = tokio::spawn(async move {
            let mut stream = UnixStream::connect(&client_path).await.unwrap();
            stream
                .write_all(b"{\"event\":\"session_start\",\"ts\":1}\n")
                .await
                .unwrap();
            let mut buf = Vec::new();
            let _ = stream.read_to_end(&mut buf).await;
        });

        let (stream, _) = listener.accept().await.unwrap();
        handle_hook_connection(stream, &store, MatchSettings::default()).await.unwrap();
        client.await.unwrap();

        // The events log should have the session_start event…
        assert_eq!(store.count_jsonl(EVENTS_LOG).unwrap(), 1);
        // …but the activity log should be empty / nonexistent.
        assert_eq!(store.count_jsonl(METACOG_ACTIVITY_LOG).unwrap(), 0);
    }

    #[test]
    fn bind_socket_removes_stale_file() {
        let dir = TempDir::new().unwrap();
        let socket_path = dir.path().join("stale.sock");
        // Simulate a stale socket file from a crashed previous run
        std::fs::write(&socket_path, "").unwrap();
        assert!(socket_path.exists());

        bind_socket(&socket_path).unwrap();
        assert!(!socket_path.exists(), "Stale file should be removed");
    }

    #[test]
    fn bind_socket_creates_parent_dir() {
        let dir = TempDir::new().unwrap();
        let socket_path = dir.path().join("nested/subdir/new.sock");
        assert!(!socket_path.parent().unwrap().exists());

        bind_socket(&socket_path).unwrap();
        assert!(socket_path.parent().unwrap().exists());
    }

    // ── SessionStart briefing composer ────────────────────────
    // build_session_start_response is what the hook script echoes
    // into Claude's context at session start. It has to:
    //   1. Return empty when there's nothing worth saying
    //   2. Surface time-unlocked broadcast intentions only
    //   3. Ignore keyword-gated intentions (they need a prompt to
    //      match against — SessionStart has no text)
    //   4. Surface introspection strengths/weaknesses when present
    //
    // These tests lock the minimum-signal contract: we don't want
    // the daemon injecting noise into every new session.

    fn mk_store() -> (TempDir, Store) {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();
        (dir, store)
    }

    fn broadcast_intention(
        id: &str,
        message: &str,
        priority: Priority,
        after_offset: chrono::Duration,
    ) -> Intention {
        Intention {
            id: id.into(),
            trigger: Trigger::Time {
                after: Utc::now() + after_offset,
                keywords: vec![],
            },
            action: Action {
                message: message.into(),
                priority,
                source: "test".into(),
            },
            created: Utc::now() - chrono::Duration::days(1),
            expires: Utc::now() + chrono::Duration::days(7),
            fire_count: 0,
            max_fires: 5,
            last_fired: None,
        }
    }

    #[test]
    fn session_start_response_empty_when_no_data() {
        let (_dir, store) = mk_store();
        let (out, _, _) = build_session_start_response(&store, None);
        assert!(
            out.is_empty(),
            "Empty store should yield empty response, got: {out:?}"
        );
    }

    #[test]
    fn session_start_response_surfaces_broadcast_intention() {
        let (_dir, store) = mk_store();
        // after = 1 hour ago, keywords empty → broadcastable
        let intention = broadcast_intention(
            "b-1",
            "Update CHANGELOG for v0.5.0",
            Priority::High,
            chrono::Duration::hours(-1),
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(out.contains("# i-dream briefing"), "missing header: {out}");
        assert!(
            out.contains("## Behavioral rules (1)"),
            "missing section: {out}"
        );
        assert!(out.contains("[high]"), "missing priority tag: {out}");
        assert!(
            out.contains("Update CHANGELOG for v0.5.0"),
            "missing message: {out}"
        );
    }

    #[test]
    fn session_start_response_skips_future_gated_intention() {
        let (_dir, store) = mk_store();
        // after is 1 hour in the future → NOT broadcastable yet
        let intention = broadcast_intention(
            "future-1",
            "Scheduled reminder",
            Priority::Medium,
            chrono::Duration::hours(1),
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(
            out.is_empty(),
            "Future-gated time intentions should not fire at session start: {out:?}"
        );
    }

    #[test]
    fn session_start_response_skips_keyword_gated_triggers() {
        let (_dir, store) = mk_store();
        // Event trigger with keywords — can't match SessionStart (no text)
        let event_intention = Intention {
            id: "evt-1".into(),
            trigger: Trigger::Event {
                condition: "kw".into(),
                keywords: vec!["deploy".into()],
                file_patterns: vec![],
            },
            action: Action {
                message: "Check deploy config".into(),
                priority: Priority::High,
                source: "test".into(),
            },
            created: Utc::now(),
            expires: Utc::now() + chrono::Duration::days(7),
            fire_count: 0,
            max_fires: 3,
            last_fired: None,
        };
        store
            .append_jsonl("intentions/registry.jsonl", &event_intention)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(
            out.is_empty(),
            "Keyword-gated intentions need a prompt to match — must not surface at session start: {out:?}"
        );
    }

    #[test]
    fn session_start_response_sorts_intentions_by_priority() {
        let (_dir, store) = mk_store();
        // Insert in low → high → medium order; expected order in
        // output is high, medium, low.
        let ago = chrono::Duration::hours(-1);
        store
            .append_jsonl(
                "intentions/registry.jsonl",
                &broadcast_intention("low-1", "Low thing", Priority::Low, ago),
            )
            .unwrap();
        store
            .append_jsonl(
                "intentions/registry.jsonl",
                &broadcast_intention("high-1", "High thing", Priority::High, ago),
            )
            .unwrap();
        store
            .append_jsonl(
                "intentions/registry.jsonl",
                &broadcast_intention("med-1", "Medium thing", Priority::Medium, ago),
            )
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        let high_pos = out.find("High thing").expect("high missing");
        let med_pos = out.find("Medium thing").expect("medium missing");
        let low_pos = out.find("Low thing").expect("low missing");
        assert!(high_pos < med_pos, "High should precede Medium");
        assert!(med_pos < low_pos, "Medium should precede Low");
    }

    #[test]
    fn session_start_response_skips_expired_and_maxed_intentions() {
        let (_dir, store) = mk_store();
        // Expired
        let mut expired = broadcast_intention(
            "exp-1",
            "Expired broadcast",
            Priority::High,
            chrono::Duration::hours(-1),
        );
        expired.expires = Utc::now() - chrono::Duration::days(1);
        store
            .append_jsonl("intentions/registry.jsonl", &expired)
            .unwrap();

        // Max-fired
        let mut maxed = broadcast_intention(
            "max-1",
            "Already fired out",
            Priority::High,
            chrono::Duration::hours(-1),
        );
        maxed.fire_count = 5;
        maxed.max_fires = 5;
        store
            .append_jsonl("intentions/registry.jsonl", &maxed)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(
            out.is_empty(),
            "Expired and maxed intentions must not surface: {out:?}"
        );
    }

    #[test]
    fn session_start_response_surfaces_introspection_patterns() {
        let (_dir, store) = mk_store();
        let patterns = ReasoningPatterns {
            last_updated: Utc::now(),
            average_depth: 4.0,
            average_breadth: 2.5,
            fixation_rate: 0.1,
            assumption_rate: 0.2,
            overconfidence_rate: 0.15,
            common_assumptions: vec!["file exists".into(), "API is stable".into()],
            strength_patterns: vec!["methodical search".into()],
            weakness_patterns: vec!["premature optimization".into()],
            trend: Trend {
                calibration_improving: true,
                depth_trend: "stable".into(),
                breadth_trend: "stable".into(),
            },
        };
        store
            .write_json("introspection/patterns.json", &patterns)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(out.contains("## Self-awareness"), "missing section: {out}");
        assert!(out.contains("methodical search"), "missing strength: {out}");
        assert!(
            out.contains("premature optimization"),
            "missing weakness: {out}"
        );
        assert!(out.contains("file exists"), "missing assumption: {out}");
    }

    #[test]
    fn session_start_response_combines_all_sections() {
        let (_dir, store) = mk_store();
        // One broadcast intention + a patterns file
        let intention = broadcast_intention(
            "combo-1",
            "Weekly review",
            Priority::Medium,
            chrono::Duration::hours(-1),
        );
        store
            .append_jsonl("intentions/registry.jsonl", &intention)
            .unwrap();

        let patterns = ReasoningPatterns {
            last_updated: Utc::now(),
            average_depth: 3.0,
            average_breadth: 2.0,
            fixation_rate: 0.0,
            assumption_rate: 0.0,
            overconfidence_rate: 0.0,
            common_assumptions: vec![],
            strength_patterns: vec!["incremental verification".into()],
            weakness_patterns: vec![],
            trend: Trend {
                calibration_improving: true,
                depth_trend: "stable".into(),
                breadth_trend: "stable".into(),
            },
        };
        store
            .write_json("introspection/patterns.json", &patterns)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(
            out.contains("## Behavioral rules"),
            "missing behavioral rules: {out}"
        );
        assert!(
            out.contains("## Self-awareness"),
            "missing self-awareness: {out}"
        );
        assert!(out.contains("Weekly review"));
        assert!(out.contains("incremental verification"));
    }

    fn votes(store: &Store) -> Vec<serde_json::Value> {
        store
            .read_jsonl("dreams/insight-feedback.jsonl")
            .unwrap_or_default()
    }

    #[test]
    fn a_session_spends_one_fire_per_rule_however_many_starts_arrive() {
        let (_dir, store) = mk_store();
        let rule = broadcast_intention("dw-1", "Rule", Priority::High, chrono::Duration::hours(-1));
        store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        let ids = vec!["dw-1".to_string()];
        record_surfacings(&store, &ids, Some("sess-A"));
        record_surfacings(&store, &ids, Some("sess-A"));
        let reg: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        assert_eq!(reg[0].fire_count, 1, "Claude Code sends SessionStart twice per session");
        record_surfacings(&store, &ids, Some("sess-B"));
        let reg: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        assert_eq!(reg[0].fire_count, 2);
    }

    #[test]
    fn a_correction_votes_only_on_rules_its_words_touch() {
        let (_dir, store) = mk_store();
        for (i, msg) in ["Read the file before claiming what it holds", "Put a word after a file path, never a period"]
            .iter()
            .enumerate()
        {
            let mut rule = broadcast_intention(&format!("dw-{i}"), msg, Priority::High, chrono::Duration::hours(-1));
            rule.action.source = format!("dream-wake:assoc-{i}");
            store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        }
        build_session_start_response_for(&store, None, Some("sess-A"), true);
        let words: Vec<String> = ["slack", "titles", "block", "claiming", "holds"].iter().map(|s| s.to_string()).collect();
        let n = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &words).unwrap();
        assert_eq!(n, 1, "only the rule about claiming what a file holds");
        assert_eq!(votes(&store)[0]["intention_id"], "dw-0");
        let none = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "up", "auto-positive", &[]).unwrap();
        assert_eq!(none, 0, "no words, no relevance, no vote");
    }

    #[test]
    fn a_wake_rule_that_restates_a_standing_rule_is_not_shown_at_session_start() {
        let (_dir, store) = mk_store();
        for (i, msg) in ["Read the file before claiming what it holds", "Put a word after a file path, never a period"]
            .iter()
            .enumerate()
        {
            let mut rule = broadcast_intention(&format!("dw-{i}"), msg, Priority::High, chrono::Duration::hours(-1));
            rule.action.source = format!("dream-wake:assoc-{i}");
            store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        }
        crate::modules::dreaming::TEST_STANDING_RULES
            .with(|r| *r.borrow_mut() = vec!["Read the file before claiming what it holds".to_string()]);
        let (_, shown, _) = build_session_start_response_for(&store, None, Some("sess-A"), true);
        assert_eq!(shown, vec!["dw-1".to_string()], "the restated rule is held back, the other is shown");
    }

    #[tokio::test(start_paused = true)]
    async fn the_idle_check_comes_due_while_the_retry_clock_keeps_firing() {
        let check = Duration::from_secs(15 * 60);
        let mut timers = LoopTimers::new(check);
        let start = tokio::time::Instant::now();
        let (mut idle_at, mut retries) = (vec![], 0);
        while start.elapsed() < Duration::from_secs(31 * 60) {
            match timers.next().await {
                Tick::IdleCheck => idle_at.push(start.elapsed()),
                Tick::ExtractorRetry => retries += 1,
                Tick::Retention => {}
            }
        }
        assert_eq!(idle_at, vec![check, check * 2], "one idle check per interval, none at startup");
        assert!(retries >= 6, "the retry clock still fires every 5 minutes: {retries}");
    }

    /// Registers `n` wake rules with the given message and shows them to sess-A.
    fn show_rules(store: &Store, n: usize, msg: &str) {
        for i in 0..n {
            let mut rule = broadcast_intention(&format!("dw-{i}"), msg, Priority::High, chrono::Duration::hours(-1));
            rule.action.source = format!("dream-wake:assoc-{i}");
            store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        }
        build_session_start_response_for(store, None, Some("sess-A"), true);
    }

    fn words(w: &[&str]) -> Vec<String> {
        w.iter().map(|s| s.to_string()).collect()
    }

    fn add_context_rule(store: &Store, id: &str, msg: &str, keywords: &[&str]) {
        let mut rule = broadcast_intention(id, msg, Priority::High, chrono::Duration::hours(-1));
        rule.trigger = Trigger::Context {
            keywords: keywords.iter().map(|s| s.to_string()).collect(),
            min_keyword_matches: 2,
        };
        store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
    }

    /// The matcher with its default settings: no priming window, so these
    /// tests see per-session behaviour alone.
    fn rules_for_prompt(store: &Store, sid: Option<&str>, said: &[String]) -> (String, Vec<String>) {
        super::rules_for_prompt(store, sid, said, None, MatchSettings::default())
    }

    #[test]
    fn word_forms_of_a_keyword_count_as_the_same_word() {
        for (a, b) in [("merging", "merge"), ("dashes", "dashe"), ("merged", "merge"), ("reconciling", "reconcile")] {
            assert_eq!(word_root(a), word_root(b), "{a} / {b}");
        }
        assert_ne!(word_root("gate"), word_root("gather"));
    }

    #[test]
    fn a_rare_shared_word_scores_above_a_common_one() {
        let using: std::collections::HashMap<String, usize> =
            [("rare".to_string(), 1), ("common".to_string(), 9)].into_iter().collect();
        let (rare, common) = ("rare".to_string(), "common".to_string());
        let two_rare = match_score([&rare, &rare].into_iter(), &using, 10, 5);
        let two_common = match_score([&common, &common].into_iter(), &using, 10, 5);
        assert!(two_rare > two_common, "{two_rare} vs {two_common}");
        assert!((0.79..0.81).contains(&two_rare), "{two_rare}");
        assert_eq!(match_score(std::iter::empty(), &using, 10, 5), 0.0);
    }

    #[test]
    fn the_same_words_count_for_less_in_a_long_prompt() {
        let using: std::collections::HashMap<String, usize> = [("rare".to_string(), 1)].into_iter().collect();
        let rare = "rare".to_string();
        let focused = match_score([&rare, &rare].into_iter(), &using, 10, 10);
        let pasted = match_score([&rare, &rare].into_iter(), &using, 10, 250);
        assert!(focused > 0.7 && pasted < 0.5, "{focused} vs {pasted}");
    }

    #[test]
    fn a_different_form_of_the_words_still_matches() {
        let (_dir, store) = mk_store();
        add_context_rule(&store, "dw-1", "Reconcile before merging", &["merge", "reconcile"]);
        let (_, ids) = rules_for_prompt(&store, Some("sess-A"), &words(&["merging", "reconciling"]));
        assert_eq!(ids, vec!["dw-1".to_string()]);
    }

    #[test]
    fn a_high_threshold_keeps_a_weak_match_out() {
        let (_dir, store) = mk_store();
        add_context_rule(&store, "dw-1", "Reconcile ledger exports", &["ledger", "export"]);
        let strict = MatchSettings { threshold: 0.99, priming_hours: 0.0 };
        let (_, ids) = super::rules_for_prompt(&store, Some("sess-A"), &words(&["ledger", "exports"]), None, strict);
        assert!(ids.is_empty(), "{ids:?}");
    }

    #[test]
    fn a_rule_just_shown_waits_out_the_priming_window_in_other_sessions() {
        let (_dir, store) = mk_store();
        add_context_rule(&store, "dw-1", "Reconcile ledger exports", &["ledger", "export"]);
        let said = words(&["ledger", "exports"]);
        let primed = MatchSettings { priming_hours: 4.0, ..MatchSettings::default() };
        let (_, first) = super::rules_for_prompt(&store, Some("sess-A"), &said, None, primed);
        assert_eq!(first.len(), 1);
        record_surfacings(&store, &first, Some("sess-A"));
        let (_, other) = super::rules_for_prompt(&store, Some("sess-B"), &said, None, primed);
        assert!(other.is_empty(), "inside the window: {other:?}");

        let mut reg: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        reg[0].last_fired = Some(Utc::now() - chrono::Duration::hours(5));
        std::fs::write(
            store.path("intentions/registry.jsonl"),
            format!("{}\n", serde_json::to_string(&reg[0]).unwrap()),
        )
        .unwrap();
        let (_, later) = super::rules_for_prompt(&store, Some("sess-C"), &said, None, primed);
        assert_eq!(later.len(), 1, "after the window it may return");
    }

    #[test]
    fn behavioural_rules_are_not_spent_on_the_session_briefing() {
        let (_dir, store) = mk_store();
        add_context_rule(&store, "dw-1", "Run the migration dry-run first", &["migration", "dry-run"]);
        let (out, shown, _) = build_session_start_response_for(&store, Some("/Users/me/Code/migration-dry-run"), Some("sess-A"), true);
        assert!(shown.is_empty(), "the briefing's cap drops rules, so none may fire: {out}");
    }

    #[test]
    fn a_prompt_gets_only_the_rules_it_is_about() {
        let (_dir, store) = mk_store();
        add_context_rule(&store, "dw-hit", "Run the migration dry-run first", &["migration", "dry-run"]);
        add_context_rule(&store, "dw-miss", "Name the slack channel in full", &["slack", "channel"]);
        // The live case: "alway" and "user" were stored as keywords, and neither
        // may match the owner saying "always" or "users".
        add_context_rule(&store, "dw-generic", "Distinguish user deferred work", &["alway", "user"]);

        let (text, ids) = rules_for_prompt(&store, Some("sess-A"), &words(&["migrations", "dry-run", "please"]));
        assert_eq!(ids, vec!["dw-hit".to_string()], "{text}");
        assert!(text.contains("Run the migration dry-run first"), "{text}");

        let (_, ids) = rules_for_prompt(&store, Some("sess-A"), &words(&["migration", "please"]));
        assert!(ids.is_empty(), "one topic word is chance: {ids:?}");
        let (_, ids) = rules_for_prompt(&store, Some("sess-A"), &words(&["always", "users"]));
        assert!(ids.is_empty(), "a generic word is no match: {ids:?}");
    }

    #[test]
    fn two_shared_words_are_not_enough_when_the_prompt_asks_for_something_else() {
        let (_dir, store) = mk_store();
        // Real text: this rule arrived with a question on cloud permissions.
        let rule = "Always ask 'can the reader see and understand this without access to my internal state?' before treating \
                    any recorded artifact as communicated";
        add_context_rule(&store, "dw-1", rule, &["access", "internal", "reader"]);
        let said = words(&["access", "internal", "deploy"]);
        let asked = |kinds: &[&str]| {
            super::rules_for_prompt(&store, Some("sess-A"), &said, Some(&words(kinds)), MatchSettings::default()).1
        };
        assert!(asked(&[]).is_empty());
        assert!(asked(&["change", "status"]).is_empty());
        assert_eq!(asked(&["writing"]), ["dw-1"]);
    }

    #[test]
    fn a_session_sees_a_rule_once_and_at_most_two_per_prompt() {
        let (_dir, store) = mk_store();
        for id in ["dw-1", "dw-2", "dw-3"] {
            add_context_rule(&store, id, "Reconcile ledger exports", &["ledger", "export"]);
        }
        let said = words(&["ledger", "exports"]);
        let (_, first) = rules_for_prompt(&store, Some("sess-A"), &said);
        assert_eq!(first.len(), 2, "two places per prompt");
        record_surfacings(&store, &first, Some("sess-A"));
        let (_, second) = rules_for_prompt(&store, Some("sess-A"), &said);
        assert_eq!(second, vec!["dw-3".to_string()], "the ones already shown do not repeat");
        let (_, other) = rules_for_prompt(&store, Some("sess-B"), &said);
        assert_eq!(other.len(), 2, "another session still gets them");
    }

    #[tokio::test]
    async fn a_prompt_rule_spends_a_fire_only_when_it_is_handed_over() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();
        add_context_rule(&store, "dw-1", "Reconcile ledger exports", &["ledger", "export"]);
        let socket_path = dir.path().join("test.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();
        let client_path = socket_path.clone();
        let client = tokio::spawn(async move {
            let mut stream = UnixStream::connect(&client_path).await.unwrap();
            let payload = r#"{"event":"prompt_rules","session_id":"sess-A","cwd":"/Users/me/Code/x","entrypoint":"cli","prompt_words":["ledger","exports"]}"#;
            stream.write_all(payload.as_bytes()).await.unwrap();
            stream.write_all(b"\n").await.unwrap();
            let mut buf = String::new();
            stream.read_to_string(&mut buf).await.unwrap();
            buf
        });
        let (stream, _) = listener.accept().await.unwrap();
        handle_hook_connection(stream, &store, MatchSettings::default()).await.unwrap();
        let reply = client.await.unwrap();
        assert!(reply.contains("Reconcile ledger exports"), "{reply}");
        let fired: Vec<FiredRecord> = store.read_jsonl("intentions/fired.jsonl").unwrap();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].session_id, "sess-A");
    }

    #[test]
    fn an_overrun_reads_as_an_overrun() {
        let mut t = SpendTally::new(400);
        t.add(300);
        t.add(300);
        assert_eq!(t.spent, 600, "clipping at the budget would record 400");
        assert_eq!(t.remaining(), 0);
    }

    #[test]
    fn a_brief_older_than_fourteen_days_is_not_injected() {
        let (_dir, store) = mk_store();
        let cwd = "/Users/me/Code/aged";
        let id = crate::modules::project_briefs::ProjectBriefsModule::encode_cwd(cwd);
        let path = store.path(&format!("dreams/project-briefs/{id}.md"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "## What this project is about\nA stale brief.").unwrap();
        let set_age = |days: u64| {
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400)).unwrap();
        };
        set_age(125);
        let (out, _, _) = build_session_start_response_for(&store, Some(cwd), None, false);
        assert!(!out.contains("stale brief"), "the 1 May brief was 125 days old: {out}");
        set_age(3);
        let (out, _, _) = build_session_start_response_for(&store, Some(cwd), None, false);
        assert!(out.contains("stale brief"), "{out}");
    }

    #[test]
    fn a_task_notification_prompt_never_votes() {
        let (_dir, store) = mk_store();
        show_rules(&store, 2, "Read the file before claiming what it holds");
        // Words of the 27 Oct burst: a sub-agent's notification quoting "try again".
        let w = words(&["task-notification", "claiming", "holds", "again"]);
        let n = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &w).unwrap();
        assert_eq!(n, 0, "machine input is not the owner correcting");
    }

    #[test]
    fn one_shared_word_or_only_stop_words_is_not_relevance() {
        let (_dir, store) = mk_store();
        show_rules(&store, 2, "Reconcile ledger exports against the quarterly totals");
        let one = words(&["ledger"]);
        assert_eq!(vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &one).unwrap(), 0);
        let filler = words(&["that", "what", "check", "against"]);
        assert_eq!(vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &filler).unwrap(), 0);
        let two = words(&["ledger", "exports"]);
        assert_eq!(vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &two).unwrap(), 2);
    }

    #[test]
    fn one_correction_casts_at_most_three_votes() {
        let (_dir, store) = mk_store();
        show_rules(&store, 9, "Rule about quality");
        let w = words(&["rule", "quality"]);
        let n = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &w).unwrap();
        assert_eq!(n, 3, "35 down-votes in a day came from uncapped bursts");
    }

    #[test]
    fn votes_land_on_exactly_what_the_session_was_shown() {
        let (_dir, store) = mk_store();
        for i in 1..=3 {
            let mut rule = broadcast_intention(
                &format!("dw-{i}"),
                "Rule about quality",
                Priority::High,
                chrono::Duration::hours(-1),
            );
            rule.action.source = format!("dream-wake:assoc-{i}");
            store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        }

        // Session A sees the three rules; session B starts later and sees them too.
        build_session_start_response_for(&store, None, Some("sess-A"), true);
        build_session_start_response_for(&store, None, Some("sess-B"), true);

        // The correcting prompt's words touch all three rules ("Rule", "quality").
        let rule_words = vec!["rule".to_string(), "quality".to_string()];
        // "no that's wrong" in A: exactly A's three, nothing for B.
        let n = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &rule_words).unwrap();
        assert_eq!(n, 3);
        let v = votes(&store);
        assert_eq!(v.len(), 3);
        assert!(v.iter().all(|r| r["sid"] == "sess-A" && r["rating"] == "down"));

        // Saying it again is not a second vote.
        let n = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "down", "auto-correction", &rule_words).unwrap();
        assert_eq!(n, 0);

        // "perfect, that works": up-votes the same three.
        let n = vote_on_surfaced_intentions(&store, Some("sess-A"), Some("cli"), "up", "auto-positive", &rule_words).unwrap();
        assert_eq!(n, 3);
        assert_eq!(votes(&store).iter().filter(|r| r["rating"] == "up").count(), 3);

        // A headless session and a session with no id vote on nothing.
        assert_eq!(vote_on_surfaced_intentions(&store, Some("sess-B"), Some("sdk-cli"), "down", "auto-correction", &rule_words).unwrap(), 0);
        assert_eq!(vote_on_surfaced_intentions(&store, None, Some("cli"), "down", "auto-correction", &rule_words).unwrap(), 0);
        assert_eq!(votes(&store).len(), 6);
    }

    /// Send one payload through the real hook handler and return the reply.
    async fn handler_reply(store: &Store, dir: &std::path::Path, payload: &str) -> String {
        let socket_path = dir.join(format!("h{}.sock", rand_suffix()));
        let listener = UnixListener::bind(&socket_path).unwrap();
        let p = payload.to_string();
        let client_path = socket_path.clone();
        let client = tokio::spawn(async move {
            let mut stream = UnixStream::connect(&client_path).await.unwrap();
            stream.write_all(p.as_bytes()).await.unwrap();
            stream.write_all(b"\n").await.unwrap();
            let mut buf = Vec::new();
            let _ = stream.read_to_end(&mut buf).await;
            String::from_utf8_lossy(&buf).into_owned()
        });
        let (stream, _) = listener.accept().await.unwrap();
        handle_hook_connection(stream, store, MatchSettings::default()).await.unwrap();
        client.await.unwrap()
    }

    fn rand_suffix() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        N.fetch_add(1, Ordering::SeqCst)
    }

    #[tokio::test]
    async fn a_headless_session_start_gets_no_briefing_and_spends_no_fire() {
        let (dir, store) = mk_store();
        let rule = broadcast_intention("dw-1", "Rule", Priority::High, chrono::Duration::hours(-1));
        store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        let reply = handler_reply(
            &store,
            dir.path(),
            r#"{"event":"session_start","ts":1,"cwd":"/Users/me/Code/x","session_id":"h1","entrypoint":"sdk-cli"}"#,
        )
        .await;
        assert!(reply.is_empty(), "headless got a briefing: {reply}");
        let fired: Vec<FiredRecord> = store.read_jsonl("intentions/fired.jsonl").unwrap_or_default();
        assert!(fired.is_empty());
    }

    #[tokio::test]
    async fn an_interactive_start_is_briefed_and_its_fires_are_recorded_after_delivery() {
        let (dir, store) = mk_store();
        let rule = broadcast_intention("dw-1", "Rule", Priority::High, chrono::Duration::hours(-1));
        store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        let reply = handler_reply(
            &store,
            dir.path(),
            r#"{"event":"session_start","ts":1,"cwd":"/Users/me/Code/x","session_id":"i1","entrypoint":"cli"}"#,
        )
        .await;
        assert!(reply.contains("Behavioral rules"), "no rules in: {reply}");
        let fired: Vec<FiredRecord> = store.read_jsonl("intentions/fired.jsonl").unwrap();
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].session_id, "i1");
        let reg: Vec<Intention> = store.read_jsonl("intentions/registry.jsonl").unwrap();
        assert_eq!(reg[0].fire_count, 1);
    }

    const CORRECTION: &str = r#"{"event":"user_signal","ts":1,"uppercase_words":0,"swear_count":0,"correction":true,"positive":PRAISED,"frustration_score":0.5,"session_id":"i1","entrypoint":"cli","prompt_words":["ledger","exports","reconcile"]}"#;

    #[tokio::test]
    async fn a_correction_is_logged_for_the_dreams_and_votes_unless_it_also_praises() {
        let (dir, store) = mk_store();
        let mut rule = broadcast_intention("dw-1", "Reconcile ledger exports", Priority::High, chrono::Duration::hours(-1));
        rule.action.source = "dream-wake:assoc-1".into();
        store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        record_surfacings(&store, &["dw-1".to_string()], Some("i1"));

        handler_reply(&store, dir.path(), &CORRECTION.replace("PRAISED", "true")).await;
        assert_eq!(votes(&store).len(), 0, "a prompt that corrects and praises says nothing clear");
        handler_reply(&store, dir.path(), &CORRECTION.replace("PRAISED", "false")).await;
        assert_eq!(votes(&store).len(), 1);
        let logged: Vec<HookEventRecord> = store.read_jsonl(SIGNALS_LOG).unwrap_or_default();
        assert_eq!(logged.len(), 2, "both reach the log the dreams read");
    }

    #[tokio::test]
    async fn a_headless_prompt_gets_no_rules() {
        let (dir, store) = mk_store();
        add_context_rule(&store, "dw-1", "Reconcile ledger exports", &["ledger", "export"]);
        let ask = |entrypoint: &str| {
            format!(r#"{{"event":"prompt_rules","session_id":"{entrypoint}","cwd":"/Users/me/Code/x","entrypoint":"{entrypoint}","prompt_words":["ledger","exports"]}}"#)
        };
        assert!(handler_reply(&store, dir.path(), &ask("sdk-cli")).await.is_empty());
        assert!(handler_reply(&store, dir.path(), &ask("cli")).await.contains("Reconcile"));
    }

    #[tokio::test]
    async fn a_briefing_nobody_received_spends_no_fire() {
        let (dir, store) = mk_store();
        let rule = broadcast_intention("dw-1", "Rule", Priority::High, chrono::Duration::hours(-1));
        store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        let socket_path = dir.path().join("gone.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();
        let mut client = UnixStream::connect(&socket_path).await.unwrap();
        client
            .write_all(b"{\"event\":\"session_start\",\"ts\":1,\"cwd\":\"/Users/me/Code/x\",\"session_id\":\"i1\",\"entrypoint\":\"cli\"}\n")
            .await
            .unwrap();
        drop(client);
        let (stream, _) = listener.accept().await.unwrap();
        handle_hook_connection(stream, &store, MatchSettings::default()).await.unwrap();
        let fired: Vec<FiredRecord> = store.read_jsonl("intentions/fired.jsonl").unwrap_or_default();
        assert!(fired.is_empty(), "the session had hung up before the briefing was written");
    }

    #[tokio::test(start_paused = true)]
    async fn a_client_that_never_finishes_its_line_is_dropped() {
        let (dir, store) = mk_store();
        let socket_path = dir.path().join("slow.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();
        let mut client = UnixStream::connect(&socket_path).await.unwrap();
        client.write_all(b"{\"event\":").await.unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let handled = handle_hook_connection(stream, &store, MatchSettings::default());
        tokio::time::timeout(Duration::from_secs(60), handled).await.expect("still waiting after a minute").unwrap();
    }

    #[test]
    fn an_expired_rule_is_not_matched_and_the_higher_priority_wins_a_tie() {
        let (_dir, store) = mk_store();
        for (id, priority, days) in [("low", Priority::Low, 7), ("old", Priority::High, -1), ("medium", Priority::Medium, 7), ("high", Priority::High, 7)] {
            let mut rule = broadcast_intention(id, "Reconcile ledger exports", priority, chrono::Duration::hours(-1));
            rule.trigger = Trigger::Context { keywords: words(&["ledger", "export"]), min_keyword_matches: 2 };
            rule.expires = Utc::now() + chrono::Duration::days(days);
            store.append_jsonl("intentions/registry.jsonl", &rule).unwrap();
        }
        let lenient = MatchSettings { threshold: 0.0, priming_hours: 0.0 };
        let (_, ids) = super::rules_for_prompt(&store, Some("s"), &words(&["ledger", "exports"]), None, lenient);
        assert_eq!(ids, vec!["high", "medium"]);
    }

    /// A home whose usage gate and pause answer as told, with the daily run off.
    fn home_with(gate_open: bool, policy: &str) -> TempDir {
        let home = TempDir::new().unwrap();
        let cron = home.path().join(".claude/scripts/cron");
        std::fs::create_dir_all(&cron).unwrap();
        let exit = if gate_open { "exit 0" } else { "echo 'week nearly spent'\nexit 1" };
        std::fs::write(cron.join("usage-gate.sh"), format!("{exit}\n")).unwrap();
        crate::pause::fake_policy(home.path(), policy);
        home
    }

    #[test]
    fn the_nightly_run_is_retried_only_when_nothing_holds_paid_work() {
        let now = Utc::now();
        let retry = crate::reader::ExtractorRetry { since: now, not_before: now, failures: 1, reason: "held".into() };
        let long_ago = Some(EXTRACTOR_RETRY_SPACING);
        let free = home_with(true, "allow");
        assert!(retry_is_due(free.path(), &retry, None, || false, now));
        assert!(retry_is_due(free.path(), &retry, long_ago, || false, now));
        assert!(!retry_is_due(free.path(), &retry, None, || true, now), "the Mac is about to sleep");
        assert!(!retry_is_due(free.path(), &retry, Some(Duration::from_secs(60)), || false, now), "one was just started");
        assert!(!retry_is_due(free.path(), &retry, None, || false, now - chrono::Duration::minutes(1)), "too early");
        assert!(!retry_is_due(home_with(true, "block").path(), &retry, None, || false, now), "the owner paused i-dream");
        assert!(!retry_is_due(home_with(false, "allow").path(), &retry, None, || false, now), "the usage gate is closed");
        let daily = free.path().join(".claude/state/daily-run");
        std::fs::create_dir_all(&daily).unwrap();
        std::fs::write(daily.join("settings.json"), r#"{"on":true}"#).unwrap();
        assert!(!retry_is_due(free.path(), &retry, None, || false, now), "the daily run retries it, so this would pay twice");
    }

    #[test]
    fn a_closed_usage_gate_says_why_and_a_missing_one_holds_nothing() {
        assert_eq!(usage_gate_closed_in(home_with(false, "allow").path()).as_deref(), Some("week nearly spent"));
        assert_eq!(usage_gate_closed_in(home_with(true, "allow").path()), None);
        assert_eq!(usage_gate_closed_in(TempDir::new().unwrap().path()), None);
    }

    #[tokio::test]
    async fn dreaming_gets_half_the_night_and_a_failed_module_is_named_in_the_spend_log() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().join("store")).unwrap();
        store.init_dirs().unwrap();
        let projects = dir.path().join("projects");
        std::fs::create_dir_all(projects.join("p")).unwrap();
        let line = serde_json::json!({"type": "user", "uuid": "u", "sessionId": "s1", "timestamp": Utc::now(),
            "message": {"role": "user", "content": "no, that is wrong"}});
        std::fs::write(projects.join("p/s1.jsonl"), format!("{line}\n")).unwrap();
        let mut config = Config::default();
        config.ingestion.projects_dir = projects;
        config.budget.max_tokens_per_cycle = 40_000;
        config.modules.introspection.enabled = false;
        let dreaming = &mut config.modules.dreaming;
        dreaming.min_sessions_since_last = 1;
        (dreaming.sws_enabled, dreaming.rem_enabled, dreaming.wake_enabled) = (false, false, false);

        let client = ClaudeClient::new_subprocess("/usr/bin/false");
        let run = run_extractors(&config, &store, &client).await.unwrap();
        assert_eq!(run.failed, vec!["metacog"]);
        let rows: Vec<serde_json::Value> = store.read_jsonl(EXTRACTOR_SPEND_LOG).unwrap();
        assert_eq!(rows[0]["failed"], serde_json::json!(["metacog"]));
        let trace = crate::dream_trace::load_recent_traces(&store, 1).remove(0);
        assert!(trace.events[0].details.contains("budget=20000 tokens"), "{}", trace.events[0].details);
    }

    #[test]
    fn session_start_response_returns_surfaced_intention_ids() {
        let (_dir, store) = mk_store();
        let ago = chrono::Duration::hours(-1);
        store
            .append_jsonl(
                "intentions/registry.jsonl",
                &broadcast_intention("surf-a", "Rule A", Priority::High, ago),
            )
            .unwrap();
        store
            .append_jsonl(
                "intentions/registry.jsonl",
                &broadcast_intention("surf-b", "Rule B", Priority::Low, ago),
            )
            .unwrap();

        let (out, ids, has_intro) = build_session_start_response(&store, None);
        assert!(!out.is_empty());
        assert_eq!(ids.len(), 2, "expected 2 surfaced IDs, got: {ids:?}");
        assert!(ids.contains(&"surf-a".to_string()));
        assert!(ids.contains(&"surf-b".to_string()));
        assert!(!has_intro, "no introspection patterns → false");
    }

    #[test]
    fn session_start_response_flags_introspection() {
        let (_dir, store) = mk_store();
        let patterns = ReasoningPatterns {
            last_updated: Utc::now(),
            average_depth: 3.0,
            average_breadth: 2.0,
            fixation_rate: 0.0,
            assumption_rate: 0.0,
            overconfidence_rate: 0.0,
            common_assumptions: vec!["X".into()],
            strength_patterns: vec![],
            weakness_patterns: vec![],
            trend: Trend {
                calibration_improving: true,
                depth_trend: "stable".into(),
                breadth_trend: "stable".into(),
            },
        };
        store
            .write_json("introspection/patterns.json", &patterns)
            .unwrap();

        let (_out, ids, has_intro) = build_session_start_response(&store, None);
        assert!(ids.is_empty(), "no intentions → empty ids");
        assert!(has_intro, "introspection patterns present → true");
    }

    #[test]
    fn session_start_response_empty_patterns_contribute_nothing() {
        let (_dir, store) = mk_store();
        // Patterns file exists but every surfaceable field is empty
        let patterns = ReasoningPatterns {
            last_updated: Utc::now(),
            average_depth: 3.0,
            average_breadth: 2.0,
            fixation_rate: 0.0,
            assumption_rate: 0.0,
            overconfidence_rate: 0.0,
            common_assumptions: vec![],
            strength_patterns: vec![],
            weakness_patterns: vec![],
            trend: Trend {
                calibration_improving: true,
                depth_trend: "stable".into(),
                breadth_trend: "stable".into(),
            },
        };
        store
            .write_json("introspection/patterns.json", &patterns)
            .unwrap();

        let (out, _, _) = build_session_start_response(&store, None);
        assert!(
            out.is_empty(),
            "Patterns with no surfaceable content should not produce a section: {out:?}"
        );
    }

    // ── Daemon process management hardening (Task #7) ──────────
    // These tests cover the PID-file helpers and the liveness probe
    // without actually forking or signaling real daemons. The rule
    // is: never signal a stale PID (it may have been recycled), and
    // never overwrite a live daemon's PID file.

    #[test]
    fn is_process_alive_reports_true_for_self() {
        // Our own PID must always be alive from our point of view.
        // If this ever returns false, the probe is broken.
        let my_pid = std::process::id() as i32;
        assert!(
            is_process_alive(my_pid),
            "is_process_alive({my_pid}) returned false for current process",
        );
    }

    #[test]
    fn is_process_alive_reports_false_for_nonexistent_pid() {
        // PID 0x7FFF_FFFF is outside any realistic PID range on Linux
        // and macOS (both cap at well below 2^31-1), so it should
        // always read as dead. Also check a few zero/negative guards.
        assert!(!is_process_alive(i32::MAX));
        assert!(!is_process_alive(0));
        assert!(!is_process_alive(-1));
    }

    #[test]
    fn read_pid_file_returns_none_when_missing() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("nope.pid");
        assert_eq!(read_pid_file(&path), None);
    }

    #[test]
    fn read_pid_file_parses_integer_contents() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("ok.pid");
        std::fs::write(&path, "12345\n").unwrap();
        assert_eq!(read_pid_file(&path), Some(12345));
    }

    #[test]
    fn read_pid_file_returns_none_for_corrupt_contents() {
        // A garbled PID file mustn't crash the daemon or cause a
        // parse error — it's treated as "no daemon, clean to start".
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("bad.pid");
        std::fs::write(&path, "not-a-pid").unwrap();
        assert_eq!(read_pid_file(&path), None);
    }

    #[test]
    fn write_pid_file_creates_parent_dir() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("nested/subdir/daemon.pid");
        assert!(!path.parent().unwrap().exists());
        write_pid_file(&path, 42).unwrap();
        assert!(path.exists());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "42");
    }

    #[test]
    fn write_pid_file_is_atomic_via_rename() {
        // We can't directly observe the rename from outside, but we
        // can at least verify that the tmp file is cleaned up after
        // a successful write.
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("atomic.pid");
        write_pid_file(&path, 99).unwrap();
        let tmp = path.with_extension("pid.tmp");
        assert!(!tmp.exists(), "tmp file should have been renamed away");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "99");
    }

    #[tokio::test]
    async fn wait_for_exit_returns_immediately_for_dead_pid() {
        // With a nonexistent PID, wait_for_exit should return true
        // on the first iteration without consuming the full budget.
        let start = std::time::Instant::now();
        let result = wait_for_exit(i32::MAX, 50, Duration::from_millis(100)).await;
        assert!(result, "wait_for_exit should see a nonexistent PID as dead");
        // Should be near-instant — if this took the full 5 s budget,
        // the early-return branch is broken.
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "wait_for_exit took too long for a dead pid: {:?}",
            start.elapsed()
        );
    }

    #[tokio::test]
    async fn wait_for_exit_returns_false_when_pid_stays_alive() {
        let my_pid = std::process::id() as i32;
        let start = std::time::Instant::now();
        let result = wait_for_exit(my_pid, 3, Duration::from_millis(20)).await;
        assert!(!result, "wait_for_exit should time out on a live pid");
        // Budget is 3 × 20 ms = 60 ms minimum; allow generous slop.
        assert!(start.elapsed() >= Duration::from_millis(55));
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    // ── DaemonState persistence ───────────────────────────────
    //
    // `Config::data_dir()` is hardcoded to `~/.claude/subconscious`,
    // so `Daemon::new()` can't be routed to a tempdir via config.
    // Instead we build the `Daemon` struct directly — all fields are
    // private but accessible from this same-module test.

    fn mk_daemon_with_store(store: Store) -> Daemon {
        Daemon {
            config: Config::default(),
            store,
            state: Mutex::new(DaemonState::default()),
            client: None,
            cycle_in_progress: Arc::new(AtomicBool::new(false)),
        }
    }

    #[test]
    fn upkeep_runs_with_the_usage_gate_closed_but_not_while_paused() {
        let (dir, store) = mk_store();
        let mut d = mk_daemon_with_store(store);
        d.config.idle.activity_signal = dir.path().join("no-such-activity");
        let home = tempfile::tempdir().unwrap();
        let gate = home.path().join(".claude/scripts/cron");
        std::fs::create_dir_all(&gate).unwrap();
        std::fs::write(gate.join("usage-gate.sh"), "echo 'week nearly spent'\nexit 1\n").unwrap();
        crate::pause::fake_policy(home.path(), "allow");
        assert!(d.upkeep_due(home.path()), "a closed usage gate holds paid work only");
        crate::pause::fake_policy(home.path(), "block");
        assert!(!d.upkeep_due(home.path()), "the owner's pause still holds it");
    }

    #[test]
    fn should_consolidate_runs_once_per_idle_period() {
        // No activity file reads as "idle past the threshold", so only the
        // once-per-idle-period latch can hold the cycle back here.
        let (dir, store) = mk_store();
        let mut d = mk_daemon_with_store(store);
        d.config.idle.activity_signal = dir.path().join("no-such-activity");
        d.state.lock().unwrap().last_consolidation = Some(Utc::now());
        assert!(!d.should_consolidate().unwrap());
    }

    #[test]
    fn should_consolidate_runs_when_overdue_even_while_busy() {
        let (dir, store) = mk_store();
        let mut d = mk_daemon_with_store(store);
        let activity = dir.path().join("activity");
        std::fs::write(&activity, b"").unwrap();
        d.config.idle.activity_signal = activity;
        d.state.lock().unwrap().last_consolidation = Some(Utc::now() - chrono::Duration::hours(25));
        assert!(d.should_consolidate().unwrap());
    }

    #[test]
    fn should_consolidate_waits_while_busy_when_not_overdue() {
        let (dir, store) = mk_store();
        let mut d = mk_daemon_with_store(store);
        let activity = dir.path().join("activity");
        std::fs::write(&activity, b"").unwrap();
        d.config.idle.activity_signal = activity;
        d.state.lock().unwrap().last_consolidation = Some(Utc::now() - chrono::Duration::hours(2));
        assert!(!d.should_consolidate().unwrap());
    }

    #[test]
    fn update_state_adopts_disk_progress_before_writing() {
        // The 1311→1310 step-back class: a sibling daemon generation's
        // in-flight cycle wrote newer values to disk; this instance's
        // stale in-memory snapshot (here: the default zeros) must adopt
        // that progress instead of clobbering it — even on a no-op flush
        // like the SIGTERM shutdown's update_state(|_| {}).
        let (dir, store) = mk_store();
        let sibling_write = DaemonState {
            total_cycles: 1311,
            total_tokens_used: 999,
            last_consolidation: Some(Utc::now()),
            last_activity: None,
            usage: None,
        };
        store.write_json("state.json", &sibling_write).unwrap();
        let daemon = mk_daemon_with_store(store);

        // The shutdown-flush shape: mutate nothing, just persist.
        daemon.update_state(|_| {}).unwrap();
        let reloaded: DaemonState = daemon.store.read_json("state.json").unwrap();
        assert_eq!(reloaded.total_cycles, 1311, "no-op flush must not step back");
        assert_eq!(reloaded.total_tokens_used, 999);
        assert!(reloaded.last_consolidation.is_some());

        // And an increment lands ON TOP of the adopted progress, so the
        // next cycle gets a fresh number instead of reusing 1311.
        daemon.update_state(|s| s.total_cycles += 1).unwrap();
        let reloaded: DaemonState = daemon.store.read_json("state.json").unwrap();
        assert_eq!(reloaded.total_cycles, 1312);
        drop(dir);
    }

    #[test]
    fn merge_newer_takes_the_larger_of_each_field() {
        let earlier = Utc::now() - chrono::Duration::hours(48);
        let later = Utc::now();
        let mut mem = DaemonState {
            total_cycles: 1310,
            total_tokens_used: 100,
            last_consolidation: Some(earlier),
            last_activity: Some(later),
            usage: None,
        };
        let disk = DaemonState {
            total_cycles: 1311,
            total_tokens_used: 50,
            last_consolidation: Some(later),
            last_activity: Some(earlier),
            usage: None,
        };
        mem.merge_newer(disk);
        assert_eq!(mem.total_cycles, 1311, "disk was ahead on cycles");
        assert_eq!(mem.total_tokens_used, 100, "memory was ahead on tokens");
        assert_eq!(mem.last_consolidation, Some(later));
        assert_eq!(mem.last_activity, Some(later));
    }

    #[test]
    fn update_state_persists_to_disk() {
        // update_state is the single write-path for state.json — if
        // this roundtrip breaks, total_cycles will silently reset to
        // zero on every daemon restart and status will be useless.
        let (dir, store) = mk_store();
        let daemon = mk_daemon_with_store(store);

        daemon
            .update_state(|s| {
                s.total_cycles = 7;
                s.total_tokens_used = 12345;
                s.last_consolidation = Some(Utc::now());
            })
            .unwrap();

        // Read it back from disk, not from the in-memory field.
        let reloaded: DaemonState = daemon.store.read_json("state.json").unwrap();
        assert_eq!(reloaded.total_cycles, 7);
        assert_eq!(reloaded.total_tokens_used, 12345);
        assert!(reloaded.last_consolidation.is_some());
        drop(dir);
    }

    #[test]
    fn output_tokens_are_read_from_the_message_usage_block() {
        let line = serde_json::json!({"type": "assistant", "message": {"usage": {"output_tokens": 122}}});
        assert_eq!(assistant_output_tokens(&line), 122);
        let legacy = serde_json::json!({"type": "assistant", "usage": {"outputTokens": 7}});
        assert_eq!(assistant_output_tokens(&legacy), 7);
        assert_eq!(assistant_output_tokens(&serde_json::json!({"type": "assistant"})), 0);
    }

    #[test]
    fn extractor_spend_adds_to_the_total_and_logs_a_row() {
        let (_dir, store) = mk_store();
        store
            .write_json("state.json", &DaemonState { total_cycles: 3, total_tokens_used: 1000, ..Default::default() })
            .unwrap();
        record_extractor_spend(&store, 250, 400, &[], Utc::now()).unwrap();
        record_extractor_spend(&store, 0, 400, &["metacog"], Utc::now()).unwrap();
        let s: DaemonState = store.read_json("state.json").unwrap();
        assert_eq!(s.total_tokens_used, 1250);
        assert_eq!(s.total_cycles, 3, "an extractor run is not a cycle");
        let rows: Vec<serde_json::Value> = store.read_jsonl(EXTRACTOR_SPEND_LOG).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["tokens"], 250);
        assert_eq!(rows[0]["budget"], 400);
    }

    #[test]
    fn update_state_accumulates_across_calls() {
        // Each call replaces the snapshot on disk. Accumulated counters
        // like total_cycles need to be additive across calls — we test
        // this by calling update_state twice and checking the final
        // disk state is the sum, not just the last call's values.
        let (_dir, store) = mk_store();
        let daemon = mk_daemon_with_store(store);

        daemon.update_state(|s| s.total_cycles += 1).unwrap();
        daemon.update_state(|s| s.total_cycles += 1).unwrap();
        daemon.update_state(|s| s.total_cycles += 3).unwrap();

        let reloaded: DaemonState = daemon.store.read_json("state.json").unwrap();
        assert_eq!(reloaded.total_cycles, 5);
    }

    #[test]
    fn touch_last_activity_updates_memory_without_disk_write() {
        // touch_last_activity is on the hot path (every hook event),
        // so it must NOT touch the disk. We verify by reading the
        // mutex directly and confirming state.json is absent.
        let (_dir, store) = mk_store();
        let daemon = mk_daemon_with_store(store);

        // state.json does not yet exist (fresh store).
        assert!(!daemon.store.exists("state.json"));

        daemon.touch_last_activity();

        // Still no state.json on disk.
        assert!(
            !daemon.store.exists("state.json"),
            "touch_last_activity must not write to disk"
        );
        // But in-memory state has been updated.
        let state = daemon.state.lock().unwrap();
        assert!(state.last_activity.is_some());
    }

    // ── D8/D19 daemon-hook coverage ───────────────────────────
    // The CLI paths are tested separately; these verify the daemon
    // wrappers preserve the same behavior contract:
    //   - cycle_drift_warnings: pure read, no mutation
    //   - weekly_auto_prune_patterns: writes backup + state.json,
    //     no-ops on second run within the same ISO week.

    use crate::modules::dreaming::{Association, ExtractedPattern};

    fn make_pattern(
        id: &str,
        conf: f64,
        last_seen: chrono::DateTime<chrono::Utc>,
    ) -> ExtractedPattern {
        ExtractedPattern {
            id: id.into(),
            pattern: format!("test pattern {id}"),
            valence: "neutral".into(),
            confidence: conf,
            category: "domain".into(),
            occurrences: 1,
            first_seen: last_seen.to_rfc3339(),
            last_seen: last_seen.to_rfc3339(),
            source_sessions: vec![],
            source_projects: vec![],
            occurrence_history: vec![],
            strength: conf,
            ease: 2.5,
            reactivations: 0,
        }
    }

    #[test]
    fn d19_cycle_drift_warnings_runs_without_panic_on_empty_store() {
        // Smoke test: zero patterns → no warnings emitted, no panic.
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();
        // Should be a no-op (and never error) on an empty store.
        Daemon::cycle_drift_warnings(&store).unwrap();
    }

    #[test]
    fn d17_weekly_auto_prune_writes_backup_and_state() {
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let now = chrono::Utc::now();
        let recent = now - chrono::Duration::days(5);
        let dormant = now - chrono::Duration::days(90);
        let patterns = vec![
            make_pattern("keep-recent", 0.30, recent), // dormant rule fails → keep
            make_pattern("keep-confident", 0.80, dormant), // confidence rule fails → keep
            make_pattern("prune-me", 0.20, dormant),   // both rules trigger → prune
        ];
        store.write_json("dreams/patterns.json", &patterns).unwrap();

        Daemon::weekly_auto_prune_patterns(&store).unwrap();

        // Patterns.json should have the two survivors.
        let after: Vec<ExtractedPattern> = store.read_json("dreams/patterns.json").unwrap();
        assert_eq!(after.len(), 2);
        assert!(after.iter().all(|p| p.id != "prune-me"));

        // State file written; re-running same week should be a no-op.
        assert!(store.exists("dreams/auto-prune-state.json"));
        let state_path = store.path("dreams/auto-prune-state.json");
        let mtime_before = std::fs::metadata(&state_path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        Daemon::weekly_auto_prune_patterns(&store).unwrap();
        let mtime_after = std::fs::metadata(&state_path).unwrap().modified().unwrap();
        // Same ISO week → state file untouched (no rewrite).
        assert_eq!(
            mtime_before, mtime_after,
            "second call within same ISO week should not rewrite state file",
        );
    }

    #[test]
    fn d8_cycle_auto_intentions_idempotent_via_auto_intention_id() {
        // Daemon-side wrapper: an eligible association gets promoted on
        // first call, but a second call doesn't duplicate it.
        let dir = TempDir::new().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.init_dirs().unwrap();

        let now = chrono::Utc::now();
        let pat = make_pattern("p1", 0.95, now);
        store
            .write_json("dreams/patterns.json", &vec![pat])
            .unwrap();
        let assoc = Association {
            id: "a1".into(),
            patterns_linked: vec!["p1".into()],
            hypothesis: "test".into(),
            confidence: 0.95,
            actionable: true,
            suggested_rule: Some("prefer X over Y when Z".into()),
            promoted: true,
            dismissed: false,
            auto_intention_id: None,
            patterns_linked_stable: Vec::new(),
            last_seen: None,
            covered_by: None,
        };
        store
            .write_json("dreams/associations.json", &vec![assoc])
            .unwrap();

        let daemon = mk_daemon_with_store(store.clone());

        // First call promotes.
        daemon.cycle_auto_intentions().unwrap();
        let after1: Vec<Association> = store.read_json("dreams/associations.json").unwrap();
        assert!(
            after1[0].auto_intention_id.is_some(),
            "first call should set auto_intention_id"
        );
        let intentions_count_1 = store
            .read_jsonl::<crate::modules::prospective::Intention>("intentions/registry.jsonl")
            .unwrap_or_default()
            .len();
        assert_eq!(intentions_count_1, 1);

        // Second call is a no-op — auto_intention_id already set.
        daemon.cycle_auto_intentions().unwrap();
        let intentions_count_2 = store
            .read_jsonl::<crate::modules::prospective::Intention>("intentions/registry.jsonl")
            .unwrap_or_default()
            .len();
        assert_eq!(intentions_count_2, 1, "second call must not duplicate");
    }

    #[test]
    fn d19_notify_drift_does_not_panic_on_zero_drift_categories() {
        // Smoke-check: calling with an empty slice must be a no-op and not panic.
        Daemon::notify_drift(&[]);
    }

    #[test]
    fn the_daemon_may_hold_more_than_launchds_256_files() {
        assert!(raise_file_limit() > 256);
    }
}
