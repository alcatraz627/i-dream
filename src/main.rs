mod api;
mod at_action;
mod asks;
mod cli;
mod config;
mod consolidation;
mod daemon;
mod dashboard;
mod domain;
mod dream_trace;
mod events;
mod curves;
mod firings;
mod graph_metrics;
mod help;
mod interventions;
mod jobs;
mod smell;
mod hook_server;
mod hooks;
mod idream_runtime;
mod index;
mod logging;
mod modules;
mod pin;
mod paid_work;
mod pause;
mod power;
mod reader;
mod reflect;
mod review;
mod service;
mod settings;
mod status;
mod store;
mod thread;
mod transcript;
mod verify;
mod widget;

use anyhow::{Context, Result};
use clap::Parser;
use cli::{Cli, Command};
use tracing::{info, warn};

fn main() -> Result<()> {
    // A session waits for its hooks, so they skip the runtime, the settings and the log.
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    if args.first().is_some_and(|a| a == "--__hook") {
        at_action::run(&args[1..]);
        return Ok(());
    }
    if let Some((page, code)) = help::page(&args) {
        help::print(&page);
        std::process::exit(code);
    }
    run()
}

#[tokio::main]
async fn run() -> Result<()> {
    // Load .env file from two places, in order:
    //   1. CWD (developer convenience during `cargo run`)
    //   2. ~/.claude/subconscious/.env (the canonical location under
    //      launchd, where CWD is the daemon data dir anyway)
    // `dotenvy::dotenv()` is silent on missing files — nothing to check.
    let _ = dotenvy::dotenv();
    if let Some(home) = dirs::home_dir() {
        let _ = dotenvy::from_path(home.join(".claude/subconscious/.env"));
    }

    let cli = Cli::parse();

    // Initialize logging: stderr + daily-rotated file at
    // `~/.claude/subconscious/logs/i-dream.log`.
    //
    // The returned guard must stay alive for the duration of the
    // program — dropping it shuts down the non-blocking writer thread
    // and any buffered lines get discarded. We bind it here so it
    // lives until `main` returns.
    let log_level = cli.log_level.as_deref().unwrap_or("info");
    let _log_guard = logging::init(log_level)?;

    match cli.command {
        Command::Start { daemonize } => {
            info!("Starting i-dream daemon");
            let config = config::Config::load(&cli.config)?;
            let daemon = daemon::Daemon::new(config).await?;

            if daemonize {
                daemon.daemonize().await?;
            } else {
                daemon.run_foreground().await?;
            }
        }

        Command::Stop => {
            info!("Stopping i-dream daemon");
            daemon::Daemon::stop().await?;
        }

        Command::Status { verbose, json } => {
            let report = status::gather(verbose || json)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", status::render_text(&report, verbose));
            }
        }

        Command::Index { json } => {
            let home = dirs::home_dir().context("cannot resolve home directory")?;
            let doc = index::gather(&home);
            if json {
                println!("{}", serde_json::to_string(&doc)?);
            } else {
                for (kind, n) in &doc.counts {
                    println!("{kind:<12} {n}");
                }
            }
        }

        Command::Verify { history, json } => {
            let home = dirs::home_dir().context("cannot resolve home directory")?;
            if history {
                let days = verify::history(&home, chrono::Utc::now());
                if json {
                    let rows: Vec<_> =
                        days.iter().map(|(d, f)| serde_json::json!({"day": d.to_string(), "failing": f})).collect();
                    println!("{}", serde_json::to_string_pretty(&rows)?);
                } else {
                    for (day, failed) in &days {
                        let rows = if failed.is_empty() { "ok".to_string() } else { failed.join(", ") };
                        println!("{day}  {rows}");
                    }
                }
                // Same contract as the plain check: today red means exit 1.
                if days.last().is_some_and(|(_, f)| !f.is_empty()) {
                    std::process::exit(1);
                }
                return Ok(());
            }
            let report = verify::gather(&home, chrono::Utc::now())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", verify::render_text(&report));
            }
            if !report.ok() {
                std::process::exit(1);
            }
        }

        Command::Dream {
            phase,
            backlog,
            modules: module_list,
        } => {
            let config = config::Config::load(&cli.config)?;

            if backlog {
                let store = store::Store::new(config.data_dir())?;
                let targets = match &module_list {
                    Some(mods) if !mods.iter().any(|m| m == "all") => mods.clone(),
                    _ => vec![
                        "dreaming".to_string(),
                        "introspection".to_string(),
                        "metacog".to_string(),
                        "valence".to_string(),
                    ],
                };
                info!("Backlog mode: resetting processed state for {:?}", targets);
                for module in &targets {
                    let path = match module.as_str() {
                        "dreaming" | "dreams" => "dreams/processed.json",
                        "introspection" => "introspection/processed.json",
                        "metacog" => "metacog/processed.json",
                        "valence" | "intuition" => "valence/processed.json",
                        other => {
                            warn!("Unknown module for backlog: {other}, skipping");
                            continue;
                        }
                    };
                    let full_path = store.path(path);
                    if full_path.exists() {
                        // Back up the processed state before resetting
                        let backup = store.path(&format!("{path}.bak"));
                        std::fs::copy(&full_path, &backup)?;
                        // Write empty sessions map
                        store.write_json(path, &serde_json::json!({"sessions": {}}))?;
                        info!("Reset {path} (backup at {path}.bak)");
                    }
                }
                println!(
                    "Backlog: reset processed state for {} module(s). Running cycle...",
                    targets.len()
                );
            }

            info!("Running manual dream cycle (phase: {phase:?})");
            let summary_store = store::Store::new(config.data_dir())?;
            let last_id_before = summary_store
                .read_jsonl::<modules::dreaming::DreamEntry>("dreams/journal.jsonl")
                .ok()
                .and_then(|v| v.last().map(|e| e.id.clone()));
            let started = std::time::Instant::now();
            let daemon = daemon::Daemon::new(config).await?;
            daemon.run_dream(phase.clone()).await?;
            let elapsed = started.elapsed().as_secs();

            // Cycle receipt: full cycles append a journal entry — read it
            // back (by identity, not count — see DreamEntry::appended_since).
            // Phase-only runs (sws/rem/wake) don't journal; say so instead
            // of fabricating counts.
            let entries: Vec<modules::dreaming::DreamEntry> = summary_store
                .read_jsonl("dreams/journal.jsonl")
                .unwrap_or_default();
            if let Some(entry) = modules::dreaming::DreamEntry::appended_since(
                &entries,
                last_id_before.as_deref(),
            ) {
                let cycle = summary_store
                    .read_json::<daemon::DaemonState>("state.json")
                    .ok()
                    .map(|s| s.total_cycles);
                eprintln!("{}", entry.summary_line(cycle, elapsed));
                eprintln!("next: i-dream snapshot-diff (what changed) · i-dream board");
            } else {
                eprintln!(
                    "[dream] phase {phase:?} complete in {elapsed}s (phase-only run — no journal entry)"
                );
            }
        }

        Command::Inspect { module } => {
            let config = config::Config::load(&cli.config)?;
            let report = modules::inspect(&config, &module)?;
            println!("{report}");
        }

        Command::Hooks { action } => {
            let config = config::Config::load(&cli.config)?;
            hooks::manage(&config, action)?;
        }

        Command::Service { action } => {
            // Service management is a thin wrapper over `launchctl`; it
            // does not need the daemon config and should work even if
            // `config.toml` is missing (e.g. first-run `service install`).
            service::manage(action)?;
        }

        Command::Widget { action } => {
            widget::manage(action)?;
        }

        Command::Domain { action } => {
            let config = config::Config::load(&cli.config)?;
            domain::handle(action, &config)?;
        }

        Command::Digest { .. }
        | Command::InsightDigest { .. }
        | Command::Cron { .. }
        | Command::Board { .. }
        | Command::Review { .. }
        | Command::Audit { .. }
        | Command::DreamPass { .. }
        | Command::Briefing { .. } => {
            anyhow::bail!(
                "retired 2026-10, see docs/29 §2.6: the reader replaces it (i-dream reader, i-dream reader recon, i-dream reader run)"
            );
        }

        Command::Pin { action } => {
            pin::handle(action)?;
        }

        Command::Thread { action } => {
            thread::handle(action)?;
        }

        Command::Reflect { json } => {
            if json {
                reflect::render_json()?;
            } else {
                reflect::render()?;
            }
        }

        Command::Views => {
            let config = config::Config::load(&cli.config)?;
            let store = store::Store::new(config.data_dir())?;
            let receipts = consolidation::views::rebuild_views(&store)?;
            for (path, items) in &receipts {
                println!("→ wrote {} ({items} items)", path.display());
            }
        }

        Command::Contract { install } => {
            // Single source: the contract doc is embedded at compile time, so
            // `i-dream contract` and the installed CONTRACT.md can never drift.
            const CONTRACT: &str = include_str!("../docs/20-ingestion-contract.md");
            if install {
                let home = dirs::home_dir().context("could not resolve home dir")?;
                let dir = home.join(".claude/i-dream");
                std::fs::create_dir_all(&dir)?;
                let path = dir.join("CONTRACT.md");
                std::fs::write(&path, CONTRACT)?;
                eprintln!("[contract installed: {}]", path.display());
            } else {
                print!("{CONTRACT}");
            }
        }

        Command::Dashboard { no_open, run_tests } => {
            // If the menubar widget is running, signal it to open the native panel.
            if !no_open {
                let pgrep = std::process::Command::new("pgrep")
                    .args(["-x", "i-dream-bar"])
                    .output();
                if let Ok(out) = pgrep
                    && let Ok(pid_str) = std::str::from_utf8(&out.stdout)
                    && let Ok(pid) = pid_str.trim().parse::<u32>()
                {
                    let _ = std::process::Command::new("kill")
                        .args(["-USR1", &pid.to_string()])
                        .status();
                    println!("Opening native dashboard (sent SIGUSR1 to widget PID {pid})");
                    return Ok(());
                }
            }
            // Fallback: generate and open HTML dashboard.
            let config = config::Config::load(&cli.config)?;
            let path = dashboard::generate(&config, run_tests)?;
            println!("Dashboard written to {}", path.display());
            if !no_open {
                dashboard::open_in_browser(&path)?;
            }
        }

        Command::GraphMetrics { snapshot } => {
            let config = config::Config::load(&cli.config)?;
            let store = store::Store::new(config.data_dir().clone())?;
            let metrics = graph_metrics::compute_and_persist(&store)?;
            println!(
                "✓ Wrote graph-metrics.json\n  patterns: {}\n  associations: {}\n  edges: {}\n  isolated patterns: {}\n  top hubs: {} (degree-sorted)",
                metrics.n_patterns,
                metrics.n_associations,
                metrics.n_edges,
                metrics.isolated_patterns,
                metrics.hubs.len(),
            );
            if snapshot {
                let path = graph_metrics::snapshot_for_diff(&store)?;
                println!("✓ Wrote snapshot {}", path.display());
            }
        }

        Command::Compile => {
            let config = config::Config::load(&cli.config)?;
            let client = api::ClaudeClient::for_config(&config)?;
            let r = interventions::run_compile(&client).await?;
            println!(
                "✓ Compile pass\n  qualifying slugs: {} · already covered: {} · deferred (batch cap): {}\n  compiled new (shadow): {} · rejected by validation: {}",
                r.qualifying_slugs, r.already_covered, r.deferred_batch_cap, r.compiled_new, r.rejected_by_validation
            );
        }

        Command::Smell => {
            let config = config::Config::load(&cli.config)?;
            let store = store::Store::new(config.data_dir().clone())?;
            let client = api::ClaudeClient::for_config(&config)?;
            let r = smell::run_smell(&client, &store).await?;
            println!(
                "✓ Smell pass ({})\n  candidates: {} · judged: {} · flagged: {} · invalid grades dropped: {}",
                smell::SMELL_MODEL, r.candidates, r.judged, r.flagged, r.skipped_invalid
            );
        }

        Command::Promotions {
            promote,
            demote,
            gate,
            ungate,
            html,
        } => {
            let (ipath, wfpath) = interventions::live_paths()?;
            let mut items = interventions::load_interventions(&ipath)?;
            let fires = interventions::would_fire_sessions(&wfpath);
            if html {
                let totals = interventions::would_fire_totals(&wfpath);
                let page = interventions::render_promotions_html(
                    &items,
                    &fires,
                    &totals,
                    chrono::Utc::now(),
                );
                let out = dirs::home_dir()
                    .context("cannot resolve home dir")?
                    .join(".claude/i-dream/derived/promotions.html");
                if let Some(dir) = out.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&out, page)?;
                println!("✓ Wrote {}", out.display());
                dashboard::open_in_browser(&out)?;
            } else if let Some(id) = promote.as_deref() {
                if interventions::flip(&mut items, id, true, chrono::Utc::now()) {
                    interventions::save_interventions(&ipath, &items)?;
                    println!("✓ promoted {id} to live");
                } else {
                    println!("✗ no unique intervention matches id {id} — list without flags to see full ids");
                }
            } else if let Some(id) = demote.as_deref() {
                if interventions::flip(&mut items, id, false, chrono::Utc::now()) {
                    interventions::save_interventions(&ipath, &items)?;
                    println!("✓ demoted {id} to shadow");
                } else {
                    println!("✗ no unique intervention matches id {id} — list without flags to see full ids");
                }
            } else if let Some((id, on)) = gate.map(|id| (id, true)).or(ungate.map(|id| (id, false))) {
                if !interventions::set_gate(&mut items, &id, on, chrono::Utc::now()) {
                    anyhow::bail!("{id} is not one live nudge. List them with: i-dream promotions");
                }
                interventions::save_interventions(&ipath, &items)?;
                println!("{id}: {}", if on { "gate" } else { "note" });
            } else if items.is_empty() {
                println!("no interventions compiled yet — run: i-dream compile");
            } else {
                print!("{}", interventions::render_promotions(&items, &fires));
            }
        }

        Command::FiringsScan => {
            let config = config::Config::load(&cli.config)?;
            let store = store::Store::new(config.data_dir().clone())?;
            let rep = firings::scan(&store)?;
            println!(
                "✓ Firing scan\n  sessions scanned: {} · fired: {} · present-unused: {}\n  pending: {} · expired (no transcript): {}",
                rep.sessions_scanned, rep.fired, rep.present_unused, rep.pending, rep.expired
            );
        }

        Command::Jobs { action } => match action {
            cli::JobsAction::Run { name } => {
                let pid = jobs::run_now(&name)?;
                println!("✓ started {name} (pid {pid}); output goes to ~/.claude/logs/launchd/{name}.out.log");
            }
            cli::JobsAction::Delay { name, hours, until } => {
                let now = chrono::Local::now();
                let at = match (hours, until) {
                    (Some(h), _) => now + chrono::Duration::minutes((h * 60.0).round() as i64),
                    (None, Some(s)) => {
                        let naive = chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M")
                            .map_err(|e| anyhow::anyhow!("--until wants YYYY-MM-DDTHH:MM: {e}"))?;
                        naive
                            .and_local_timezone(chrono::Local)
                            .earliest()
                            .ok_or_else(|| anyhow::anyhow!("{s} does not exist in local time"))?
                    }
                    (None, None) => anyhow::bail!("give --hours or --until"),
                };
                let h = jobs::delay(&name, at, now)?;
                println!("✓ {name} held until {}; {} runs it then", at.format("%a %d %b %H:%M"), h.oneshot);
            }
            cli::JobsAction::Cancel { name } => match jobs::cancel(&name)? {
                Some(h) => println!("✓ hold on {name} dropped; {} retired", h.oneshot),
                None => println!("{name} had no hold"),
            },
            cli::JobsAction::Fire { name } => {
                let code = jobs::fire(&name)?;
                if code != 0 {
                    std::process::exit(code);
                }
            }
        },

        Command::Reader { action, json } => {
            let config = config::Config::load(&cli.config)?;
            let store = store::Store::new(config.data_dir().clone())?;
            match action {
                Some(cli::ReaderAction::Recon { since_days, top, dry_run }) => {
                    let now = chrono::Utc::now();
                    if !dry_run && let Some(until) = jobs::held_until("i-dream-reader-daily", now) {
                        println!("held until {}; it runs then", until.with_timezone(&chrono::Local).format("%a %d %b %H:%M"));
                        jobs::report_outcome("held", &until.to_rfc3339());
                        return Ok(());
                    }
                    let since = now - chrono::Duration::days(since_days);
                    let (recon, rows) = reader::recon_at(&store, now, since);
                    println!(
                        "read {} events from {} streams since {}; {} clusters",
                        recon.evidence_count,
                        recon.streams.len(),
                        since.format("%Y-%m-%d"),
                        recon.clusters.len()
                    );
                    for s in &recon.streams {
                        println!("  {:<16} {:>5} in window", s.domain, s.events_in_window);
                    }
                    for c in recon.clusters.iter().take(top) {
                        println!(
                            "{} {:<15} {:>6.2}  {} [{} ev · {}]",
                            c.id,
                            c.kind.label(),
                            c.score,
                            c.summary,
                            c.evidence.len(),
                            c.provenances.join("+")
                        );
                    }
                    drop(rows);
                    if !dry_run {
                        let (_, applied, retry, extracted) =
                            reader::daily(&config, &store, now, since).await?;
                        println!("✓ wrote reader/daily/{}.json", now.format("%Y-%m-%d"));
                        let mut failed_modules = String::new();
                        match &extracted {
                            reader::ExtractorOutcome::Ran(run) if run.failed.is_empty() => {
                                println!("✓ extractors ran ({} tokens)", run.tokens);
                            }
                            reader::ExtractorOutcome::Ran(run) => {
                                failed_modules = run.failed.join(", ");
                                println!("✗ extractors failed: {failed_modules} ({} tokens)", run.tokens);
                            }
                            reader::ExtractorOutcome::Held(reason) => {
                                println!("extractors held ({reason}); the daemon tries again when it can finish");
                                jobs::report_outcome("extractors_held", reason);
                            }
                        }
                        for (slug, landed) in applied {
                            println!("✓ applied answers on {slug}:");
                            for l in landed {
                                println!("  {} {} {}", l.outcome, l.title, l.detail.unwrap_or_default());
                            }
                        }
                        if let Some(run) = retry {
                            println!("✓ retried the held weekly run {}: {} item(s)", run.week, run.items.len());
                        }
                        if !failed_modules.is_empty() {
                            jobs::report_failure("extractors_failed", &failed_modules);
                            anyhow::bail!("nightly extractors failed: {failed_modules}");
                        }
                    }
                }
                Some(cli::ReaderAction::Run { since_days, dry_run, force }) => {
                    let now = chrono::Utc::now();
                    if !dry_run && !force && let Some(until) = jobs::held_until("i-dream-reader-weekly", now) {
                        println!("held until {}; it runs then", until.with_timezone(&chrono::Local).format("%a %d %b %H:%M"));
                        jobs::report_outcome("held", &until.to_rfc3339());
                        return Ok(());
                    }
                    let since = now - chrono::Duration::days(since_days);
                    let run = reader::run_weekly(&config, &store, now, since, dry_run, force).await?;
                    if let Some(reason) = &run.held_by_gate {
                        println!("held by the usage gate ({reason}); the next daily recon retries within 48h");
                        jobs::report_outcome("held_by_gate", reason);
                        return Ok(());
                    }
                    if let Some(reason) = &run.skipped {
                        println!("skipped: {reason}; --force replaces a page that is still unanswered");
                        jobs::report_outcome("skipped", reason);
                        return Ok(());
                    }
                    let week = &run.week;
                    match run.outcome() {
                        reader::WeekOutcome::Page => jobs::report_outcome("produced", week),
                        reader::WeekOutcome::Quiet => jobs::report_outcome("no_page", &format!("{week}: nothing to review, no page")),
                        reader::WeekOutcome::Unnamed(n) => {
                            jobs::report_failure("no_page", &format!("{week}: no page, {n} problem(s) found and none named"))
                        }
                    }
                    println!(
                        "{}: {} cluster(s) forwarded, {} named, {} rejected, {} foreign id(s) dropped, {} token(s)",
                        run.week,
                        run.forwarded.len(),
                        run.named.items.len(),
                        run.named.rejected.len(),
                        run.named.dropped_ids,
                        run.tokens
                    );
                    for n in &run.items {
                        println!("  {} {:<16} {}", n.cluster, n.kind, n.title);
                    }
                    for r in &run.named.rejected {
                        println!("  rejected: {r}");
                    }
                    if let Some(url) = &run.page_url {
                        println!("✓ decision page {url}");
                    }
                }
                Some(cli::ReaderAction::Page { week }) => {
                    println!("✓ {}", reader::republish(&week)?);
                }
                Some(cli::ReaderAction::Apply { agree_all }) => {
                    let applied = reader::apply_answers_with(chrono::Utc::now(), agree_all)?;
                    if applied.is_empty() {
                        println!("no answered reader page");
                    }
                    for (slug, landed) in applied {
                        println!("✓ {slug}:");
                        for l in landed {
                            println!("  {} {} {}", l.outcome, l.title, l.detail.unwrap_or_default());
                        }
                    }
                }
                Some(cli::ReaderAction::Gate { action }) => {
                    use reader::gate;
                    let (dir, repo, now) = (gate::store_dir()?, gate::gcc_repo()?, chrono::Utc::now());
                    match action {
                        cli::GateAction::Propose {
                            title,
                            fix,
                            gate: hook,
                            test,
                            patch,
                            held_back,
                            caught_before,
                            caught_after,
                            clean,
                            wrong_before,
                            wrong_after,
                        } => {
                            let text = std::fs::read_to_string(&patch)
                                .with_context(|| format!("read {}", patch.display()))?;
                            let replay =
                                gate::Replay { held_back, caught_before, caught_after, clean, wrong_before, wrong_after };
                            let draft = gate::Draft { title, fix, gate: hook, test, replay };
                            let c = gate::propose(&dir, &repo, draft, &text, now)?;
                            println!("✓ stored {}; it goes on the next weekly page", c.id);
                            println!("  {}", gate::card(&c));
                        }
                        cli::GateAction::List => {
                            let all = gate::load_all(&dir);
                            if all.is_empty() {
                                println!("no gate change on file");
                            }
                            for c in all {
                                let note = match c.state.as_str() {
                                    "accepted" => format!("the owner said yes; build it with: i-dream reader gate build {}", c.id),
                                    "built" => format!("commit {}", c.commit.as_deref().unwrap_or("not recorded")),
                                    "proposed" => "waiting for the owner on the weekly page".to_string(),
                                    _ => String::new(),
                                };
                                println!("{}  {:<9} {}  {}", c.id, c.state, c.title, note);
                                if let Some(e) = c.last_error.as_deref().and_then(|e| e.lines().next()) {
                                    println!("    last build stopped: {e}");
                                }
                            }
                        }
                        cli::GateAction::Build { id } => {
                            let c = gate::build(&dir, &repo, &id, now)?;
                            println!(
                                "✓ built {}: {} changed, {} passed, commit {}",
                                c.id,
                                c.gate,
                                c.test,
                                c.commit.unwrap_or_default()
                            );
                        }
                    }
                }
                None => {
                    let v = reader::view();
                    if json {
                        println!("{}", serde_json::to_string_pretty(&v)?);
                    } else {
                        match &v.recon {
                            Some(r) => println!(
                                "latest recon {} · {} clusters · {} weekly run(s) · {} page(s) awaiting you",
                                r.at.format("%Y-%m-%d %H:%M"),
                                r.clusters.len(),
                                v.runs.len(),
                                v.state.pending_pages.len()
                            ),
                            None => println!("no recon yet: i-dream reader recon"),
                        }
                    }
                }
            }
        }

        Command::Relink { dry_run } => {
            use consolidation::reinforce;
            let config = config::Config::load(&cli.config)?;
            let store = store::Store::new(config.data_dir().clone())?;
            let patterns: Vec<modules::dreaming::ExtractedPattern> = store
                .read_json("dreams/patterns.json")
                .context("dreams/patterns.json is missing or unreadable")?;
            let mut assocs: Vec<modules::dreaming::Association> = store
                .read_json("dreams/associations.json")
                .context("dreams/associations.json is missing or unreadable")?;
            let (r, archived) = reinforce::relink(&patterns, &mut assocs);
            if r.refused {
                anyhow::bail!(
                    "refused: dreams/patterns.json reads as empty while {} association(s) still carry links; check the store before relinking",
                    assocs.len()
                );
            }
            let pct = |n: usize, d: usize| if d == 0 { 0.0 } else { 100.0 * n as f64 / d as f64 };
            println!(
                "links before: {} ({} dangling, {:.1}%)\nrelinked: {} · dropped: {} · associations archived: {}\nlinks after: {} (0 dangling) across {} association(s)",
                r.links_before,
                r.dangling_before,
                pct(r.dangling_before, r.links_before),
                r.relinked,
                r.dropped,
                r.archived,
                r.live_links,
                assocs.len()
            );
            if dry_run {
                println!("(dry run, nothing written)");
            } else if r.changed() {
                let now = chrono::Utc::now().to_rfc3339();
                for a in &archived {
                    store.append_jsonl(
                        reinforce::ASSOC_ARCHIVE,
                        &serde_json::json!({ "archived_at": now, "reason": "evidence gone", "association": a }),
                    )?;
                }
                store.write_json("dreams/associations.json", &assocs)?;
                println!("✓ wrote dreams/associations.json; archive at {}", reinforce::ASSOC_ARCHIVE);
            }
        }

        Command::Transcripts { json } => {
            let config = config::Config::load(&cli.config)?;
            let dir = config::expand_tilde(&config.ingestion.projects_dir);
            let files = transcript::scan_projects(&dir)?;
            let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
            for f in &files {
                *counts
                    .entry(transcript::classify(&f.path).label().to_string())
                    .or_default() += 1;
            }
            if json {
                println!(
                    "{}",
                    serde_json::json!({ "total": files.len(), "by_kind": counts })
                );
            } else {
                println!("{} transcripts", files.len());
                for (k, n) in &counts {
                    println!("  {k:<14} {n}");
                }
            }
        }

        Command::Curves => {
            let (doc, path) = curves::compute_and_persist()?;
            let top: Vec<String> = doc
                .slugs
                .iter()
                .take(3)
                .map(|s| format!("{} ×{} ({})", s.slug, s.total, s.trend))
                .collect();
            println!(
                "✓ Wrote {}\n  slugs: {} · events in {}w window: {}\n  top: {}",
                path.display(),
                doc.slugs.len(),
                doc.window_weeks,
                doc.events_in_window,
                if top.is_empty() {
                    "none".to_string()
                } else {
                    top.join(" · ")
                }
            );
        }

        Command::BriefProjects { cwd, prune } => {
            use modules::project_briefs::ProjectBriefsModule as Pbm;
            let config = config::Config::load(&cli.config)?;
            let store = store::Store::new(config.data_dir().clone())?;
            let pbm = Pbm::new(&config, &store);
            if prune {
                let gone = pbm.prune_unreachable(&pbm.project_cwds())?;
                println!("✓ Pruned {} brief(s)", gone.len());
                for id in gone {
                    println!("  {id}");
                }
                return Ok(());
            }
            let client = api::ClaudeClient::for_config(&config)?;
            if let Some(c) = cwd {
                let project_id = Pbm::encode_cwd(&c);
                let real = if c.starts_with('/') {
                    c.clone()
                } else {
                    Pbm::real_cwd_for(&project_id, &pbm.project_cwds())
                        .with_context(|| format!("{c} names no real project directory"))?
                };
                let (tokens, path) = pbm.generate_for_project(&client, &project_id, &real).await?;
                println!(
                    "✓ Brief written to {}\n  Tokens used: {tokens} · model {}",
                    path.display(),
                    config.budget.model
                );
            } else {
                let (count, total_tokens) = pbm.generate_all(&client).await?;
                println!(
                    "✓ Generated briefs for {count} projects\n  Total tokens: {total_tokens} · model {}",
                    config.budget.model
                );
            }
        }

        Command::Config { json, action } => match action {
            Some(cli::ConfigAction::Set { key, value }) => {
                let applies = settings::set(&cli.config, &key, &value)?;
                if json {
                    println!("{}", serde_json::json!({ "key": key, "value": value, "applies": applies.word() }));
                } else {
                    println!("{key} = {value} (takes effect: {})", applies.word());
                }
            }
            None => {
                let config = config::Config::load(&cli.config)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&settings::report(&config, &cli.config)?)?);
                } else {
                    println!("{}", toml::to_string_pretty(&config)?);
                }
            }
        },

        Command::SnapshotDiff {
            from,
            to,
            shift_threshold,
        } => {
            let config = config::Config::load(&cli.config)?;
            let store = store::Store::new(config.data_dir().clone())?;

            #[derive(serde::Deserialize)]
            struct Snap {
                ts: String,
                patterns: Vec<modules::dreaming::ExtractedPattern>,
                associations: Vec<modules::dreaming::Association>,
            }

            // Resolve a snapshot reference to a path. Bare timestamp →
            // dreams/snapshots/<ts>.json; full path → use as-is.
            let resolve = |s: &str| -> std::path::PathBuf {
                if std::path::Path::new(s).is_file() {
                    std::path::PathBuf::from(s)
                } else {
                    store.path(&format!("dreams/snapshots/{}.json", s))
                }
            };

            // If --from / --to omitted, list snapshots and pick the two
            // most recent (by filename, which is rfc3339-ish).
            let snaps_dir = store.path("dreams/snapshots");
            let mut all_snaps: Vec<std::path::PathBuf> = if snaps_dir.exists() {
                std::fs::read_dir(&snaps_dir)?
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().is_some_and(|e| e == "json"))
                    .collect()
            } else {
                Vec::new()
            };
            all_snaps.sort();

            let from_path = match from {
                Some(s) => resolve(&s),
                None => {
                    if all_snaps.len() < 2 {
                        anyhow::bail!(
                            "Need ≥2 snapshots in dreams/snapshots/ (found {}). Run `i-dream graph-metrics --snapshot` to create one.",
                            all_snaps.len()
                        );
                    }
                    all_snaps[all_snaps.len() - 2].clone()
                }
            };
            let to_path = match to {
                Some(s) => resolve(&s),
                None => {
                    if all_snaps.is_empty() {
                        anyhow::bail!("No snapshots in dreams/snapshots/.");
                    }
                    all_snaps[all_snaps.len() - 1].clone()
                }
            };
            if !from_path.exists() {
                anyhow::bail!("Snapshot not found: {}", from_path.display());
            }
            if !to_path.exists() {
                anyhow::bail!("Snapshot not found: {}", to_path.display());
            }

            let from_snap: Snap = serde_json::from_slice(&std::fs::read(&from_path)?)?;
            let to_snap: Snap = serde_json::from_slice(&std::fs::read(&to_path)?)?;

            // Build id→pattern lookups for both sides.
            let from_p: std::collections::HashMap<&str, &modules::dreaming::ExtractedPattern> =
                from_snap
                    .patterns
                    .iter()
                    .map(|p| (p.id.as_str(), p))
                    .collect();
            let to_p: std::collections::HashMap<&str, &modules::dreaming::ExtractedPattern> =
                to_snap
                    .patterns
                    .iter()
                    .map(|p| (p.id.as_str(), p))
                    .collect();
            let from_a: std::collections::HashSet<&str> = from_snap
                .associations
                .iter()
                .map(|a| a.id.as_str())
                .collect();
            let to_a: std::collections::HashSet<&str> =
                to_snap.associations.iter().map(|a| a.id.as_str()).collect();

            let added: Vec<_> = to_p
                .iter()
                .filter(|(id, _)| !from_p.contains_key(*id))
                .collect();
            let removed: Vec<_> = from_p
                .iter()
                .filter(|(id, _)| !to_p.contains_key(*id))
                .collect();
            let mut shifted: Vec<(&str, f64, f64)> = Vec::new();
            for (id, p_to) in &to_p {
                if let Some(p_from) = from_p.get(id) {
                    let delta = p_to.confidence - p_from.confidence;
                    if delta.abs() >= shift_threshold {
                        shifted.push((id, p_from.confidence, p_to.confidence));
                    }
                }
            }
            shifted.sort_by(|a, b| (b.2 - b.1).abs().partial_cmp(&(a.2 - a.1).abs()).unwrap());

            let added_a = to_a.difference(&from_a).count();
            let removed_a = from_a.difference(&to_a).count();

            println!("Snapshot diff");
            println!(
                "  from: {} ({})",
                from_path.file_name().unwrap_or_default().to_string_lossy(),
                from_snap.ts
            );
            println!(
                "  to:   {} ({})",
                to_path.file_name().unwrap_or_default().to_string_lossy(),
                to_snap.ts
            );
            println!();
            println!(
                "Patterns: +{} added · -{} removed · {} shifted (≥{:.2} confidence delta)",
                added.len(),
                removed.len(),
                shifted.len(),
                shift_threshold
            );
            println!("Associations: +{} added · -{} removed", added_a, removed_a);
            if !added.is_empty() {
                println!("\n+ Added patterns:");
                for (id, p) in added.iter().take(10) {
                    let snip = p.pattern.chars().take(72).collect::<String>();
                    println!(
                        "    [{:.2}] {} — {} ({})",
                        p.confidence,
                        p.category,
                        snip,
                        &id[..8.min(id.len())]
                    );
                }
                if added.len() > 10 {
                    println!("    … +{} more", added.len() - 10);
                }
            }
            if !removed.is_empty() {
                println!("\n- Removed patterns:");
                for (id, p) in removed.iter().take(10) {
                    let snip = p.pattern.chars().take(72).collect::<String>();
                    println!(
                        "    [{:.2}] {} — {} ({})",
                        p.confidence,
                        p.category,
                        snip,
                        &id[..8.min(id.len())]
                    );
                }
                if removed.len() > 10 {
                    println!("    … +{} more", removed.len() - 10);
                }
            }
            if !shifted.is_empty() {
                println!("\n~ Shifted patterns (top 10 by |Δconfidence|):");
                for (id, c_from, c_to) in shifted.iter().take(10) {
                    let p = to_p.get(id).copied();
                    let cat = p.map(|p| p.category.as_str()).unwrap_or("?");
                    let snip = p
                        .map(|p| p.pattern.chars().take(60).collect::<String>())
                        .unwrap_or_default();
                    println!(
                        "    {:.2} → {:.2}  ({:+.2})  {} — {}",
                        c_from,
                        c_to,
                        c_to - c_from,
                        cat,
                        snip
                    );
                }
            }
        }

        Command::Drift { threshold, json } => {
            use chrono::{DateTime, Duration, Utc};
            let config = config::Config::load(&cli.config)?;
            let store = store::Store::new(config.data_dir().clone())?;
            let patterns: Vec<modules::dreaming::ExtractedPattern> =
                store.read_json("dreams/patterns.json").unwrap_or_default();

            let now = Utc::now();
            let cutoff_recent = now - Duration::days(7);
            let cutoff_prior = now - Duration::days(14);

            // Group confidences by category for the two windows.
            let mut recent: std::collections::HashMap<&str, (f64, usize)> =
                std::collections::HashMap::new();
            let mut prior: std::collections::HashMap<&str, (f64, usize)> =
                std::collections::HashMap::new();
            for p in &patterns {
                let Ok(ts) = DateTime::parse_from_rfc3339(&p.last_seen) else {
                    continue;
                };
                let ts = ts.with_timezone(&Utc);
                let bucket: Option<&mut std::collections::HashMap<&str, (f64, usize)>> =
                    if ts >= cutoff_recent {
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

            let mut drifts: Vec<(String, f64, f64, f64, usize, usize)> = Vec::new(); // cat, prior_avg, recent_avg, rel_drop, n_prior, n_recent
            for (cat, (sum_p, n_p)) in &prior {
                if *n_p < 3 {
                    continue;
                } // Sample-size floor — noisy below 3.
                let prior_avg = sum_p / *n_p as f64;
                let (sum_r, n_r) = recent.get(cat).copied().unwrap_or((0.0, 0));
                if n_r < 3 {
                    continue;
                }
                let recent_avg = sum_r / n_r as f64;
                let rel_drop = (prior_avg - recent_avg) / prior_avg.max(1e-9);
                if rel_drop >= threshold {
                    drifts.push((cat.to_string(), prior_avg, recent_avg, rel_drop, *n_p, n_r));
                }
            }
            drifts.sort_by(|a, b| b.3.partial_cmp(&a.3).unwrap());

            if json {
                for (cat, prior_avg, recent_avg, rel_drop, np, nr) in &drifts {
                    let v = serde_json::json!({
                        "category": cat,
                        "prior_avg": prior_avg,
                        "recent_avg": recent_avg,
                        "relative_drop": rel_drop,
                        "n_prior": np, "n_recent": nr,
                    });
                    println!("{}", v);
                }
            } else if drifts.is_empty() {
                println!(
                    "No category-level drift detected (threshold: {:.0}% week-over-week drop, min sample size 3 per window).",
                    threshold * 100.0,
                );
            } else {
                println!(
                    "{} categor{} drifted ≥ {:.0}% week-over-week:",
                    drifts.len(),
                    if drifts.len() == 1 { "y" } else { "ies" },
                    threshold * 100.0,
                );
                for (cat, prior_avg, recent_avg, rel_drop, np, nr) in &drifts {
                    println!(
                        "  {:<20} {:.2} → {:.2}  ({:+.0}%)  n={}/{}",
                        cat,
                        prior_avg,
                        recent_avg,
                        -rel_drop * 100.0,
                        np,
                        nr,
                    );
                }
            }
        }

        Command::AutoIntentions {
            dry_run,
            min_confidence,
        } => {
            let config = config::Config::load(&cli.config)?;
            let store = store::Store::new(config.data_dir().clone())?;
            let mut associations: Vec<modules::dreaming::Association> = store
                .read_json("dreams/associations.json")
                .unwrap_or_default();
            let patterns: Vec<modules::dreaming::ExtractedPattern> =
                store.read_json("dreams/patterns.json").unwrap_or_default();
            let pm = modules::prospective::ProspectiveModule::new(&config, &store);
            let (created, skipped) = pm.auto_promote_associations(
                &mut associations,
                &patterns,
                min_confidence,
                dry_run,
            )?;
            // Persist mutated associations only if we actually wrote intentions.
            if !dry_run && created > 0 {
                store.write_json("dreams/associations.json", &associations)?;
            }
            println!(
                "{}D8 auto-intentions: {} created, {} skipped (threshold: confidence ≥ {:.2}, actionable ∧ promoted ∧ ¬dismissed ∧ ¬already-promoted).",
                if dry_run { "[dry-run] " } else { "" },
                created,
                skipped,
                min_confidence,
            );
        }

        Command::PrunePatterns {
            dry_run,
            max_confidence,
            days,
            restore,
        } => {
            use chrono::{DateTime, Duration, Utc};
            let config = config::Config::load(&cli.config)?;
            let store = store::Store::new(config.data_dir().clone())?;

            // --restore: merge a backup file's patterns back into patterns.json.
            // No-op if any restored id already exists (idempotent rescue).
            if let Some(backup_id) = restore {
                let backup_path = if std::path::Path::new(&backup_id).is_file() {
                    std::path::PathBuf::from(&backup_id)
                } else {
                    store.path(&format!("dreams/pruned/{}.json", backup_id))
                };
                if !backup_path.exists() {
                    anyhow::bail!("Backup not found: {}", backup_path.display());
                }
                let backup_bytes = std::fs::read(&backup_path)?;
                let pruned: Vec<modules::dreaming::ExtractedPattern> =
                    serde_json::from_slice(&backup_bytes)?;
                let mut current: Vec<modules::dreaming::ExtractedPattern> =
                    store.read_json("dreams/patterns.json").unwrap_or_default();
                let existing_ids: std::collections::HashSet<String> =
                    current.iter().map(|p| p.id.clone()).collect();
                let mut restored = 0usize;
                for p in pruned {
                    if !existing_ids.contains(&p.id) {
                        current.push(p);
                        restored += 1;
                    }
                }
                if !dry_run {
                    store.write_json("dreams/patterns.json", &current)?;
                }
                println!(
                    "{}Restored {restored} pattern(s) from {}\n  Total now: {}",
                    if dry_run { "[dry-run] " } else { "" },
                    backup_path.display(),
                    current.len(),
                );
                return Ok(());
            }

            // Normal pruning path.
            let all: Vec<modules::dreaming::ExtractedPattern> =
                store.read_json("dreams/patterns.json").unwrap_or_default();
            let cutoff = Utc::now() - Duration::days(days);
            let (to_prune, to_keep): (Vec<_>, Vec<_>) = all.into_iter().partition(|p| {
                if p.confidence >= max_confidence {
                    return false;
                }
                // Unparseable last_seen → treat as dormant (very old).
                let last_seen = DateTime::parse_from_rfc3339(&p.last_seen)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or(cutoff - Duration::days(1));
                last_seen < cutoff
            });

            if to_prune.is_empty() {
                println!(
                    "Nothing to prune. {} patterns kept (threshold: confidence < {:.2} AND last_seen > {} days old).",
                    to_keep.len(),
                    max_confidence,
                    days,
                );
                return Ok(());
            }

            // Always write a backup before mutating patterns.json. Backup
            // path is timestamped so successive prunes don't overwrite.
            let stamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
            let backup_rel = format!("dreams/pruned/{}.json", stamp);
            let backup_path = store.path(&backup_rel);
            if !dry_run {
                if let Some(parent) = backup_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                store.write_json(&backup_rel, &to_prune)?;
                store.write_json("dreams/patterns.json", &to_keep)?;
            }

            println!(
                "{}Pruned {} pattern(s) (kept {}).\n  Backup: {}\n  Restore: i-dream prune-patterns --restore {}",
                if dry_run { "[dry-run] " } else { "" },
                to_prune.len(),
                to_keep.len(),
                backup_path.display(),
                stamp,
            );
            // Show the lowest-confidence prunees so the user can sanity-check.
            let mut preview: Vec<_> = to_prune.iter().collect();
            preview.sort_by(|a, b| a.confidence.partial_cmp(&b.confidence).unwrap());
            for p in preview.iter().take(5) {
                let snippet = p.pattern.chars().take(72).collect::<String>();
                println!("    [{:.2}] {} — {}", p.confidence, p.category, snippet);
            }
            if preview.len() > 5 {
                println!("    … +{} more", preview.len() - 5);
            }
        }

        Command::Prune {
            dry_run,
            keep_events,
            keep_activity,
            keep_signals,
            keep_journal,
        } => {
            let config = config::Config::load(&cli.config)?;
            let store = store::Store::new(config.data_dir().clone())?;

            let targets = [
                ("logs/events.jsonl", keep_events, "hook events"),
                ("metacog/activity.jsonl", keep_activity, "metacog activity"),
                ("logs/signals.jsonl", keep_signals, "signals"),
                ("dreams/journal.jsonl", keep_journal, "dream journal"),
            ];

            let mut total_removed = 0usize;
            for (path, keep, label) in &targets {
                let current = store.count_jsonl(path)?;
                let would_remove = current.saturating_sub(*keep);
                if dry_run {
                    println!("[dry-run] {label}: {current} entries → would remove {would_remove}");
                } else {
                    let removed = store.prune_jsonl(path, *keep)?;
                    println!(
                        "{label}: removed {removed} of {current} entries ({} remain)",
                        current - removed
                    );
                    total_removed += removed;
                }
            }

            if !dry_run {
                println!("\nTotal entries removed: {total_removed}");
            }
        }
    }

    Ok(())
}
