import Foundation

// The one record. Every number, name and age on every surface comes from a
// `Record`, and a `Record` comes only from the two contract documents plus
// the clock and the owner's last look. No view computes a count of its own:
// a total is derived here from its rows, and `checks` re-derives it a second
// way so a mismatch shows up as a failed check instead of two surfaces
// quietly disagreeing.

enum Pane: String, CaseIterable, Identifiable {
    case flow, ledger, patterns, reader, landing, changes, proposals, hints, intentions, insights, sessions, evidence, gates, runs, settings
    var id: String { rawValue }
    var title: String {
        switch self {
        case .flow: "Flow"
        case .ledger: "Ledger"
        case .patterns: "Patterns"
        case .reader: "Reader"
        case .landing: "Landing"
        case .changes: "Changes"
        case .proposals: "Proposals"
        case .hints: "Hints and nudges"
        case .intentions: "Intentions"
        case .insights: "Insights"
        case .sessions: "Sessions"
        case .evidence: "Evidence"
        case .gates: "Armed gates"
        case .runs: "Cycles and runs"
        case .settings: "Settings"
        }
    }
    var icon: String {
        switch self {
        case .flow: "moon.zzz"
        case .ledger: "antenna.radiowaves.left.and.right"
        case .patterns: "point.3.connected.trianglepath.dotted"
        case .reader: "text.magnifyingglass"
        case .landing: "tray.and.arrow.down"
        case .changes: "clock.arrow.circlepath"
        case .proposals: "doc.text"
        case .hints: "lightbulb"
        case .intentions: "bell"
        case .insights: "sparkles"
        case .sessions: "bubble.left.and.bubble.right"
        case .evidence: "list.bullet.rectangle"
        case .gates: "lock.shield"
        case .runs: "clock"
        case .settings: "slider.horizontal.3"
        }
    }
}

/// What a pane should focus on when a dive opens it.
enum Scope: Equatable {
    case none
    case source(String)
    case sourceState(Health)
    case pattern(String)
    case run(String)
    case cluster(String)
    case slug(String)
    case landingGroup(String)
    /// One row of a list home, opened.
    case item(String)
}

struct Dive: Equatable { var pane: Pane; var scope: Scope = .none }

/// The reading a source or a cycle is in. `idle` means it ran and produced
/// nothing; `retired` means a ruling took its consumer away, so it counts
/// toward nothing.
enum Health: String, CaseIterable {
    case fresh, stale, dead, idle, retired
    var word: String { rawValue }
    var icon: String {
        switch self {
        case .fresh: "checkmark.circle"
        case .stale: "clock.badge.exclamationmark"
        case .dead: "xmark.octagon"
        case .idle: "minus.circle"
        case .retired: "archivebox"
        }
    }
}

enum Sev { case ok, wait, warn, bad, none }

/// One input stream: a lane the daemon measures, a domain the reader reads,
/// or both under one name.
struct Source: Identifiable {
    var id: String
    var icon: String
    var health: Health
    var reason: String
    var consumer: String
    var writtenAge: TimeInterval?
    var readAge: TimeInterval?
    var cadence: TimeInterval?
    var events: Int?
    var path: String?
    var fix: String?
    var isLane: Bool
    var isDomain: Bool

    /// A row older than twice its cadence renders dim (docs/30 §3.1).
    var dim: Bool {
        guard let c = cadence, c > 0, let w = writtenAge else { return false }
        return w > 2 * c
    }
    /// i-dream has stopped reading it. A source nobody writes to is only quiet.
    var notRead = false
}

/// A row in the dropdown's You, System or Quiet group. Every row is a dive.
struct Row: Identifiable {
    var id: String
    var icon: String
    var title: String
    var detail: String
    var sev: Sev
    var age: TimeInterval?
    var ageNote: String?
    var action: String?
    var url: URL?
    var dive: Dive
    var dim = false
    /// What was measured, shown on a hover. The row itself says the issue and where to look.
    var fact: String? = nil
    /// What the headline's hover says in place of a fact that carries a code.
    var brief: String? = nil
}

/// One scheduled job: what it does, when it last ran, when it runs next.
struct JobRow: Identifiable {
    var id: String { name }
    var name: String
    var title: String
    var what: String
    var next: Date?
    /// Set while the job is delayed; it runs at this time instead.
    var held: Date?
    var lastRun: Date?
    var lastFailed: Bool
    /// The run failed only in jobs that are not i-dream's: worth a look, not a fault here.
    var failedOutside = false
    /// Why the last run stood down without doing the work, in plain words.
    var lastSkip: String? = nil
    var delayable: Bool
    /// What the scheduler runs, headless.
    var command: String
    /// The same work as a command to paste into a terminal and watch.
    var manual: String?
    var manualNote: String?
    var running: Bool
    var logTail: [String]
    var logPath: String
    var logLines: [String] { logTail.filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty } }
    /// The last line of the log that names an error, without its time stamp.
    var errorLine: String? {
        func has(_ l: String, _ re: String) -> Bool { l.range(of: re, options: .regularExpression) != nil }
        let line = logLines.last { has($0, #"\b(ERROR|panicked)\b"#) }
            ?? logLines.last { has($0, #"\b(error|failed)\b"#) && !has($0, #"\b(WARN|INFO|DEBUG)\b"#) }
        return line?.replacingOccurrences(of: #"^\s*\[?\d{4}-\d\d-\d\d[T ][\d:.]+(Z|[+-]\d\d:?\d\d)?\]?\s*"#, with: "", options: .regularExpression)
    }
    /// "gcc-cron" when the shared scheduler runs the job. launchd then reports
    /// it not loaded, which is expected and does not mean it is off.
    var runner: String? = nil
    var launchdLoaded = false
    /// False when the gcc-schedule registry has the job paused.
    var enabled = true

    /// Whether the job is scheduled to run: not paused in the registry, and
    /// under the shared scheduler or loaded in launchd.
    var on: Bool { enabled && (runner != nil || launchdLoaded) }

    /// Every job here spends model tokens, so running one early asks first and
    /// says what it costs.
    var asksFirst: Bool { name.hasSuffix("reader-weekly") || name.hasSuffix("audit-monthly") || name.hasSuffix("reader-daily") || isDailyRun }

    /// One of the gcc daily run's slots, which now start i-dream's jobs.
    var isDailyRun: Bool { name.hasPrefix("gcc-daily") || name == "gcc-tuesday" }

    /// What running a review early does and what it costs, in the owner's terms.
    var runEarlyWarning: String { runEarlyWarning(tuesday: Calendar.current.component(.weekday, from: Date()) == 3) }

    func runEarlyWarning(tuesday: Bool) -> String {
        if name.hasSuffix("audit-monthly") {
            return "Raises the monthly audit card now, even outside the first week. Nothing spends until you start it from the card; the audit itself is an Opus session that costs about $10 to $20 of your Claude usage."
        }
        if isDailyRun {
            let daily = "i-dream's read takes about 45,000 to 70,000 tokens of your Claude usage. Triage and the mistake review add to that."
            let cost = name != "gcc-tuesday" ? daily : tuesday
                ? "The weekly page and the review cost about $1 and $5.50 of your Claude usage. The review alone takes about 490,000 tokens."
                : "Off Tuesdays this is only the daily jobs. \(daily)"
            return "Runs what is still owed and skips what is done. \(cost) Over your weekly limit, those jobs wait."
        }
        if name.hasSuffix("reader-daily") {
            return "Starts the daily recon now. It runs the paid pattern extractors, and a run has measured 47,000 to 67,000 tokens of your Claude usage."
        }
        return "Starts the weekly review now: a few Sonnet calls plus the brief refresh, 73,463 tokens of your Claude usage in the run of 2026-11-02, then up to seven findings on a page that waits on you."
    }
}

struct Finding: Identifiable {
    var id: String { cluster + week }
    var week: String
    var cluster: String
    var kind: String
    var title: String
    var why: String
    var evidenceIds: [String]
    var target: String?
    var change: String?
    var key: String?
    var joinedDomains: [String]
    var outcome: String?
    /// Where the proposal stands in the backlog (open, done, rejected,
    /// superseded) when the answer filed one; nil when none was filed or the
    /// backlog could not be read.
    var proposalStatus: String? = nil
    var pageURL: URL?
    var pageSlug: String?
    var awaiting: Bool
}

/// What a landed answer is called on a row. A filed proposal says where it
/// stands, because "filed" alone reads as unbuilt long after it is done.
func landingWord(_ outcome: String, status: String?) -> String {
    guard let status, ["filed", "already-filed"].contains(outcome) else { return outcomeWord(outcome) }
    return "proposal \(status)"
}

/// An outcome as the reader wrote it, in a person's words.
func outcomeWord(_ outcome: String) -> String {
    switch outcome {
    case "recheck-closed": "still closed"
    case "recheck-reopened": "opened again"
    case "recheck-failed": "not checked"
    case "triage-kept": "kept in the backlog"
    case "triage-rejected": "dropped from the backlog"
    case "triage-done": "marked done"
    case "triage-failed": "not applied"
    case "already-filed": "already filed"
    default: outcome.replacingOccurrences(of: "-", with: " ")
    }
}

/// What kind of finding it is, in a person's words.
func findingKind(_ kind: String) -> String {
    switch kind {
    case "structural-need": "needs a mechanism"
    case "repeat": "came back"
    case "drift": "getting worse"
    default: kind.replacingOccurrences(of: "-", with: " ")
    }
}

/// Green once a fix is in place, amber while the proposal is still open, grey
/// when nothing was built: declined, only noted, turned down or replaced.
func landingSev(_ outcome: String, status: String?) -> Sev {
    guard ["filed", "already-filed"].contains(outcome) else { return outcome == "armed" ? .ok : .none }
    switch status {
    case "done": return .ok
    case "open": return .wait
    case nil: return .ok
    default: return .none
    }
}

struct Effect: Identifiable {
    var id: String { slug }
    var slug: String
    var total: Int
    var last7: Int
    var prior7: Int
    var delta: Int
    var last: Date?
    /// The landing this movement is credited to, or nil: unattributed.
    var landing: String?
    /// A landing too recent for this week's count to reflect it.
    var recentLanding: String?
    var finding: String?
    var gateCandidate: Bool
}

/// One full cycle's counts from the journal, for re-aggregating a range.
struct StatusCycleFields {
    var at: Date
    var sessions: Int
    var patterns: Int
    var associations: Int
    var insights: Int
    var tokens: Int
}

struct CycleMark: Identifiable {
    var id: String
    var at: Date
    var depth: Double
    var produced: Bool
    var kind: String
    var lines: [String]
    var dive: Dive?
}

struct PatternNode: Identifiable {
    var id: String
    var text: String
    var category: String
    var valence: String
    var strength: Double
    var confidence: Double
    var rank: Int
    var occurrences: Int
    var lastSeen: Date?
    var last7: Int
    var prior7: Int
    var links: [String]
    var firstSeen: Date?
    var projects: Int
    /// New: first seen this week. Worsening or reinforced: it recurred this
    /// week more than the week before, which needs a week before to compare.
    var trend: String {
        if prior7 == 0 && last7 > 0 && occurrences <= last7 { return "new" }
        if last7 > prior7 { return valence == "negative" ? "worsening" : "reinforced" }
        if last7 < prior7 { return "easing" }
        return last7 == 0 ? "quiet" : "steady"
    }
}

struct Since {
    var first: Bool
    var ago: TimeInterval
    var newClusters: Int
    var newLanded: Int
    var newAwaiting: Int
    var movedEffects: Int
    var newRun: Bool
    /// Each change in plain words with its cause; its count is the menu bar number.
    var changes: [Change] = []
    var unseen: [Change] { changes.filter(\.counts) }
    var anything: Bool { newClusters + newLanded + newAwaiting + movedEffects > 0 || newRun || !changes.isEmpty }
}

/// One thing that changed since the owner last looked, said with what caused
/// it, and where to go to see it. Kept in the Changes history, so it stores
/// plain values rather than a `Dive`.
struct Change: Identifiable, Codable, Equatable {
    /// Stable across reads, so the history keeps one row per change.
    var id: String
    var kind: String
    var text: String
    var cause: String
    var seen: Date
    var pane: String
    var scopeKind: String?
    var scopeValue: String?

    var dive: Dive {
        let p = Pane(rawValue: pane) ?? .flow
        switch (scopeKind, scopeValue) {
        case ("slug", let v?): return Dive(pane: p, scope: .slug(v))
        case ("cluster", let v?): return Dive(pane: p, scope: .cluster(v))
        case ("run", let v?): return Dive(pane: p, scope: .run(v))
        default: return Dive(pane: p)
        }
    }
    /// Whether it counts toward the menu bar number. Uncredited moves are the
    /// 7-day window sliding: kept in the history, never counted.
    var counts: Bool { !id.hasPrefix("effects:") }
    var kindWord: String {
        switch kind {
        case "hint": "went live"
        case "proposal": "proposal"
        case "job": "job failed"
        case "run": "weekly run"
        case "recon": "recon"
        case "landed": "landed"
        case "awaiting": "for you"
        case "effect": "moved"
        default: kind
        }
    }
}

/// The owner's last look, stored locally so "since you last looked" is real.
struct LastLook: Codable {
    var at: Date
    var clusterIds: [String]
    var landed: Int
    var awaitingItems: Int
    var week: String?
    var slugLast7: [String: Int]
    /// Optional so a last look saved by an older build still decodes; a
    /// missing baseline reports no change of that kind rather than all of them.
    var liveIds: [String]? = nil
    var proposalStatus: [String: String]? = nil
}

struct Record {
    var now: Date
    var fetchedAt: Date
    var daemonRunning: Bool
    var daemonWord: String
    var version: String
    var lastCycle: Date?
    var lastProductive: Date?
    var idleNow: Bool
    var totalCycles: Int?
    var sources: [Source]
    var retired: [Source]
    var findings: [Finding]
    var noiseNamed: Int
    var reconClusters: [ReaderDoc.Cluster]
    var reconAt: Date?
    var reconSince: Date?
    var evidenceCount: Int
    var runs: [ReaderDoc.Run]
    var landed: [ReaderDoc.Landed]
    var awaitingPages: [(slug: String, url: URL?, items: Int, at: Date?, week: String?)]
    var awaitingItems: Int
    var effects: [Effect]
    var interventions: StatusDoc.Interventions
    var queueDepth: Int
    var logErrors: Int
    var logWarns: Int
    var logFile: String?
    /// Today's daemon errors as a row, when there are any.
    var logRow: Row? = nil
    var weeklyHeldSince: Date?
    /// Set when the weekly review failed or has not produced a page in 8 days.
    var weeklyBroken: (title: String, detail: String, at: Date?, brief: String?)? = nil
    /// Set while the owner has i-dream paused: "until Thu 14:00", the rule, or empty.
    var paused: String? = nil
    /// i-dream's scheduled jobs, soonest next run first.
    var jobs: [JobRow] = []
    /// i-dream's source changed after the installed build: someone is working on it.
    var sourceAhead = false
    /// Atone recordings per ISO week, oldest first.
    var atoneWeeks: [StatusDoc.AtoneWeek] = []
    /// When failing outcomes are next re-judged: the daily reader run. Saying
    /// when keeps a red row from reading as a chore for the owner.
    var nextRecheck: Date? {
        jobs.first { $0.name.hasSuffix("reader-daily") || $0.isDailyRun }.flatMap { $0.held ?? $0.next }
    }

    /// Fixes built long enough ago to judge, and how many saw their mistake recorded less.
    var fixes: (judged: Int, dropped: Int) = (0, 0)
    /// Judged fixes whose mistake is back at its old rate, or never dropped.
    var fixesLost = 0
    /// The same test on mistakes without a fix.
    var unfixed: (judged: Int, dropped: Int) = (0, 0)
    /// i-dream's own jobs inside the gcc daily run, newest try of each.
    var ownRuns: [StatusDoc.DailyRun.Job] = []

    /// Did the fixes work? Mistakes fall back without help, so a drop only
    /// counts for a fix when it beats the mistakes that had none.
    var fixVerdict: (word: String, detail: String, sev: Sev) {
        guard fixes.judged > 0 else { return ("No fix to judge yet", "judged two weeks after each is built", .none) }
        let fixed = "Fixed: \(fixes.dropped) of \(fixes.judged) came up less"
        if fixesLost * 2 > fixes.judged { return ("Most fixes did not last", fixed, .warn) }
        guard unfixed.judged > 0 else { return ("Too early to tell", fixed, .none) }
        let gain = Double(fixes.dropped) / Double(fixes.judged) - Double(unfixed.dropped) / Double(unfixed.judged)
        let detail = "\(fixed). Unfixed: \(unfixed.dropped) of \(unfixed.judged)"
        return gain >= 0.15 ? ("Fixes are working", detail, .ok) : gain <= -0.15 ? ("Fixes are not working", detail, .warn) : ("No clear effect yet", detail, .none)
    }

    /// The verdict in two or three words, for under a number.
    var fixBrief: String {
        guard fixes.judged > 0, unfixed.judged > 0 else { return "too early" }
        switch fixVerdict.sev { case .ok: return "working"; case .warn: return "not working"; default: return "no clear gain" }
    }

    /// What the weekly moves count, for places too small for the week-by-week chart.
    var recordingShort: String {
        guard let lo = atoneWeeks.map(\.count).min(), let hi = atoneWeeks.map(\.count).max() else {
            return "weekly moves count atone recordings, not mistakes"
        }
        return "atone recordings swing from \(lo) to \(hi) a week on their own"
    }
    var cycles: [CycleMark]
    var cycleFields: [StatusCycleFields]
    var cycleWindowDays: Int
    var patterns: [PatternNode]
    var patternTotal: Int
    var patternsByCategory: [String: Int]
    var associations: [StatusDoc.Association]
    var evidence: [String: ReaderDoc.Evidence]
    var you: [Row]
    var system: [Row]
    var quiet: [Row]
    var since: Since
    var checks: [String]
    /// Pipeline outcome rows from `verify --json`; nil when that feed was unavailable.
    var outcomes: [VerifyDoc.Check]? = nil

    // Derived totals, each from its rows.
    var live: [Source] { sources }
    var eventsTotal: Int { sources.compactMap(\.events).reduce(0, +) }
    func count(_ h: Health) -> Int { sources.filter { $0.health == h }.count }
    var dead: [Source] { sources.filter { $0.health == .dead } }
    var improving: [Effect] { effects.filter { $0.delta < 0 } }
    var worsening: [Effect] { effects.filter { $0.delta > 0 } }
    var hoursSinceProductive: Double? { lastProductive.map { now.timeIntervalSince($0) / 3600 } }
    var filed: [ReaderDoc.Landed] { landed.filter { ["filed", "already-filed"].contains($0.outcome) } }
    var armed: [ReaderDoc.Landed] { landed.filter { $0.outcome == "armed" } }
    /// The filed proposals by where each stands, in the order a reader cares:
    /// done first, then open, then the two ways a proposal ends unbuilt.
    var filedByStatus: [(status: String, count: Int)] {
        let counts = Dictionary(grouping: filed, by: { $0.proposal_status ?? "status unknown" }).mapValues(\.count)
        let order = ["done", "open", "rejected", "superseded", "status unknown"]
        let known = order.compactMap { s in counts[s].map { (status: s, count: $0) } }
        let extra = counts.keys.filter { !order.contains($0) }.sorted().map { (status: $0, count: counts[$0]!) }
        return known + extra
    }
    /// "16 done · 7 open · 4 rejected", or empty when nothing was filed.
    var filedStatusLine: String { filedByStatus.map { "\($0.count) \($0.status)" }.joined(separator: " · ") }
    /// Everything that says how i-dream is doing (the headline, the menu bar dot, the
    /// widget) counts these rows, so two of them can never disagree.
    var broken: Int { system.filter { $0.sev == .bad }.count }
    var failingOutcomes: [VerifyDoc.Check] { (outcomes ?? []).filter { $0.verdict == "fail" } }
    /// The failing checks that mean i-dream no longer does its job. The rest are chores and weak results.
    var stoppedOutcomes: [VerifyDoc.Check] { failingOutcomes.filter { $0.meaning == "stopped" } }
    var statusSev: Sev { broken > 0 ? .bad : awaitingItems > 0 ? .wait : .none }
}

func plural(_ n: Int, _ noun: String) -> String { "\(n) \(noun)\(n == 1 ? "" : "s")" }

// MARK: - icons for every named thing (docs/30 §6)

func domainIcon(_ name: String) -> String {
    switch name {
    case "atone": "exclamationmark.triangle"
    case "affirm": "hand.thumbsup"
    case "pins", "pinned": "pin"
    case "memory-domain": "brain"
    case "sessions-domain", "transcripts": "terminal"
    case "codex-sessions": "chevron.left.forwardslash.chevron.right"
    case "ipc", "claude-ipc": "arrow.left.arrow.right"
    case "proposals": "lightbulb"
    case "claude-audit": "checkmark.shield"
    case "checkpoints": "flag"
    case "skill-usage": "bolt"
    case "signals": "antenna.radiowaves.left.and.right"
    case "ingest-queue": "tray.full"
    case "valence": "heart.text.square"
    case "metacog": "brain.head.profile"
    case "traces": "list.bullet.rectangle"
    case "snapshots": "camera"
    case "feedback": "bubble.left"
    default: "circle.dashed"
    }
}

/// An input stream as a person would call it, for a line that names one.
func sourceWord(_ id: String) -> String {
    switch id {
    case "ingest-queue": "Queue"
    case "atone": "Mistake log"
    case "affirm": "Praise log"
    case "claude-ipc": "Session messages"
    case "sessions-domain": "Sessions"
    case "memory-domain": "Memory"
    case "pinned": "Pins"
    case "metacog": "Metacognition"
    default: id.prefix(1).uppercased() + id.dropFirst().replacingOccurrences(of: "-", with: " ")
    }
}

func findingIcon(_ kind: String) -> String {
    switch kind {
    case "repeat": "arrow.2.squarepath"
    case "structural-need": "hammer"
    case "drift": "wind"
    case "noise": "waveform.slash"
    case "session-cluster": "terminal"
    case "path-hotspot": "doc.text.magnifyingglass"
    default: "sparkles"
    }
}

func landingIcon(_ outcome: String?) -> String {
    switch outcome {
    case "filed", "already-filed": "tray.and.arrow.down"
    case "armed": "lock.shield"
    case "declined": "xmark.circle"
    case "noted": "note.text"
    default: "doc.text"
    }
}

/// The lane name and the domain name for the same stream differ in two places.
private let laneToDomain = ["ipc": "claude-ipc", "pins": "pinned"]

// MARK: - building the record

enum RecordBuilder {
    static func build(status s: StatusDoc, reader r: ReaderDoc, now: Date, fetchedAt: Date, lastLook: LastLook?, verify: VerifyDoc? = nil) -> Record {
        // Sources: lanes and domains joined by name.
        var byName: [String: Source] = [:]
        var order: [String] = []
        let streamPath = Dictionary(r.state.streams.map { ($0.domain, $0.path ?? "") }, uniquingKeysWith: { a, _ in a })
        for l in s.lanes.lanes {
            let name = laneToDomain[l.lane] ?? l.lane
            let health: Health
            if l.consumer_state == "retired" { health = .retired }
            else if l.status == "red" { health = .dead }
            else if l.status == "yellow" { health = .stale }
            else { health = .fresh }
            // Red covers two things: i-dream not reading it, and nobody writing to it. Only the first is a fault.
            let notRead = health == .dead && ["never", "stale"].contains(l.consumer_state)
            byName[name] = Source(
                id: name, icon: domainIcon(name), health: health, reason: l.reason,
                consumer: l.consumer == "" ? l.consumer_state : "\(l.consumer) (\(l.consumer_state))",
                writtenAge: l.producer_age_s, readAge: l.consumer_age_s,
                cadence: l.consumer_state == "on-demand" ? nil : l.cadence_hours * 3600, events: nil, path: streamPath[name],
                fix: health == .dead || health == .stale ? fixHint(l) : nil, isLane: true, isDomain: false, notRead: notRead)
            order.append(name)
        }
        let reconAge = parseDate(r.state.last_recon).map { now.timeIntervalSince($0) }
        for d in s.domains {
            let written = parseDate(d.newest).map { now.timeIntervalSince($0) }
            if var src = byName[d.name] {
                src.events = d.events_in_window
                src.isDomain = true
                if src.writtenAge == nil { src.writtenAge = written }
                if d.events_in_window == 0, src.health == .fresh {
                    src.health = .idle
                    src.reason += " · no events in the reader's window"
                }
                byName[d.name] = src
            } else {
                let idle = d.events_in_window == 0
                byName[d.name] = Source(
                    id: d.name, icon: domainIcon(d.name), health: idle ? .idle : .fresh,
                    reason: idle ? "no events in the reader's window" : "\(d.events_in_window) events in the reader's window",
                    consumer: "i-dream reader (daily recon)", writtenAge: written, readAge: reconAge,
                    cadence: nil, events: d.events_in_window, path: streamPath[d.name], fix: nil,
                    isLane: false, isDomain: true)
                order.append(d.name)
            }
        }
        let all = order.compactMap { byName[$0] }
        let sources = all.filter { $0.health != .retired }
        let retired = all.filter { $0.health == .retired }

        // Findings: the named items of every weekly run, joined to their cluster.
        var clusters: [String: ReaderDoc.Cluster] = [:]
        for c in (r.recon?.clusters ?? []) + r.runs.flatMap(\.forwarded) where clusters[c.id] == nil { clusters[c.id] = c }
        let pending = Set(r.state.pending_pages)
        var findings: [Finding] = []
        var noiseNamed = 0
        for run in r.runs {
            let landedBy = Dictionary(run.landed.map { ($0.cluster, $0.outcome) }, uniquingKeysWith: { a, _ in a })
            let statusBy = Dictionary(run.landed.compactMap { l in l.proposal_status.map { (l.cluster, $0) } }, uniquingKeysWith: { a, _ in a })
            for n in run.named.items {
                if n.kind == "noise" { if run.week == r.runs.first?.week { noiseNamed += 1 }; continue }
                let c = clusters[n.cluster]
                let onPage = run.items.contains { $0.cluster == n.cluster }
                let awaiting = onPage && run.page_slug.map { pending.contains($0) } == true && landedBy[n.cluster] == nil
                findings.append(Finding(
                    week: run.week, cluster: n.cluster, kind: n.kind, title: n.title, why: n.why,
                    evidenceIds: n.evidence_ids, target: n.proposal?.target, change: n.proposal?.change,
                    key: c?.key, joinedDomains: c?.domains ?? [], outcome: landedBy[n.cluster],
                    proposalStatus: statusBy[n.cluster],
                    pageURL: run.page_url.flatMap(URL.init(string:)), pageSlug: run.page_slug, awaiting: awaiting))
            }
        }
        let landed = r.runs.flatMap(\.landed)

        // Awaiting pages and how many items each carries.
        var awaitingPages: [(slug: String, url: URL?, items: Int, at: Date?, week: String?)] = []
        for p in s.reader.awaiting {
            let run = r.runs.first { $0.page_slug == p.slug }
            awaitingPages.append((p.slug, URL(string: p.url), run?.items.count ?? 0, parseDate(run?.at), run?.week))
        }
        let awaitingItems = awaitingPages.map(\.items).reduce(0, +)

        // Effects: each slug's 7-day movement. It is credited to a landing only
        // when the fix is in place (a hook armed, or a filed proposal now done)
        // and landed at least seven days ago, so the week measured comes after.
        // A proposal that is only filed has changed nothing yet.
        let landedKinds: Set<String> = ["filed", "already-filed", "armed"]
        let landedAt = Dictionary(landed.map { ($0.cluster, parseDate($0.ts)) }, uniquingKeysWith: { a, _ in a })
        let proposalStatus = Dictionary(landed.compactMap { l in l.proposal_status.map { (l.cluster, $0) } },
                                        uniquingKeysWith: { a, _ in a })
        let effects: [Effect] = s.reflect.map { sl in
            let f = findings.first { $0.key == sl.slug }
            var landing: String?, recent: String?
            if let fd = f, let o = fd.outcome, landedKinds.contains(o) {
                let at = landedAt[fd.cluster] ?? nil
                let status = proposalStatus[fd.cluster]
                let inPlace = o == "armed" || status == "done"
                if !inPlace { recent = "proposal \(status ?? "status unknown"), nothing built yet, not credited" }
                else if let at, now.timeIntervalSince(at) >= 7 * 86400 {
                    let fix = "\(o == "armed" ? "armed" : "built"): \(fd.title)"
                    // Only a mistake that came up less can be a credit to its fix.
                    if sl.delta7 < 0 { landing = fix } else { recent = fix + (sl.delta7 > 0 ? ", up since" : ", no change") }
                }
                else { recent = "\(outcomeWord(o)) \(ageText(at.map { now.timeIntervalSince($0) })) ago, too soon to tell" }
            }
            return Effect(slug: sl.slug, total: sl.total, last7: sl.last7, prior7: sl.prior7, delta: sl.delta7,
                          last: parseDate(sl.last), landing: landing, recentLanding: recent, finding: f?.id,
                          // One recording is not a trend, and a mistake whose fix is in place has its gate.
                          gateCandidate: sl.delta7 > 0 && sl.last7 > 1 && sl.total > 20 && landing == nil && recent == nil)
        }

        // Cycles for the hypnogram: full cycles from the journal, the latest
        // idle consolidation, and the reader's runs.
        var marks: [CycleMark] = s.cycles.recent.compactMap { c in
            guard let at = parseDate(c.ts) else { return nil }
            let depth: Double = !c.produced ? (c.sessions > 0 ? 1 : 0.4) : (c.associations > 0 || c.insights > 0 ? 2 : 1)
            return CycleMark(
                id: c.cycle_id.isEmpty ? c.ts : c.cycle_id, at: at, depth: depth, produced: c.produced, kind: "cycle",
                lines: [
                    "ingest     \(plural(c.sessions, "session")) read",
                    "extract    \(plural(c.patterns, "pattern")) · \(plural(c.associations, "association")) · \(plural(c.insights, "insight"))",
                    "spend      \(c.tokens.formatted()) tokens",
                    c.produced ? "verdict    produced" : "verdict    idle: ran, produced nothing",
                ], dive: nil)
        }
        let lastProductive = parseDate(s.cycles.last_productive)
        let lastCycle = parseDate(s.state?.last_consolidation)
        if let lc = lastCycle, !marks.contains(where: { abs($0.at.timeIntervalSince(lc)) < 120 }) {
            marks.append(CycleMark(id: "consolidation", at: lc, depth: 0.4, produced: false, kind: "consolidation",
                                   lines: ["result         nothing new to learn from",
                                           "work           housekeeping only, no model call"],
                                   dive: nil))
        }
        for run in r.runs {
            guard let at = parseDate(run.at) else { continue }
            marks.append(CycleMark(
                id: "run-" + run.week, at: at, depth: 3, produced: !run.items.isEmpty, kind: "reader",
                lines: [
                    "join       \(plural(run.forwarded.count, "cluster")) forwarded to naming",
                    "name       \(plural(run.named.items.count, "item")) named · \(run.tokens.map { "\($0.formatted()) tokens" } ?? "tokens not recorded")",
                    "land       \(plural(run.items.count, "item")) on page \(run.page_slug ?? "none") · \(plural(run.landed.count, "answer")) applied",
                ] + (run.held_by_gate.map { ["held      \($0)"] } ?? []),
                dive: Dive(pane: .reader, scope: .run(run.week))))
        }
        marks.sort { $0.at < $1.at }

        // Patterns, strongest first, with their association links.
        // A group of three or more links every pair of its members.
        var links: [String: [String]] = [:]
        for a in s.patterns.associations {
            let ms = a.allMembers
            for x in ms { for y in ms where y != x && !(links[x]?.contains(y) ?? false) { links[x, default: []].append(y) } }
        }
        let patterns = s.patterns.top.enumerated().map { i, p in
            PatternNode(id: p.id, text: p.text, category: p.category, valence: p.valence, strength: p.strength,
                        confidence: p.confidence, rank: i + 1, occurrences: p.occurrences, lastSeen: parseDate(p.last_seen),
                        last7: p.last7, prior7: p.prior7, links: links[p.id] ?? [],
                        firstSeen: p.first_seen.flatMap(parseDate), projects: p.projects ?? 0)
        }

        // Since the owner last looked.
        let clusterIds = (r.recon?.clusters ?? []).map(\.id)
        let since: Since
        if let ll = lastLook {
            since = Since(
                first: false, ago: now.timeIntervalSince(ll.at),
                newClusters: Set(clusterIds).subtracting(ll.clusterIds).count,
                newLanded: max(0, landed.count - ll.landed),
                newAwaiting: max(0, awaitingItems - ll.awaitingItems),
                movedEffects: effects.filter { e in ll.slugLast7[e.slug].map { $0 != e.last7 } ?? false }.count,
                newRun: ll.week != r.runs.first?.week)
        } else {
            since = Since(first: true, ago: 0, newClusters: 0, newLanded: 0, newAwaiting: 0, movedEffects: 0, newRun: false)
        }

        var rec = Record(
            now: now, fetchedAt: fetchedAt,
            daemonRunning: s.daemon.status == "running", daemonWord: s.daemon.status,
            version: s.build?.version ?? "?", lastCycle: lastCycle, lastProductive: lastProductive,
            idleNow: (lastCycle ?? .distantPast) > (lastProductive ?? .distantPast),
            totalCycles: s.state?.total_cycles,
            sources: sources, retired: retired, findings: findings, noiseNamed: noiseNamed,
            reconClusters: r.recon?.clusters ?? [], reconAt: parseDate(r.recon?.at), reconSince: parseDate(r.recon?.since),
            evidenceCount: r.recon?.evidence_count ?? 0, runs: r.runs, landed: landed,
            awaitingPages: awaitingPages, awaitingItems: awaitingItems, effects: effects,
            interventions: s.interventions, queueDepth: s.queue.depth,
            logErrors: s.log?.error_count ?? 0, logWarns: s.log?.warn_count ?? 0, logFile: s.log?.file,
            weeklyHeldSince: parseDate(s.reader.weekly_held_since),
            cycles: marks,
            cycleFields: s.cycles.recent.compactMap { c in parseDate(c.ts).map {
                StatusCycleFields(at: $0, sessions: c.sessions, patterns: c.patterns, associations: c.associations, insights: c.insights, tokens: c.tokens)
            } },
            cycleWindowDays: s.cycles.window_days,
            patterns: patterns, patternTotal: s.patterns.total, patternsByCategory: s.patterns.by_category,
            associations: s.patterns.associations,
            evidence: Dictionary(r.evidence.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a }),
            you: [], system: [], quiet: [], since: since, checks: [])
        rec.paused = s.paused.map { p in
            p.why ?? parseDate(p.until).map { "until " + whenText($0, now) } ?? ""
        }
        rec.weeklyBroken = rec.paused == nil ? weeklyBroken(status: s) : nil
        rec.outcomes = verify?.checks
        let judged = (s.reader.fix_effects ?? []).filter { $0.built != nil && $0.after != nil && $0.before >= 2 }
        rec.fixes = (judged.count, judged.filter { $0.after! < $0.before }.count)
        rec.fixesLost = judged.filter { $0.after! >= $0.before || ($0.lately ?? 0) >= $0.before }.count
        rec.unfixed = (s.reader.unfixed?.judged ?? 0, s.reader.unfixed?.dropped ?? 0)
        rec.ownRuns = s.daily_run?.ours ?? []
        rec.jobs = jobRows(status: s)
        rec.sourceAhead = s.build?.binary_behind_source == true && s.build?.daemon_stale != true
        rec.atoneWeeks = s.reader.atone_weeks ?? []
        rec.you = youRows(rec)
        rec.logRow = logRow(s, now: now)
        rec.system = systemRows(rec, status: s)
        rec.quiet = upkeepRows(rec, status: s) + quietRows(rec)
        rec.checks = checks(rec, status: s, reader: r)
        if let ll = lastLook { rec.since.changes = changes(rec, since: ll, status: s) }
        return rec
    }

    /// What changed since the last look, one row per change, each with its cause.
    static func changes(_ r: Record, since ll: LastLook, status s: StatusDoc) -> [Change] {
        var out: [Change] = []
        func add(_ id: String, _ kind: String, _ text: String, _ cause: String, _ pane: Pane, _ sk: String? = nil, _ sv: String? = nil) {
            out.append(Change(id: id, kind: kind, text: text, cause: cause, seen: r.now, pane: pane.rawValue, scopeKind: sk, scopeValue: sv))
        }
        let totals = Dictionary(r.effects.map { ($0.slug, $0.total) }, uniquingKeysWith: { a, _ in a })
        // No baseline (an older build's look) or no list this read: no hint rows,
        // rather than every live hint at once.
        if let known = ll.liveIds.map(Set.init), let live = s.interventions.live_items {
            for i in live where !known.contains(i.id) {
                let cause = i.promoted_by == "owner-flip" ? "you approved it"
                    : "its mistake kept coming back" + (totals[i.slug].map { " (\($0) recorded)" } ?? "")
                add("hint:\(i.id)", "hint", "a \(i.form) about \(mistakeName(i.slug, mid: true)) is now shown to sessions", cause, .landing, "slug", i.slug)
            }
        }
        if let known = ll.proposalStatus {
            let moved = r.landed.filter { l in l.proposal_status.map { st in known[landedKey(l)].map { $0 != st } ?? false } ?? false }
            // Proposals that moved the same way are one row that names each.
            for (st, group) in Dictionary(grouping: moved, by: { $0.proposal_status ?? "" }).sorted(by: { $0.key < $1.key }) {
                let now = st == "done for another change" ? "closed by a different change" : st
                if group.count == 1 {
                    let l = group[0]
                    add("proposal:\(landedKey(l)):\(st)", "proposal", "the proposal for \"\(l.title)\" is now \(now)", "you filed it from a weekly finding", .reader, "cluster", l.cluster)
                } else {
                    add("proposal:\(group.map(landedKey).sorted().joined(separator: ",")):\(st)", "proposal", "\(group.count) proposals are now \(now)",
                        group.map { "\"\($0.title)\"" }.joined(separator: ", "), .landing)
                }
            }
        }
        for j in r.jobs where j.lastFailed {
            guard let at = j.lastRun, at > ll.at else { continue }
            if j.failedOutside {
                let names = (s.daily_run?.failed ?? []).joined(separator: ", ")
                add("job:\(j.name):\(Int(at.timeIntervalSince1970))", "job", "\(names.isEmpty ? "a job" : names) failed in the \(j.title)", "one of its jobs, outside i-dream, did not finish; the next run retries it", .runs)
                continue
            }
            // The error line says why; the last line is often an unrelated INFO.
            let lines = j.logLines
            let cause = j.errorLine.map { "its log says: \($0)" }
                ?? lines.last.map { "it exited with an error and logged no error line; its last line is: \($0)" }
                ?? "it exited with an error and its log is empty"
            add("job:\(j.name):\(Int(at.timeIntervalSince1970))", "job", "\(j.title) failed \(ageText(r.now.timeIntervalSince(at))) ago", cause, .flow)
        }
        if let run = r.runs.first, ll.week != run.week {
            add("run:\(run.week)", "run", "the weekly review for \(run.week) named \(plural(run.items.count, "finding"))", "it runs every Tuesday", .reader, "run", run.week)
        }
        let newIds = Set(r.reconClusters.map(\.id)).subtracting(ll.clusterIds)
        if !newIds.isEmpty, let at = r.reconAt {
            add("recon:\(Int(at.timeIntervalSince1970))", "recon", "\(plural(newIds.count, "new group")) of related evidence", "the daily read joined what it found", .reader)
        }
        // One answered page lands several findings at the same moment: one row per answer.
        let fresh = r.landed.filter { l in parseDate(l.ts).map { $0 > ll.at } ?? false }
        for (ts, all) in Dictionary(grouping: fresh, by: \.ts).sorted(by: { $0.key > $1.key }) {
            // The reader's own second looks can land with the owner's answers; each kind says its own cause.
            let (own, again) = (all.filter { !$0.outcome.hasPrefix("recheck-") }, all.filter { $0.outcome.hasPrefix("recheck-") })
            for (group, id, what, cause) in [(own, "landed:\(ts)", "answers applied", "you answered them on a decision page"),
                                             (again, "rechecked:\(ts)", "closed findings checked again", "the reader looks again at findings it closed")] where !group.isEmpty {
                let outcomes = Dictionary(grouping: group, by: \.outcome).sorted { $0.key < $1.key }.map { "\($0.value.count) \(outcomeWord($0.key))" }
                add(id, "landed", group.count == 1 ? "\(outcomeWord(group[0].outcome)): \(group[0].title)" : "\(group.count) \(what): " + outcomes.joined(separator: ", "), cause, .landing)
            }
        }
        if r.awaitingItems > ll.awaitingItems {
            add("awaiting:\(r.runs.first?.week ?? "?"):\(r.awaitingItems)", "awaiting", "\(plural(r.awaitingItems - ll.awaitingItems, "more item")) waiting on you",
                "the weekly review put them on a page", .reader)
        }
        // A move credited to a fix is news on its own; the rest is the 7-day
        // window sliding, so it is one row, not one per mistake type.
        var rose = 0, fell = 0
        for e in r.effects {
            guard let was = ll.slugLast7[e.slug], was != e.last7 else { continue }
            if let fix = e.landing {
                add("effect:\(e.slug):\(e.last7)", "effect", "\(mistakeName(e.slug, mid: true)): \(was) to \(e.last7) in the last 7 days", "credited to \(fix)", .landing, "slug", e.slug)
            } else if e.last7 > was { rose += 1 } else { fell += 1 }
        }
        if rose + fell > 0 {
            let day = ISO8601DateFormatter.string(from: r.now, timeZone: .current, formatOptions: [.withFullDate])
            add("effects:\(day)", "effect", "\(plural(rose + fell, "mistake type")) moved in the last 7 days: \(rose) up, \(fell) down",
                "the 7-day window moved; no fix in place explains these", .landing)
        }
        return out
    }

    /// Whether the weekly review is broken, from the strongest evidence first:
    /// the reader's own error, then the scheduler's failed run, then age.
    static func weeklyBroken(status s: StatusDoc) -> (title: String, detail: String, at: Date?, brief: String?)? {
        if let f = s.reader.weekly_failure {
            return ("Weekly review failed", f.error, parseDate(f.at), nil)
        }
        if let j = s.jobs.first(where: { $0.label.hasSuffix("reader-weekly") }), j.last_outcome == "failed" {
            let day = DateFormatter()
            day.dateFormat = "EEEE"
            let next = (parseDate(j.held_until) ?? parseDate(j.next_fire)).map { "Next try \(day.string(from: $0))" }
            return ("Weekly review failed",
                    "exit \(j.last_exit ?? 0) · next try \(humanSchedule(j.schedule))", parseDate(j.last_run),
                    next ?? "Next try unknown")
        }
        if let j = s.daily_run?.ours.first(where: { $0.name == "idream-weekly" }), j.state == "failed" {
            return ("Weekly page failed", j.reason, parseDate(j.started), nil)
        }
        if s.reader.weekly_overdue == true {
            return ("Weekly review overdue", "no page in over 8 days", parseDate(s.reader.last_weekly), nil)
        }
        return nil
    }

    static func jobRows(status s: StatusDoc) -> [JobRow] {
        s.jobs.compactMap { j in
            guard let name = j.name else { return nil }
            let (title, what): (String, String) =
                name == "gcc-daily" ? ("Daily run", "backups, the daily read, triage, mistake review")
                : name == "gcc-daily-second" ? ("Second try", "runs only what the first run did not finish")
                : name == "gcc-tuesday" ? ("Tuesday run", "weekly and monthly jobs, ready for your review")
                : name.hasSuffix("reader-daily") ? ("Daily recon", "reads every signal, runs the pattern extractors, picks up your answers")
                : name.hasSuffix("reader-weekly") ? ("Weekly review", "names this week's strongest findings on a page for you")
                : name.hasSuffix("audit-monthly") ? ("Monthly audit", "raises the audit card; acts only in the first week of a month")
                : (name, j.desc ?? "")
            return JobRow(name: name, title: title, what: what,
                          next: parseDate(j.next_fire), held: parseDate(j.held_until),
                          lastRun: parseDate(j.last_run),
                          lastFailed: j.last_outcome == "failed" && !(name.hasPrefix("gcc-") && s.daily_run?.failed.isEmpty == true),
                          failedOutside: name.hasPrefix("gcc-") && s.daily_run.map { d in !d.failed.contains { $0.hasPrefix("i-dream's") } && !d.ours.contains { $0.state == "failed" } } == true,
                          lastSkip: skipText(j.last_reason, j.last_detail),
                          delayable: j.delayable ?? false,
                          command: j.command ?? "", manual: j.manual, manualNote: j.manual_note,
                          running: j.running ?? false, logTail: j.log_tail ?? [], logPath: j.log_path ?? "",
                          runner: j.runner, launchdLoaded: j.loaded, enabled: j.enabled ?? true)
        }
        .sorted { ($0.held ?? $0.next ?? .distantFuture) < ($1.held ?? $1.next ?? .distantFuture) }
    }

    static func fixHint(_ l: StatusDoc.Lane) -> String? {
        if l.consumer_state == "never" { return "the consumer has never run: \(l.consumer)" }
        if l.consumer_state == "stale" { return "the consumer has not read it in over twice its cadence: \(l.consumer)" }
        if l.reason.hasPrefix("signal missing") || l.reason.hasPrefix("store absent") { return "the producer has not written: \(l.reason)" }
        return nil
    }

    static func youRows(_ r: Record) -> [Row] {
        var rows: [Row] = []
        for p in r.awaitingPages {
            // "2026w52" as a person says it.
            let parts = p.week?.lowercased().split(separator: "w") ?? []
            let week = parts.count == 2 ? Int(parts[1]) : nil
            rows.append(Row(
                id: "page-" + p.slug, icon: "person.crop.circle.badge.exclamationmark",
                title: week.map { "Weekly page, week \($0)" } ?? "Weekly page",
                detail: "\(plural(p.items, "item")) to rule on",
                sev: .wait, age: p.at.map { r.now.timeIntervalSince($0) }, action: "Open page", url: p.url,
                dive: Dive(pane: .reader, scope: .run(p.week ?? ""))))
        }
        return rows
    }

    /// A failing check as the issue in a few words, and the pane to look at.
    static func outcomeText(_ c: VerifyDoc.Check) -> (title: String, dive: Dive) {
        let (title, dive): (String, Dive) = switch c.row {
        case "cycle-ran": ("Daily read didn't run", Dive(pane: .runs))
        case "extractors-ok": ("Daily read incomplete", Dive(pane: .runs))
        case "cycle-budget": ("Daily read over budget", Dive(pane: .runs))
        case "idle-cycle": ("Upkeep stopped", Dive(pane: .runs))
        case "sws-patterns": ("No patterns found", Dive(pane: .patterns))
        case "rem-associations": ("No links found", Dive(pane: .patterns))
        case "wake-insights": ("No new insights", Dive(pane: .insights))
        case "ingest-queue": ("Queue stuck", Dive(pane: .ledger, scope: .source("ingest-queue")))
        case "metacog-calls": ("Metacog stopped", Dive(pane: .ledger, scope: .source("metacog")))
        case "nudge-delivery": ("Nudges not arriving", Dive(pane: .hints))
        case "hint-delivery": ("Hints not arriving", Dive(pane: .hints))
        case "delivery-agrees": ("Delivery counts disagree", Dive(pane: .hints))
        case "firing-scan": ("Hint scan behind", Dive(pane: .hints))
        case "weekly-ran": ("No weekly review", Dive(pane: .reader))
        case "rules-ready": ("No rules for sessions", Dive(pane: .insights))
        case "effect": ("Fixes show no effect", Dive(pane: .landing))
        case "fixes-built": ("Accepted fixes unbuilt", Dive(pane: .landing))
        case "gate-replay": ("Reply checks untested", Dive(pane: .gates))
        case "class-count": ("Corrections uncounted", Dive(pane: .gates))
        case "note-test": ("Note test unread", Dive(pane: .hints))
        default: (c.row.replacingOccurrences(of: "-", with: " "), Dive(pane: .flow))
        }
        return (c.title ?? title, dive)
    }

    /// Today's errors in the daemon's log. A note, never an alarm: when an error stops something, its check goes red.
    static func logRow(_ s: StatusDoc, now: Date) -> Row? {
        guard let log = s.log, log.error_count > 0 else { return nil }
        // "2026-12-22T00:20:05.162575Z ERROR Socket accept failed: ..."
        let parts = (log.last_error ?? "").split(separator: " ", maxSplits: 2, omittingEmptySubsequences: true).map(String.init)
        let at = parts.first.flatMap(parseDate)
        let text = (parts.count == 3 && at != nil ? parts[2] : (log.last_error ?? log.file))
            .replacingOccurrences(of: "Socket accept failed", with: "Sessions could not connect")
            .replacingOccurrences(of: #" ?\(os error \d+\)"#, with: "", options: .regularExpression)
        let today = at.map { Calendar.current.isDate($0, inSameDayAs: now) } ?? true
        return Row(id: "log", icon: "text.alignleft", title: "Daemon errors", detail: "\(log.error_count) \(today ? "today" : "that day")", sev: .none,
                   age: at.map { now.timeIntervalSince($0) }, ageNote: "last", dive: Dive(pane: .flow), fact: text)
    }

    /// What has stopped. Each row is the issue in a few words, with the pane to look at under it;
    /// a chore, a weak result or a quiet source is a note instead (`quietRows`).
    static func systemRows(_ r: Record, status s: StatusDoc) -> [Row] {
        var rows: [Row] = []
        func stopped(_ id: String, _ title: String, _ dive: Dive, _ fact: String, icon: String = "exclamationmark.triangle", sev: Sev = .bad,
                     age: TimeInterval? = nil, ageNote: String? = nil, brief: String? = nil) {
            rows.append(Row(id: id, icon: icon, title: title, detail: dive.pane.title, sev: sev, age: age, ageNote: ageNote, dive: dive, fact: fact, brief: brief))
        }
        if let w = r.weeklyBroken {
            stopped("weekly", w.title, Dive(pane: .reader), w.detail, age: w.at.map { r.now.timeIntervalSince($0) }, ageNote: "since", brief: w.brief)
        }
        if !r.daemonRunning {
            rows.append(Row(id: "daemon", icon: "moon.zzz", title: "Daemon \(r.daemonWord)", detail: "i-dream start", sev: .bad,
                            age: r.lastCycle.map { r.now.timeIntervalSince($0) }, ageNote: "last cycle", dive: Dive(pane: .flow)))
        }
        // Nothing i-dream does is late or stopped while the owner has it paused.
        if let paused = r.paused {
            rows.append(Row(id: "paused", icon: "pause.circle", title: "Paused",
                            detail: paused.isEmpty ? "Switchboard" : "\(paused) · Switchboard", sev: .none, dive: Dive(pane: .flow)))
            return rows
        }
        // A failed run has its own row, with its reason and time; its check would say it again.
        let dailyFailed = s.daily_run?.ours.contains { $0.name == "idream-daily" && $0.state == "failed" } == true
        let said = Set((dailyFailed ? ["extractors-ok"] : []) + (r.weeklyBroken != nil ? ["weekly-ran"] : []))
        for c in r.stoppedOutcomes where !said.contains(c.row) {
            let (title, dive) = outcomeText(c)
            stopped("outcome-" + c.row, title, dive, c.detail.replacingOccurrences(of: "(s)", with: "s"))
        }
        for src in r.sources where src.notRead && !rows.contains(where: { $0.dive.scope == .source(src.id) }) {
            stopped("src-" + src.id, "\(sourceWord(src.id)) not read", Dive(pane: .ledger, scope: .source(src.id)), src.fix ?? src.reason, icon: src.icon,
                    age: src.readAge, ageNote: "read")
        }
        // i-dream's daily read is its own to answer for; the daily run's other jobs are a note.
        if let j = s.daily_run?.ours.first(where: { $0.name == "idream-daily" }), j.state == "failed" {
            stopped("daily-read", "Daily read failed", Dive(pane: .runs), j.reason, icon: "calendar.badge.exclamationmark",
                    age: parseDate(j.started).map { r.now.timeIntervalSince($0) }, ageNote: "started")
        }
        // The weekly job's failure already has its own row above, and the daily
        // run's slots are judged by what is still failed, not by the first pass.
        for j in s.jobs where !j.label.hasSuffix("reader-weekly") && !(s.daily_run != nil && j.label.contains(".gcc-")) {
            let failed = j.runner != nil ? j.last_outcome == "failed" : (j.loaded && (j.last_exit ?? 0) != 0)
            let missing = j.runner == nil && !j.loaded
            guard failed || missing else { continue }
            let title = r.jobs.first { $0.name == j.name }?.title ?? j.label
            stopped("job-" + j.label, "\(title) \(missing ? "not scheduled" : "failed")", Dive(pane: .runs),
                    missing ? j.label : "exit \(j.last_exit ?? 0) · \(humanSchedule(j.schedule))", icon: "calendar.badge.exclamationmark", sev: .warn)
        }
        return rows
    }

    /// Chores an agent owes, weak results and quiet sources: in the menu's notes, never in red.
    static func upkeepRows(_ r: Record, status s: StatusDoc) -> [Row] {
        guard r.paused == nil else { return [] }
        var rows: [Row] = []
        // The menu says whether fixes work on a line of its own, and counts a waiting page as the owner's.
        for c in r.failingOutcomes where !["stopped", "owner"].contains(c.meaning ?? "") && c.row != "effect" {
            let (title, dive) = outcomeText(c)
            rows.append(Row(id: "outcome-" + c.row, icon: c.meaning == "result" ? "chart.bar" : "wrench.adjustable", title: title,
                            detail: dive.pane.title, sev: .none, dive: dive, fact: c.detail.replacingOccurrences(of: "(s)", with: "s")))
        }
        for src in r.sources where [.dead, .stale].contains(src.health) && !src.notRead && src.id != "ingest-queue" {
            rows.append(Row(id: "src-" + src.id, icon: src.icon, title: "\(src.id) quiet", detail: Pane.ledger.title, sev: .none,
                            age: src.writtenAge, ageNote: "written", dive: Dive(pane: .ledger, scope: .source(src.id)), fact: src.reason))
        }
        if let held = r.weeklyHeldSince {
            rows.append(Row(id: "held", icon: "clock", title: "Weekly review waiting on usage", detail: Pane.reader.title, sev: .none,
                            age: r.now.timeIntervalSince(held), ageNote: "held", dive: Dive(pane: .reader)))
        }
        if s.build?.daemon_stale == true {
            rows.append(Row(id: "build", icon: "hammer", title: "Daemon on the old build", detail: "i-dream service start", sev: .none, dive: Dive(pane: .flow)))
        }
        let others = (s.daily_run?.failed ?? []).filter { !$0.hasPrefix("i-dream's") }
        if !others.isEmpty {
            rows.append(Row(id: "daily-others", icon: "calendar.badge.exclamationmark", title: "Failed: \(others.joined(separator: ", "))",
                            detail: "Not i-dream", sev: .warn, dive: Dive(pane: .runs)))
        }
        return rows
    }

    // Week-on-week mistake moves are not shown as trends: they count atone
    // recordings, and how often atone is filed changes on its own.
    static func quietRows(_ r: Record) -> [Row] {
        var rows: [Row] = []
        for e in r.effects where e.gateCandidate {
            rows.append(Row(id: "gate-" + e.slug, icon: "lock.open", title: "Rising, no gate: \(mistakeName(e.slug, mid: true))",
                            detail: "\(e.last7) this week, \(e.total) in all", sev: .warn,
                            age: e.last.map { r.now.timeIntervalSince($0) }, ageNote: "last",
                            dive: Dive(pane: .landing, scope: .slug(e.slug))))
        }
        if let row = r.logRow { rows.append(row) }
        if r.sourceAhead {
            rows.append(Row(id: "source-ahead", icon: "hammer", title: "Newer source, not installed",
                            detail: Pane.flow.title,
                            sev: .none, dive: Dive(pane: .flow), dim: true))
        }
        let fresh = r.count(.fresh)
        rows.append(Row(id: "fresh", icon: "checkmark.circle",
                        title: "\(fresh) of \(r.sources.count) sources fresh",
                        detail: "\(r.eventsTotal.formatted()) events in the reader's window" + (r.count(.idle) > 0 ? " · \(r.count(.idle)) idle" : ""),
                        sev: .ok, dive: Dive(pane: .ledger, scope: .sourceState(.fresh))))
        if !r.retired.isEmpty {
            rows.append(Row(id: "retired", icon: "archivebox", title: plural(r.retired.count, "retired source"),
                            detail: r.retired.map(\.id).joined(separator: ", ") + " · excluded from every total",
                            sev: .none, dive: Dive(pane: .ledger, scope: .sourceState(.retired)), dim: true))
        }
        return rows
    }

    /// Re-derive each displayed total a second way and compare. A failure is
    /// shown on the surface, never swallowed.
    static func checks(_ r: Record, status s: StatusDoc, reader rd: ReaderDoc) -> [String] {
        var out: [String] = []
        let domainSum = s.domains.filter { d in !r.retired.contains { $0.id == d.name } }.map(\.events_in_window).reduce(0, +)
        if domainSum != r.eventsTotal { out.append("events total \(r.eventsTotal) differs from the domain rows' sum \(domainSum)") }
        if s.reader.clusters != (rd.recon?.clusters.count ?? 0) {
            out.append("status says \(s.reader.clusters) clusters, reader --json carries \(rd.recon?.clusters.count ?? 0)")
        }
        if s.reader.awaiting.count != rd.state.pending_pages.count {
            out.append("status and reader disagree on pages awaiting the owner")
        }
        let latestItems = rd.runs.first?.items.count ?? 0
        if s.reader.latest_items != latestItems { out.append("latest_items \(s.reader.latest_items) differs from the run's \(latestItems) items") }
        let horizon = r.now.addingTimeInterval(300)
        let dates = r.cycles.map(\.at) + r.sources.compactMap { $0.writtenAge.map { r.now.addingTimeInterval(-$0) } }
            + rd.evidence.compactMap { parseDate($0.ts) }
        if let bad = dates.first(where: { $0 > horizon }) { out.append("a date is in the future: \(bad)") }
        for e in r.effects where (e.landing != nil || e.recentLanding != nil) && e.finding == nil { out.append("effect \(e.slug) cites a landing with no finding") }
        let rowTotal = r.you.count + r.system.count + r.quiet.count
        if rowTotal == 0 { out.append("the dropdown has no rows") }
        return out
    }

    /// What the owner just saw. A list this read could not carry (the hints)
    /// keeps the previous look's baseline rather than losing it.
    static func snapshotLook(_ r: Record, previous: LastLook? = nil) -> LastLook {
        LastLook(at: r.now, clusterIds: r.reconClusters.map(\.id), landed: r.landed.count,
                 awaitingItems: r.awaitingItems, week: r.runs.first?.week,
                 slugLast7: Dictionary(r.effects.map { ($0.slug, $0.last7) }, uniquingKeysWith: { a, _ in a }),
                 liveIds: r.interventions.live_items?.map(\.id) ?? previous?.liveIds,
                 proposalStatus: Dictionary(r.landed.compactMap { l in l.proposal_status.map { (landedKey(l), $0) } }, uniquingKeysWith: { a, _ in a }))
    }

    /// One landing: a cluster id can come back in a later week, so the id alone is not unique.
    static func landedKey(_ l: ReaderDoc.Landed) -> String { "\(l.cluster)@\(l.ts)" }
}

extension Record {
    /// Sum a journal field over the cycles a range admits.
    func flowSum(_ field: KeyPath<StatusCycleFields, Int>, in admit: (Date) -> Bool) -> Int {
        cycleFields.filter { admit($0.at) }.map { $0[keyPath: field] }.reduce(0, +)
    }
}
