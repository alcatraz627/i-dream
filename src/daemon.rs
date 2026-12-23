//! Daemon lifecycle — start, stop, status, idle detection, consolidation orchestration.

use crate::api::ClaudeClient;
use crate::cli::DreamPhase;
use crate::config::Config;
use crate::dream_trace::{DreamTracer, EventKind, Phase as TracePhase};
use crate::modules::{
    Module,
    dreaming::DreamingModule,
    introspection::IntrospectionModule,
    intuition::IntuitionModule,
    metacog::MetacogModule,
    prospective::ProspectiveModule,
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
use tokio::net::UnixListener;
use tokio::signal;
use tokio::signal::unix::{SignalKind, signal as unix_signal};
use tracing::{debug, error, info, warn};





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
                            let settings = crate::hook_server::MatchSettings::from_config(&self.config);
                            tokio::spawn(async move {
                                if let Err(e) = crate::hook_server::handle_hook_connection(stream, &store, settings).await {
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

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

    #[test]
    fn an_overrun_reads_as_an_overrun() {
        let mut t = SpendTally::new(400);
        t.add(300);
        t.add(300);
        assert_eq!(t.spent, 600, "clipping at the budget would record 400");
        assert_eq!(t.remaining(), 0);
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
