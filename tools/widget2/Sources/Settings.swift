import AppKit
import SwiftUI

// What Settings knows and changes: `i-dream config --json`
// (docs/contracts/config.schema.json), read and written through `i-dream
// config set`, gcc-schedule and `i-dream service`. The page draws the pane
// (web/engine/settings.js) from `SettingsExport`.

// MARK: - Contract

/// Any JSON value, for the parts of the config the widget only displays.
enum JSONValue: Decodable {
    case string(String), number(Double), bool(Bool), object([String: JSONValue]), array([JSONValue]), null

    init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() { self = .null }
        else if let b = try? c.decode(Bool.self) { self = .bool(b) }
        else if let n = try? c.decode(Double.self) { self = .number(n) }
        else if let s = try? c.decode(String.self) { self = .string(s) }
        else if let a = try? c.decode([JSONValue].self) { self = .array(a) }
        else { self = .object(try c.decode([String: JSONValue].self)) }
    }

    subscript(_ key: String) -> JSONValue? { if case .object(let o) = self { return o[key] } else { return nil } }
    var bool: Bool? { if case .bool(let b) = self { return b } else { return nil } }
    var number: Double? { if case .number(let n) = self { return n } else { return nil } }
    var object: [String: JSONValue]? { if case .object(let o) = self { return o } else { return nil } }

    /// The value as a person reads it.
    var display: String {
        switch self {
        case .string(let s): return s
        case .number(let n): return n == n.rounded() && abs(n) < 1e15 ? String(Int(n)) : String(n)
        case .bool(let b): return b ? "on" : "off"
        case .array(let a): return a.map(\.display).joined(separator: ", ")
        case .object: return "a group of settings"
        case .null: return "not set"
        }
    }
}

struct ConfigDoc: Decodable {
    struct Idle: Decodable { var configured_hours: Double; var override_hours: Double?; var effective_hours: Double }
    struct Hook: Decodable { var event: String; var installed: Bool }
    struct Schedule: Decodable {
        var name: String; var label: String; var registered: Bool; var loaded: Bool
        var kind: String?; var fire_at: String?; var command: String?
    }
    struct Fixed: Decodable { var name: String; var value: Double; var unit: String }
    struct Settable: Decodable { var key: String; var applies: String }
    /// The gcc daily run, when it is in charge of when i-dream's jobs start.
    struct DailyRun: Decodable {
        struct Settings: Decodable {
            var first_at: String; var second_at: String; var tuesday_at: String
            var usage_limit: Int; var triage_cap: Int; var snooze_until: String
        }
        struct Job: Decodable { var name: String; var says: String; var state: String; var reason: String? }
        var settings: Settings
        var held: String?
        var next: String
        var jobs: [Job]
    }
    var schema: Int
    var config_path: String
    var settings_path: String
    var config: JSONValue
    var idle: Idle
    var hooks_installed: [Hook]?
    var schedules: [Schedule]
    var fixed: [Fixed]
    var settable: [Settable]
    var daily_run: DailyRun?

    func applies(_ key: String) -> String? { settable.first { $0.key == key }?.applies }
}

// MARK: - Model

/// Loads the settings report and applies changes, each off the main thread.
final class SettingsModel: ObservableObject {
    @Published var doc: ConfigDoc?
    @Published var error: String?
    @Published var busy: String?
    /// Settings changed since the daemon last started, by key.
    @Published var pendingRestart: Set<String> = []
    @Published var notice: String?
    /// Bumped after every command, so a field showing a rejected value resets.
    @Published var revision = 0
    /// Commands run one at a time, in click order: two config writes at once
    /// would each read the old file.
    private let serial = DispatchQueue(label: "dev.i-dream.bar.settings")
    private var queued = 0
    /// The value each restart-needing key had before this pane changed it.
    private var original: [String: String] = [:]
    /// The last command failed: the reload that follows it must not wipe that message.
    private var commandFailed = false
    /// A schedule the owner switched here, until the app restarts. The shared
    /// scheduler's pause is a registry flag the reports do not carry, so
    /// without this the switch would snap back to its old position.
    @Published private(set) var switched: [String: Bool] = [:]
    /// Values asked for and not read back yet, so a control stays where it was put while the change saves.
    @Published private(set) var asked: [String: String] = [:]

    // What the pane runs and reads. The probe swaps each for a stand-in, so a
    // check never writes the owner's config, schedules or daemon.
    var runCommand: (String, [String]) -> ShellResult = { Runner.run($0, $1, timeout: 40) }
    var binary: () -> String? = { Runner.idreamBinary() }
    var scheduleToolPath: () -> String? = { SettingsModel.scheduleTool() }
    var accountGate: () -> Bool = { SettingsModel.accountGateExists }
    /// A saved `config --json` to read instead of running the CLI.
    var configFile: URL?

    /// True while the account-wide usage gate script exists. The daemon only
    /// applies the local token limits when it is missing (daemon.rs, the idle
    /// consolidation check), so the guard is inactive in the meantime.
    static var accountGateExists: Bool {
        FileManager.default.fileExists(atPath: FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".claude/scripts/cron/usage-gate.sh").path)
    }

    /// The value a settable key holds in the last report, as `config set` would write it.
    func current(_ key: String) -> String? {
        var v: JSONValue? = doc?.config
        for part in key.split(separator: ".") { v = v?[String(part)] }
        switch v {
        case .bool(let b): return b ? "true" : "false"
        case .number(let n): return n == n.rounded() ? String(Int(n)) : String(n)
        default: return nil
        }
    }

    func load(sync: Bool = false) {
        let file = configFile, bin = binary()
        let work = { () -> (ConfigDoc?, String?) in
            let bytes: Data
            if let file {
                guard let d = try? Data(contentsOf: file) else { return (nil, "could not read \(file.lastPathComponent)") }
                bytes = d
            } else {
                guard let bin else { return (nil, "the i-dream CLI is not installed") }
                let r = Runner.run(bin, ["config", "--json"], timeout: 20)
                if let f = r.failure { return (nil, f) }
                bytes = r.out
            }
            do { return (try JSONDecoder().decode(ConfigDoc.self, from: bytes), nil) }
            catch { return (nil, "config --json did not match its contract: \(error.localizedDescription)") }
        }
        if sync { let (d, e) = work(); doc = d; error = e; asked = [:]; return }
        DispatchQueue.global(qos: .userInitiated).async {
            let (d, e) = work()
            DispatchQueue.main.async {
                if let d { self.doc = d }
                if e != nil || !self.commandFailed { self.error = e }
                if self.queued == 0 { self.asked = [:] }
            }
        }
    }

    /// Queue one command, say what happened, then reload the report.
    private func perform(_ what: String, doing: String, _ exe: String?, _ args: [String], after: @escaping (Bool) -> Void = { _ in }) {
        guard let exe else { error = "Could not find the command to run"; return }
        busy = doing
        queued += 1
        let run = runCommand
        serial.async {
            let r = run(exe, args)
            DispatchQueue.main.async {
                self.queued -= 1
                if self.queued == 0 { self.busy = nil }
                if let f = r.failure { self.error = "Not done: \(f). Try again, or run the same command in a terminal"; self.notice = nil } else { self.error = nil; self.say(what) }
                self.commandFailed = r.failure != nil
                after(r.ok)
                self.revision += 1
                if self.queued == 0 { self.load() }
            }
        }
    }

    /// "Saved" stands for a few seconds, then leaves.
    private func say(_ what: String) {
        notice = what
        let mine = revision
        DispatchQueue.main.asyncAfter(deadline: .now() + 5) { if self.notice == what, self.revision <= mine + 1 { self.notice = nil } }
    }

    func set(_ key: String, _ value: String, done: @escaping (Bool) -> Void = { _ in }) {
        asked[key] = value
        let applies = doc?.applies(key)
        if applies == "restart", original[key] == nil, let was = current(key) { original[key] = was }
        perform("saved", doing: "Saving the setting", binary(), ["config", "set", key, value]) { ok in
            done(ok)
            guard ok, applies == "restart" else { return }
            // Setting a key back to where it started needs no restart.
            if self.original[key] == value { self.pendingRestart.remove(key) } else { self.pendingRestart.insert(key) }
        }
    }

    /// The usage guard's one switch: both windows on at the suggested Claude Pro
    /// limits, or both off. Two writes, in order; `done` gets the keys that failed.
    func setUsageGuard(_ on: Bool, done: @escaping ([String]) -> Void = { _ in }) {
        asked["limits.guard"] = on ? "true" : "false"
        let writes = [("limits.output_tokens_5h", on ? "40000" : "0"), ("limits.output_tokens_7d", on ? "500000" : "0")]
        var failed: [String] = []
        var left = writes.count
        for (k, v) in writes {
            set(k, v) { ok in
                if !ok { failed.append(k) }
                left -= 1
                if left == 0 {
                    // Each write left its own error or notice; the owner sees one result for the whole switch.
                    if !failed.isEmpty {
                        let names = failed.map { SettingsText.names[String($0.split(separator: ".").last ?? "")] ?? $0 }
                        self.error = "Not done: \(names.joined(separator: " and ")) did not save. Try again, or run the same command in a terminal"
                        self.notice = nil
                        self.commandFailed = true
                    }
                    done(failed)
                }
            }
        }
    }

    func restartDaemon() {
        perform("daemon restarted", doing: "Restarting the daemon", binary(), ["service", "start"]) { ok in
            if ok { self.pendingRestart = []; self.original = [:] }
        }
    }

    /// Pause or resume one of the reader's scheduled runs through gcc-schedule,
    /// which keeps launchd, its registry and the Calendar companion in step.
    func setSchedule(_ name: String, on: Bool) {
        asked[name] = on ? "true" : "false"
        perform(on ? "schedule resumed" : "schedule paused", doing: on ? "Resuming the schedule" : "Pausing the schedule", scheduleToolPath(), [on ? "enable" : "disable", name]) { ok in
            if ok { self.switched[name] = on }
        }
    }

    /// Whether a scheduled run is on. The jobs report knows (the shared
    /// scheduler runs it, so launchd's "not loaded" says nothing); the config
    /// report's `loaded` is launchd's answer and is only the fallback.
    func isOn(_ sc: ConfigDoc.Schedule, jobs: [JobRow]) -> Bool {
        guard let job = jobs.first(where: { $0.name == sc.name }) else { return sc.loaded }
        if job.runner != nil, let flipped = switched[sc.name] { return flipped }
        return job.on
    }

    static func scheduleTool() -> String? {
        let p = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".claude/scripts/schedule/schedule.sh").path
        return FileManager.default.isExecutableFile(atPath: p) ? p : nil
    }
}

// MARK: - What the page shows

/// The Settings pane as the page draws it: every control with its value,
/// whether it can be used and why not, and when a change takes effect; and the
/// read-only All settings tab as formatted rows. The words are the native
/// pane's. Design: SPEC.md §2.2.2.
enum SettingsExport {
    static let idleChoices: [Double] = [1, 2, 3, 4, 6, 8, 12]
    static let warnChoices: [Double] = [0.6, 0.7, 0.8, 0.9, 0.95]
    /// The usage guard's own settings: the page shows them off while the account-wide gate is in charge, and a write waits too.
    static let guardKeys: Set<String> = ["limits.output_tokens_5h", "limits.output_tokens_7d", "limits.warn_pct"]
    static let modules: [(key: String, name: String, what: String)] = [
        ("dreaming", "Dreaming", "Finds patterns and links across your sessions"),
        ("metacog", "Metacognition", "Samples tool chains to see how work went"),
        ("introspection", "Introspection", "Writes periodic reports on reasoning habits"),
        ("intuition", "Intuition", "Keeps the feel-of-a-situation memory used at session start"),
        ("prospective", "Intentions", "Holds reminders that fire when a matching situation comes up"),
    ]

    static func build(_ s: SettingsModel, jobs: [JobRow], dock: Bool, cli: String?) -> [String: Any] {
        var out: [String: Any] = [
            "loaded": s.doc != nil,
            "error": s.error ?? NSNull(),
            "busy": s.busy ?? NSNull(),
            "notice": s.notice ?? NSNull(),
            "revision": s.revision,
            "pending": s.pendingRestart.isEmpty ? NSNull() : [
                "keys": s.pendingRestart.sorted(), "text": "\(plural(s.pendingRestart.count, "change")) waits for a daemon restart",
            ] as [String: Any],
            "window": [
                "dock": dock,
                "refresh": "Refresh: every 20 seconds while a surface is open, every 2 minutes otherwise, paused while the display sleeps.",
                "cli": "CLI: \(cli ?? "not found")",
                "openLog": "Open log: ~/Library/Application Support/i-dream-bar/open-log.jsonl",
            ],
        ]
        guard let d = s.doc else { return out }
        let busy = s.busy != nil
        let busyWhy = "Waiting for the last change to save"
        func applies(_ key: String) -> Any { d.applies(key) ?? NSNull() }
        func hours(_ h: Double) -> String { SettingsExport.idleChoices.contains(h) ? "\(Int(h)) h" : String(format: "%.1f h", h) }

        // When it runs
        let idle = d.idle.effective_hours
        var whenRows: [[String: Any]] = [[
            "kind": "choice", "key": "idle.threshold_hours", "title": "Idle time before a cycle",
            "detail": "A cycle starts after you have been away this long. "
                + (d.idle.override_hours == nil || d.idle.override_hours == d.idle.configured_hours ? "This is the config file's value." : "The config file says \(hoursText(d.idle.configured_hours))."),
            "applies": applies("idle.threshold_hours"), "value": String(idle),
            "choices": (idleChoices + (idleChoices.contains(idle) ? [] : [idle])).map { ["value": String($0), "label": hours($0)] },
            "enabled": !busy, "reason": busy ? busyWhy as Any : NSNull(),
        ]]
        let tool = s.scheduleToolPath()
        // With the gcc daily run in charge its own card holds the times, so the slots are not listed as switches.
        for sc in d.daily_run == nil ? d.schedules : [] {
            let on = s.isOn(sc, jobs: jobs)
            let why: String? = !sc.registered ? "Not registered in gcc-schedule" : tool == nil ? "The gcc-schedule tool was not found" : busy ? busyWhy : nil
            let what = sc.name.hasSuffix("daily") ? "joins every signal stream and runs the paid pattern extractors"
                                                  : "names this week's strongest findings and puts them on a page for you"
            whenRows.append([
                "kind": "schedule", "key": sc.name,
                "title": sc.name.hasSuffix("daily") ? "Daily recon" : sc.name.hasSuffix("weekly") ? "Weekly reader run" : sc.name,
                "detail": sc.registered ? "\(humanSchedule(sc.fire_at)) · \(what)\(on ? "" : " · paused")" : "Not found in gcc-schedule.",
                "applies": NSNull(), "value": on, "enabled": why == nil, "reason": why ?? NSNull(),
            ])
        }

        // Usage guard
        let lim = d.config["limits"]
        let h5 = Int(lim?["output_tokens_5h"]?.number ?? 0), d7 = Int(lim?["output_tokens_7d"]?.number ?? 0)
        let pct = lim?["warn_pct"]?.number ?? 0.8
        let on = h5 > 0 || d7 > 0
        let inactive = s.accountGate()
        let guardWhy: String? = inactive ? "The account-wide gate is in charge" : busy ? busyWhy : nil
        var guardRows: [[String: Any]] = [[
            "kind": "usageGuard", "key": "limits.guard", "title": "Skip cycles near my Claude usage limit",
            "detail": "Counts output tokens in your recent transcripts and holds automatic cycles once either window passes the warning level. "
                + "Turning it on starts at 40,000 per 5 hours and 500,000 per 7 days, the suggested Claude Pro limits; set a window to 0 to leave it unchecked.",
            "applies": applies("limits.output_tokens_5h"), "value": on, "enabled": guardWhy == nil, "reason": guardWhy ?? NSNull(),
        ]]
        if on {
            for (key, title, v) in [("limits.output_tokens_5h", "5-hour window", h5), ("limits.output_tokens_7d", "7-day window", d7)] {
                guardRows.append(["kind": "number", "key": key, "title": title, "value": String(v), "unit": v == 0 ? "unchecked" : "output tokens",
                                  "applies": applies(key), "enabled": guardWhy == nil, "reason": guardWhy ?? NSNull()])
            }
            guardRows.append([
                "kind": "choice", "key": "limits.warn_pct", "title": "Warn at", "detail": "Share of either limit at which cycles hold",
                "applies": applies("limits.warn_pct"), "value": String(pct),
                "choices": (warnChoices + (warnChoices.contains(pct) ? [] : [pct])).map { ["value": String($0), "label": "\(Int($0 * 100))%"] },
                "enabled": guardWhy == nil, "reason": guardWhy ?? NSNull(),
            ])
        }

        // Modules
        let moduleRows: [[String: Any]] = modules.map { m in
            let key = "modules.\(m.key).enabled"
            return ["kind": "switch", "key": key, "title": m.name, "detail": m.what, "applies": applies(key),
                    "value": d.config["modules"]?[m.key]?["enabled"]?.bool ?? false, "enabled": !busy, "reason": busy ? busyWhy as Any : NSNull()]
        }

        var groups: [[String: Any]] = [["id": "when", "icon": "clock", "title": "When it runs", "rows": whenRows]]
        if let run = d.daily_run {
            groups.append(["id": "daily", "icon": "runs", "title": "Daily run", "rows": dailyRunRows(run, d, busy: busy ? busyWhy : nil)])
        }
        groups += [
            ["id": "guard", "icon": "gauge", "title": "Usage guard", "rows": guardRows,
             "inactive": inactive ? "This guard is inactive. You have an account-wide usage gate, which holds only paid runs, and these limits are used only when that gate script is missing. The controls stay here so you can see what they would be." as Any : NSNull()],
            ["id": "modules", "icon": "stack", "title": "Modules", "rows": moduleRows],
        ]
        out["groups"] = groups
        out["all"] = allSettings(d, s, jobs: jobs)
        return out
    }

    // The gcc daily run: when it starts, when it holds back, and a pause.

    private static let halfHours = (0..<48).map { String(format: "%02d:%02d", $0 / 2, $0 % 2 * 30) }

    private static func dailyRunRows(_ run: ConfigDoc.DailyRun, _ d: ConfigDoc, busy: String?) -> [[String: Any]] {
        let c = run.settings
        func row(_ key: String, _ title: String, _ detail: String, _ now: String, _ choices: [(String, String)]) -> [String: Any] {
            // A value set elsewhere, such as 10:45, is listed too, so the control never shows a wrong one.
            let all = choices.contains { $0.0 == now } ? choices : [(now, now)] + choices
            return ["kind": "choice", "key": "daily_run.\(key)", "title": title, "detail": detail, "value": now,
                    "applies": d.applies("daily_run.\(key)") ?? NSNull(), "enabled": busy == nil, "reason": busy ?? NSNull(),
                    "choices": all.map { ["value": $0.0, "label": $0.1] }]
        }
        func times(_ keep: (String) -> Bool = { _ in true }) -> [(String, String)] { halfHours.filter(keep).map { ($0, $0) } }
        let paused = !c.snooze_until.isEmpty && c.snooze_until > dayStamp(Date())
        let pauses = [("1", "1 day"), ("3", "3 days"), ("7", "1 week"), ("14", "2 weeks")]
        return [
            row("first_at", "First run", todayText(run), c.first_at, times { $0 < c.second_at }),
            row("second_at", "Second try", "Only what the first run did not finish", c.second_at, times { $0 > c.first_at }),
            row("tuesday_at", "Tuesday run", "Weekly and monthly jobs, ready for your review", c.tuesday_at, times()),
            row("usage_limit", "Weekly usage limit", run.held.map { "Holding now: \($0)" } ?? "Jobs that use Claude wait above this",
                String(c.usage_limit), [50, 60, 70, 80, 85, 90, 95, 100].map { (String($0), "\($0)%") }),
            row("triage_cap", "Sessions triaged a day", "Three times as many when catching up",
                String(c.triage_cap), [0, 5, 10, 15, 20, 30].map { (String($0), $0 == 0 ? "none" : String($0)) }),
            row("snooze", "Pause", "Backups still run while paused", paused ? "paused" : "0",
                paused ? [("paused", "until \(dayName(c.snooze_until))"), ("0", "resume now")] + pauses : [("0", "not paused")] + pauses),
        ]
    }

    /// Today's results in counts, then the next start: "Today: 9 done, 2 held · next today at 19:00".
    private static func todayText(_ run: ConfigDoc.DailyRun) -> String {
        let counts = ["done", "failed", "held", "waiting", "running"].compactMap { state -> String? in
            let n = run.jobs.filter { $0.state == state }.count
            return n == 0 ? nil : "\(n) \(state)"
        }
        return (counts.isEmpty ? "" : "Today: " + counts.joined(separator: ", ") + " · ") + "next \(run.next)"
    }

    private static func dayStamp(_ day: Date) -> String {
        let f = DateFormatter(); f.locale = Locale(identifier: "en_US_POSIX"); f.dateFormat = "yyyy-MM-dd"
        return f.string(from: day)
    }

    private static func dayName(_ stamp: String) -> String {
        let f = DateFormatter(); f.locale = Locale(identifier: "en_US_POSIX"); f.dateFormat = "yyyy-MM-dd"
        guard let day = f.date(from: stamp) else { return stamp }
        f.dateFormat = "EEE d MMM"
        return f.string(from: day)
    }

    /// Whether the daily run can take this value. Its own command checks again before it saves.
    private static func validDailyRun(_ field: String, _ value: String) -> Bool {
        if field.hasSuffix("_at") { return value.range(of: "^([01][0-9]|2[0-3]):[0-5][0-9]$", options: .regularExpression) != nil }
        let ranges = ["usage_limit": 10...100, "triage_cap": 0...50, "snooze": 0...30]
        guard let n = Int(value), let range = ranges[field] else { return false }
        return range.contains(n)
    }

    /// The All settings tab: two columns of titled sections, each a list of name and value.
    static func allSettings(_ d: ConfigDoc, _ s: SettingsModel, jobs: [JobRow]) -> [String: Any] {
        func section(_ icon: String, _ title: String, _ rows: [[String]], note: String? = nil) -> [String: Any] {
            ["icon": icon, "title": title, "note": note ?? NSNull(), "rows": rows]
        }
        func rows(_ v: JSONValue?, skip: Set<String> = []) -> [[String]] {
            (v?.object ?? [:]).filter { !skip.contains($0.key) }.sorted { $0.key < $1.key }
                .map { [SettingsText.names[$0.key] ?? $0.key.replacingOccurrences(of: "_", with: " "), SettingsText.valueText($0.key, $0.value)] }
        }
        var when = [["Idle threshold in effect", hoursText(d.idle.effective_hours)], ["From settings.json", d.idle.override_hours.map(hoursText) ?? "not set"]]
        when += rows(d.config["idle"])
        when += d.schedules.map { [SettingsText.scheduleNames[$0.name] ?? $0.name, humanSchedule($0.fire_at) + (s.isOn($0, jobs: jobs) ? "" : " (paused)")] }
        var left = [section("clock", "When it runs", when), section("gauge", "Usage guard", rows(d.config["limits"]))]
        for m in ["dreaming", "metacog", "intuition", "introspection", "prospective"] {
            let on = d.config["modules"]?[m]?["enabled"]?.bool ?? false
            left.append(section("stack", "Module · \(SettingsText.moduleName(m))", rows(d.config["modules"]?[m], skip: ["enabled"]), note: on ? "on" : "off"))
        }
        let hooks = (d.hooks_installed ?? []).map { h -> [String] in
            let flag = d.config["hooks"]?[SettingsText.hookNames[h.event] ?? ""]?.bool ?? false
            return [h.event, (h.installed ? "installed" : "not installed") + (flag ? "" : " · off in config")]
        } + [["PreCompact", "not used: i-dream installs no hook for this event"]]
        let right = [
            section("card", "Spend", rows(d.config["budget"])),
            section("tray", "What it reads", rows(d.config["ingestion"])),
            section("link", "Claude Code hooks", hooks, note: "installed by i-dream hooks install"),
            section("lock", "Fixed in code", d.fixed.map { [SettingsText.fixedNames[$0.name] ?? $0.name, "\(Int($0.value)) \($0.unit)"] }, note: "changed only in the source"),
            section("doc", "Files", [["Config", d.config_path], ["Overrides", d.settings_path]]),
        ]
        return ["left": left, "right": right, "leftTitle": "What it does", "rightTitle": "How it is wired"]
    }

    /// Whether a value is one the key can take: true or false for a switch, a number of zero or more otherwise.
    static func valid(_ key: String, _ value: String, in d: ConfigDoc) -> Bool {
        guard d.settable.contains(where: { $0.key == key }) else { return false }
        if key.hasPrefix("daily_run.") { return validDailyRun(String(key.dropFirst("daily_run.".count)), value) }
        var v: JSONValue? = d.config
        for part in key.split(separator: ".") { v = v?[String(part)] }
        if case .bool = v { return value == "true" || value == "false" }
        guard let n = Double(value), n.isFinite, n >= 0 else { return false }
        return true
    }
}

/// Plain names and units for the config's keys, as the All settings tab shows them.
enum SettingsText {
    /// Plain names for config keys; anything missing falls back to the key with spaces.
    static let names: [String: String] = [
        "threshold_hours": "Idle threshold in the config file", "check_interval_minutes": "Checks for idle every",
        "activity_signal": "Activity marker file", "max_gap_hours": "Longest wait between cycles", "max_tokens_per_cycle": "Token cap per cycle",
        "max_runtime_minutes": "Runtime cap per cycle", "model": "Model", "model_heavy": "Model for heavy work",
        "use_claude_code_cli": "Calls go through the claude CLI", "claude_code_cli_path": "claude CLI path",
        "projects_dir": "Transcript folder", "max_sessions_per_scan": "Sessions read per scan",
        "max_concurrent_modules": "Modules run in parallel",
        "sws_enabled": "Pattern extraction (slow-wave)", "rem_enabled": "Linking patterns (REM)", "wake_enabled": "Promoting insights (wake)",
        "min_sessions_since_last": "New sessions needed before a pass",
        "wake_promotion_threshold": "Confidence to promote an insight", "auto_prune_weekly": "Weekly auto-prune",
        "auto_intentions_after_cycle": "Turn links into intentions after each cycle", "auto_intention_threshold": "Confidence for an auto intention",
        "drift_warnings": "Log confidence drift", "auto_snapshot_each_cycle": "Snapshot the graph each cycle",
        "sample_rate": "Sample rate", "triggered_sample_rate": "Sample rate after a trigger",
        "trigger_on_correction": "Sample after a correction", "trigger_on_multi_failure": "Sample after repeated failures",
        "max_samples_per_session": "Samples per session", "min_occurrences": "Occurrences before it counts",
        "decay_halflife_days": "Half-life", "priming_decay_hours": "Priming fades after", "max_valence_entries": "Entries kept",
        "report_interval_days": "Report every", "min_chains_for_report": "Chains needed for a report",
        "max_active_intentions": "Active intentions at most", "default_expiry_days": "Intentions expire after",
        "match_threshold": "Match threshold", "output_tokens_5h": "5-hour limit", "output_tokens_7d": "7-day limit",
        "warn_pct": "Warn at",
    ]
    static let scheduleNames: [String: String] = [
        "i-dream-reader-daily": "Daily recon", "i-dream-reader-weekly": "Weekly reader run",
        "gcc-daily": "Daily run", "gcc-daily-second": "Second try", "gcc-tuesday": "Tuesday run",
    ]
    static let fixedNames: [String: String] = [
        "reader_items_per_page": "Reader items per page", "reader_refile_after": "A filed item may return after",
        "pattern_store_cap": "Patterns kept at most", "nudge_decay_window": "Nudge effect window",
        "thread_auto_resolve": "Open threads resolve after", "status_cycle_window": "Cycles shown in status",
        "log_retention": "Logs kept for",
    ]
    static let hookNames: [String: String] = [
        "SessionStart": "session_start", "PostToolUse": "post_tool_use", "Stop": "stop",
        "UserPromptSubmit": "user_prompt_submit", "PreToolUse": "pre_tool_use",
    ]

    /// The unit a value is measured in, so no number stands alone.
    static func valueText(_ key: String, _ v: JSONValue) -> String {
        guard case .number(let n) = v else { return v.display }
        let whole = n == n.rounded() ? String(Int(n)) : String(n)
        if key.hasSuffix("_pct") || key.hasSuffix("sample_rate") { return "\(Int((n * 100).rounded()))%" }
        if key.hasSuffix("_minutes") { return "\(whole) min" }
        if key.hasSuffix("_hours") { return "\(whole) h" }
        if key.hasSuffix("_days") { return "\(whole) days" }
        if key.hasPrefix("output_tokens") || key == "max_tokens_per_cycle" { return n == 0 ? "off" : "\(Int(n).formatted()) tokens" }
        let counted: [String: String] = [
            "max_valence_entries": "entries", "max_sessions_per_scan": "sessions",
            "min_sessions_since_last": "sessions", "max_active_intentions": "intentions", "min_chains_for_report": "chains",
            "max_concurrent_modules": "modules", "min_occurrences": "times", "max_samples_per_session": "samples",
        ]
        if let unit = counted[key] { return "\(whole) \(unit)" }
        return whole
    }

    static func moduleName(_ m: String) -> String {
        ["metacog": "Metacognition", "prospective": "Intentions"][m] ?? m.capitalized
    }
}

/// Hours as a person reads them: "4 h", "0.5 h".
func hoursText(_ h: Double) -> String { h == h.rounded() ? "\(Int(h)) h" : String(format: "%.1f h", h) }

/// "daily@04:30" → "Every day at 04:30"; "weekly@wed@02:30" → "Wednesdays at 02:30".
func humanSchedule(_ s: String?) -> String {
    guard let s else { return "no schedule" }
    let p = s.split(separator: "@").map(String.init)
    let days = ["mon": "Mondays", "tue": "Tuesdays", "wed": "Wednesdays", "thu": "Thursdays", "fri": "Fridays", "sat": "Saturdays", "sun": "Sundays"]
    switch p.first {
    case "daily" where p.count == 2: return "Every day at \(p[1])"
    case "weekly" where p.count == 3: return "\(days[p[1]] ?? p[1]) at \(p[2])"
    default: return s
    }
}

