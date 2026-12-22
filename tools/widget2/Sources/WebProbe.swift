import AppKit
import WebKit

/// The HTML dashboard's two probe lanes.
///
///   i-dream-bar --probe <out> --export-fixture --fixture <status> <reader> [--verify v] [--index i] [--config c]
///   i-dream-bar --probe <out> --web [--perf] --fixture <status> <reader> [--verify v] [--config c] [--appearance light]
///
/// `--export-fixture` writes `<out>/fixture/*.js`: the exact section bytes the
/// app would serve, Swift's answers for a few Flow ranges, and demo rows, for
/// the browser lane (`checks/web-frames.sh`, `checks/web-drive.sh`).
///
/// `--web` loads the shipped bundle in a real web view in an offscreen,
/// borderless window that never activates the app, with recorders in place of
/// every native side effect, and drives it: the bridge and its refusals, every
/// dive with where it landed, ranges, the snapshot across close and reopen,
/// teardown. It writes PASS, FAIL, NOTE and INFO lines to `<out>/web-<ap>.log`
/// and snapshots beside them. Exit status is the number of FAIL lines.
/// Design: SPEC.md §2.7.
@MainActor
enum WebProbe {
    static func run(args: [String]) -> Int32 {
        let out = URL(fileURLWithPath: args[0])
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        let dark = !(args.firstIndex(of: "--appearance").map { args[safe: $0 + 1] == "light" } ?? false)
        let tag = dark ? "dark" : "light"
        var fixture: (status: URL, reader: URL)?
        if let i = args.firstIndex(of: "--fixture"), let a = args[safe: i + 1], let b = args[safe: i + 2] {
            fixture = (URL(fileURLWithPath: a), URL(fileURLWithPath: b))
        }
        let indexFile = args.firstIndex(of: "--index").flatMap { args[safe: $0 + 1] }.map { URL(fileURLWithPath: $0) }
        // A saved `config --json`: Settings reads it instead of the CLI, and every command it runs goes to a recorder.
        let configFile = args.firstIndex(of: "--config").flatMap { args[safe: $0 + 1] }.map { URL(fileURLWithPath: $0) }
        let verify = args.firstIndex(of: "--verify").flatMap { args[safe: $0 + 1] }
            .flatMap { AppModel.fetchVerify(file: URL(fileURLWithPath: $0)) }

        _ = NSApplication.shared
        NSApp.setActivationPolicy(.accessory)
        NSApp.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)

        // `--look <id>` wears that look from the first open (the perf lane runs once per look).
        let look = args.firstIndex(of: "--look").flatMap { args[safe: $0 + 1] }
        // The probe's own defaults, so a run never moves the installed app's last look or settings.
        // A run with its own look has its own suite, so probes of different looks can run side by side.
        let suite = UserDefaults(suiteName: "dev.i-dream.bar.probe" + (look.map { ".\($0)" } ?? ""))!
        for k in [AppModel.lookKey, AppModel.historyKey, "ui.scale", "ui.appearance", "ui.settingsTab", Looks.themeKey, Looks.shuffleKey, DockPresence.switcherKey]
            + Looks.paletteValues.keys { suite.removeObject(forKey: k) }

        if let look { suite.set(look, forKey: Looks.themeKey) }

        guard case .ok(let status, let reader, let at) = AppModel.fetch(fixture: fixture) else {
            FileHandle.standardError.write(Data("probe: status or reader could not be read\n".utf8))
            return 1
        }
        let now = Date()
        func model() -> AppModel {
            let m = AppModel()
            m.defaults = suite
            m.openLogEnabled = false
            m.openURL = { _ in }
            // Promote and demote write real state: every CLI call the lane makes goes to a recorder.
            m.runCLI = CLIRecorder.shared.run
            m.record = RecordBuilder.build(status: status, reader: reader, now: now, fetchedAt: at, lastLook: m.lastLook, verify: verify)
            m.reading = .fresh(at)
            // A first look has nothing to compare, so Changes would be empty: the changes since an
            // older look stand in, unseen, and are kept in the probe's own history.
            let older = olderLookChanges(m.record!, status: status)
            m.record?.since.changes = older
            m.recordChanges(older)
            // Swift resolves an id chip's openId with its own index, as the app does; the page
            // searches the same bytes.
            m.keepIndexBytes = true
            if let indexFile { m.indexFixture = indexFile; m.loadIndex(sync: true) }
            // Settings writes config, schedules and the daemon: here every command goes to a recorder,
            // the report comes from the saved file, and the account-wide gate reads absent so the guard's controls show.
            m.settings.runCommand = SettingsRecorder.shared.run
            m.settings.accountGate = { false }
            if let configFile { m.settings.configFile = configFile; m.settings.load(sync: true) }
            return m
        }

        if args.contains("--export-fixture") {
            return exportFixture(model(), out: out.appendingPathComponent("fixture"), indexFile: indexFile)
        }
        var lane = Lane(out: out, tag: tag)
        // `--idle <seconds>` is how long the closed app idles in the perf lane (the spec's figure is 300).
        lane.idleSecs = args.firstIndex(of: "--idle").flatMap { args[safe: $0 + 1] }.flatMap(Double.init) ?? 30
        if args.contains("--perf-switch") { lane.switchOnly(model()) } else if args.contains("--perf-stress") { lane.stressOnly(model()) } else if args.contains("--perf-only") { lane.perfOnly(model()) } else { lane.run(model: model, status: status, perf: args.contains("--perf")) }
        return lane.finish()
    }

    /// Stands in for `i-dream` in the WebKit lane: records each call's arguments and answers
    /// as a successful run would, after `delay`, so a promotion's busy state can be seen.
    final class CLIRecorder: @unchecked Sendable {
        static let shared = CLIRecorder()
        private let lock = NSLock()
        private var _calls: [[String]] = []
        var delay: TimeInterval = 0
        var calls: [[String]] { lock.lock(); defer { lock.unlock() }; return _calls }
        func reset() { lock.lock(); _calls = []; lock.unlock() }
        func run(_ args: [String]) -> (ok: Bool, out: String) {
            lock.lock(); _calls.append(args); let d = delay; lock.unlock()
            if d > 0 { Thread.sleep(forTimeInterval: d) }
            return (true, "✓ recorded, not run (probe)")
        }
    }

    /// Stands in for the commands Settings runs (`i-dream config set`, `service start`, gcc-schedule)
    /// and for the Dock switch and Forget my last look. Records each; a value in `reject` or a key in
    /// `failKeys` fails as the CLI would turn it down.
    final class SettingsRecorder: @unchecked Sendable {
        static let shared = SettingsRecorder()
        private let lock = NSLock()
        private var _calls: [[String]] = []
        var delay: TimeInterval = 0
        var reject: Set<String> = ["999999999"]
        var failKeys: Set<String> = []
        var docks: [Bool] = []
        var forgot = 0
        var calls: [[String]] { lock.lock(); defer { lock.unlock() }; return _calls }
        func reset() { lock.lock(); _calls = []; docks = []; forgot = 0; failKeys = []; delay = 0; lock.unlock() }
        func run(_ exe: String, _ args: [String]) -> ShellResult {
            lock.lock(); _calls.append([(exe as NSString).lastPathComponent] + args); let d = delay, bad = reject.union(failKeys); lock.unlock()
            if d > 0 { Thread.sleep(forTimeInterval: d) }
            let name = (exe as NSString).lastPathComponent + " " + (args.first ?? "")
            if args.contains(where: bad.contains) { return ShellResult(err: "error: value turned down (probe stand-in)", status: 1, name: name) }
            return ShellResult(status: 0, name: name)
        }
    }

    /// Swift's Settings section in each state today's report does not show: a change saving, one
    /// that failed, a change waiting for a restart, the guard while the account-wide gate is in
    /// charge, no scheduler tool, the first read, and a read that failed.
    static func settingsDemo(_ m: AppModel) -> [String: Any] {
        let jobs = m.record?.jobs ?? []
        func variant(_ change: (SettingsModel) -> Void) -> [String: Any] {
            let s = SettingsModel()
            s.doc = m.settings.doc
            s.accountGate = { false }
            s.binary = m.settings.binary
            s.scheduleToolPath = m.settings.scheduleToolPath
            change(s)
            return SettingsExport.build(s, jobs: jobs, dock: false, cli: s.binary())
        }
        return [
            "busy": variant { $0.busy = "Saving the setting" },
            "failed": variant { $0.error = "Not done: config set did not finish in 40 s. Try again, or run the same command in a terminal" },
            "pending": variant { $0.pendingRestart = ["limits.warn_pct"]; $0.notice = "saved" },
            "inactive": variant { $0.accountGate = { true } },
            "noTool": variant { $0.scheduleToolPath = { nil } },
            "loading": variant { $0.doc = nil },
            "loadFailed": variant { $0.doc = nil; $0.binary = { nil }; $0.error = "the i-dream CLI is not installed" },
        ]
    }

    // MARK: fixture

    static func expected(_ r: Record) -> [String: Any] {
        let win = WindowDoc.flowWindow(r)
        let last2 = r.now.addingTimeInterval(-2 * 86400)...min(r.now, win.upperBound.addingTimeInterval(-1))
        // An hour of the week in which nothing ranged happened.
        var empty: ClosedRange<Date>?
        for h in 0..<(7 * 24) {
            let a = win.lowerBound.addingTimeInterval(Double(h) * 3600), rg = a...a.addingTimeInterval(3599)
            let ranged = WindowDoc.stages(r, range: rg).filter { $0["ranged"] as? Bool == true }
            if ranged.allSatisfy({ ($0["n"] as? Int) == 0 }) && !r.cycles.contains(where: { rg.contains($0.at) }) { empty = rg; break }
        }
        func entry(_ name: String, _ rg: ClosedRange<Date>?) -> [String: Any] {
            ["name": name,
             "range": rg.map { ["from": WindowDoc.ms($0.lowerBound), "to": WindowDoc.ms($0.upperBound)] } ?? NSNull(),
             "stages": WindowDoc.stages(r, range: rg.map { Date(timeIntervalSince1970: WindowDoc.ms($0.lowerBound) / 1000)...Date(timeIntervalSince1970: WindowDoc.ms($0.upperBound) / 1000) }),
             "rangeText": rg.map { WindowDoc.rangeText($0) } ?? NSNull()]
        }
        var ranges = [entry("no range", nil), entry("the last two days", last2)]
        if let empty { ranges.append(entry("an empty range", empty)) }
        let marks = r.cycles.filter { win.contains($0.at) }
        return [
            "flowRanges": ranges,
            "ordinaryCycle": marks.last { $0.kind == "cycle" }?.id ?? marks.last?.id ?? NSNull(),
            "readerRun": marks.last { $0.kind == "reader" && $0.dive != nil }?.id ?? NSNull(),
        ]
    }

    /// Swift's own rows and chip counts for twelve Patterns filter states,
    /// including intersecting category and trend filters: what the page's
    /// select.js must equal.
    static func patternStates(_ m: AppModel) -> [[String: Any]] {
        guard let r = m.record else { return [] }
        let cats = r.patternsByCategory.keys.sorted()
        let idq = String(r.patterns.first?.id.prefix(6) ?? "")
        let states: [(String, PatternFilter)] = [
            ("no filter", PatternFilter()),
            ("one category", PatternFilter(cats: ["approach"])),
            ("two categories", PatternFilter(cats: ["approach", "domain"])),
            ("worsening", PatternFilter(trends: ["worsening"])),
            ("two trends", PatternFilter(trends: ["new", "steady"])),
            ("category and trend", PatternFilter(cats: ["user-preference"], trends: ["worsening"])),
            ("two categories and two trends", PatternFilter(cats: ["approach", "tool-use"], trends: ["reinforced", "easing"])),
            ("search text", PatternFilter(search: "verif")),
            ("search and category", PatternFilter(search: "The", cats: ["user-preference"])),
            ("search by id", PatternFilter(search: idq)),
            ("search with no match", PatternFilter(search: "zzzz-nothing")),
            ("all three", PatternFilter(search: "a", cats: ["architecture", "domain"], trends: ["quiet", "steady"])),
        ]
        return states.map { name, f in
            var cc: [String: Int] = [:], tc: [String: Int] = [:]
            for c in cats { var g = f; g.cats.insert(c); cc[c] = m.patternRows(g).count }
            for t in WindowDoc.trendOrder { var g = f; g.trends.insert(t); tc[t] = m.patternRows(g).count }
            return ["name": name, "filter": ["search": f.search, "cats": f.cats.sorted(), "trends": f.trends.sorted()],
                    "ids": m.patternRows(f).map(\.id), "cats": cc, "trends": tc]
        }
    }

    /// Swift's own rows and chip counts for twelve Ledger filter states: one
    /// health, two healths, retired (which brings the collapsed rows in), lane,
    /// domain, health and kind together, and search over name, reason,
    /// consumer and path. What the page's select.js must equal.
    static func ledgerStates(_ m: AppModel) -> [[String: Any]] {
        guard let r = m.record else { return [] }
        let all = r.sources + r.retired
        // A search word taken from the data, so it matches whatever today's record holds.
        let consumerWord = all.compactMap { $0.consumer.split(separator: " ").first.map(String.init) }.first { $0.count >= 4 } ?? "reader"
        let pathBit = all.compactMap(\.path).first.map { String(($0 as NSString).lastPathComponent.prefix(5)) } ?? "jsonl"
        let states: [(String, LedgerFilter)] = [
            ("no filter", LedgerFilter()),
            ("fresh", LedgerFilter(states: [.fresh])),
            ("stale", LedgerFilter(states: [.stale])),
            ("stale or dead", LedgerFilter(states: [.stale, .dead])),
            ("retired", LedgerFilter(states: [.retired])),
            ("lane", LedgerFilter(kinds: ["lane"])),
            ("domain", LedgerFilter(kinds: ["domain"])),
            ("lane or domain", LedgerFilter(kinds: ["lane", "domain"])),
            ("fresh and domain", LedgerFilter(states: [.fresh], kinds: ["domain"])),
            ("search a consumer word", LedgerFilter(search: consumerWord)),
            ("search a path piece, with idle and lane", LedgerFilter(search: pathBit, states: [.idle, .fresh], kinds: ["lane"])),
            ("search with no match", LedgerFilter(search: "zzzz-nothing")),
        ]
        return states.map { name, f in
            var sc: [String: Int] = [:], kc: [String: Int] = [:]
            for h in Health.allCases { var g = f; g.states.insert(h); sc[h.rawValue] = m.ledgerRows(g).count }
            for k in ["lane", "domain"] { var g = f; g.kinds.insert(k); kc[k] = m.ledgerRows(g).count }
            return ["name": name, "filter": ["search": f.search, "states": f.states.map(\.rawValue).sorted(), "kinds": f.kinds.sorted()],
                    "ids": m.ledgerRows(f).map(\.id), "states": sc, "kinds": kc]
        }
    }

    /// Swift's own cards and chip counts for twelve Reader filter states: kinds,
    /// domains, both, search over title, reason and join key, and an older
    /// run. Chip counts cover the kinds and domains of the filter's run, as the
    /// pane draws them. What the page's select.js must equal.
    static func readerStates(_ m: AppModel) -> [[String: Any]] {
        guard let r = m.record else { return [] }
        let latest = r.runs.first?.week
        let inLatest = r.findings.filter { $0.week == latest }
        let kinds = Array(Set(inLatest.map(\.kind))).sorted()
        let domains = Array(Set(inLatest.flatMap(\.joinedDomains))).sorted()
        // Search words taken from the data, so they match whatever today's record holds.
        let titleWord = inLatest.compactMap { $0.title.split(separator: " ").map(String.init).first { $0.count >= 5 } }.first ?? "the"
        let whyWord = inLatest.compactMap { $0.why.split(separator: " ").map(String.init).last { $0.count >= 6 } }.first ?? "because"
        let keyBit = inLatest.compactMap(\.key).first.map { String($0.prefix(6)) } ?? "atone"
        let older = r.runs.dropFirst().first?.week
        let states: [(String, ReaderFilter)] = [
            ("no filter", ReaderFilter()),
            ("one kind", ReaderFilter(kinds: Set(kinds.prefix(1)))),
            ("two kinds", ReaderFilter(kinds: Set(kinds.prefix(2)))),
            ("one domain", ReaderFilter(domains: Set(domains.prefix(1)))),
            ("two domains", ReaderFilter(domains: Set(domains.suffix(2)))),
            ("kind and domain", ReaderFilter(kinds: Set(kinds.suffix(1)), domains: Set(domains.prefix(1)))),
            ("search a title word", ReaderFilter(search: titleWord.uppercased())),
            ("search a reason word", ReaderFilter(search: whyWord)),
            ("search a join key piece", ReaderFilter(search: keyBit)),
            ("an older run", ReaderFilter(run: older)),
            ("an older run with a kind", ReaderFilter(kinds: ["structural-need"], run: older)),
            ("search with no match", ReaderFilter(search: "zzzz-nothing")),
        ]
        return states.map { name, f in
            let inRun = r.findings.filter { $0.week == (f.run ?? latest) }
            var kc: [String: Int] = [:], dc: [String: Int] = [:]
            for k in Set(inRun.map(\.kind)) { var g = f; g.kinds.insert(k); kc[k] = m.readerCards(g).count }
            for d in Set(inRun.flatMap(\.joinedDomains)) { var g = f; g.domains.insert(d); dc[d] = m.readerCards(g).count }
            return ["name": name, "filter": ["search": f.search, "kinds": f.kinds.sorted(), "domains": f.domains.sorted(), "run": f.run.map { $0 as Any } ?? NSNull()],
                    "ids": m.readerCards(f).map(\.id), "kinds": kc, "domains": dc]
        }
    }

    /// Swift's own effect rows, in order, and group chip counts for twelve
    /// Landing filter states: each group alone, two together, and search over
    /// the slug. What the page's select.js must equal.
    static func landingStates(_ m: AppModel) -> [[String: Any]] {
        guard let r = m.record else { return [] }
        let groups = ["worsening", "easing", "flat", "credited", "unattributed", "gate candidate"]
        let bit = r.effects.first.map { String($0.slug.split(separator: "-").first ?? "") } ?? "a"
        var states: [(String, LandingFilter)] = [("no filter", LandingFilter())]
        states += groups.map { ($0, LandingFilter(groups: [$0])) }
        states += [
            ("worsening or easing", LandingFilter(groups: ["worsening", "easing"])),
            ("credited or gate candidate", LandingFilter(groups: ["credited", "gate candidate"])),
            ("search a slug piece", LandingFilter(search: bit.uppercased())),
            ("search with flat", LandingFilter(search: "e", groups: ["flat"])),
            ("search with no match", LandingFilter(search: "zzzz-nothing")),
        ]
        return states.map { name, f in
            var gc: [String: Int] = [:]
            for g in groups { var x = f; x.groups.insert(g); gc[g] = m.landingEffects(x).count }
            return ["name": name, "filter": ["search": f.search, "groups": f.groups.sorted()],
                    "ids": m.landingEffects(f).map(\.slug), "groups": gc]
        }
    }

    /// The changes since a look two days back that saw all but one recon cluster,
    /// one awaiting item and one live hint fewer, and every slug one lower: a row
    /// of most change kinds, whatever today's record holds.
    static func olderLookChanges(_ r: Record, status: StatusDoc) -> [Change] {
        let look = LastLook(at: r.now.addingTimeInterval(-2 * 86400), clusterIds: Array(r.reconClusters.map(\.id).dropFirst()), landed: 0,
                            awaitingItems: max(0, r.awaitingItems - 1), week: "an older week",
                            slugLast7: Dictionary(r.effects.map { ($0.slug, $0.last7 + 1) }, uniquingKeysWith: { a, _ in a }),
                            liveIds: (status.interventions.live_items ?? []).dropFirst().map(\.id), proposalStatus: [:])
        return RecordBuilder.changes(r, since: look, status: status)
    }

    /// Swift's own search results for twelve queries: each group's kind, total,
    /// shown items in order, and where each shown item lives. What the page's
    /// select.js must equal. Words come from today's index and record.
    static func searchStates(_ m: AppModel) -> [[String: Any]] {
        guard let doc = m.index, let r = m.record else { return [] }
        let pattern = String(r.patterns.first?.id.prefix(8) ?? "")
        let finding = r.findings.first?.cluster ?? "c-"
        let slug = r.effects.first?.slug ?? "atone"
        let drawn = Set(r.patterns.map(\.id))
        let deep = doc.entries.first { $0.kind == "pattern" && !drawn.contains($0.id) }
        let deepWords = deep.map { $0.title.split(separator: " ").filter { $0.count > 4 }.prefix(2).joined(separator: " ") } ?? "agent"
        let queries = ["", "claim", "CLAIM reading", "hook", pattern.uppercased(), finding, slug, deepWords,
                       "nudge", "  verify   the ", "zzzz-nothing", "e"]
        return queries.map { q in
            let groups = SearchIndex.results(doc, q)
            return ["query": q, "flat": SearchIndex.flat(groups).count,
                    "groups": groups.map { g in
                        ["kind": g.kind, "total": g.total, "uids": g.shown.map(\.uid),
                         "homes": g.shown.map { e in m.home(e).map { WindowDoc.diveDict($0) as Any } ?? NSNull() }] as [String: Any]
                    }]
        }
    }

    /// Swift's own rows for each list home under a few filters (none, the commonest
    /// chip, a word from the newest row, both, and no match): how many rows, the
    /// first 200 in order, the "N more" line, every chip value's count, and which
    /// row an opened row past the 200 puts first. What the page's select.js must equal.
    static func listStates(_ m: AppModel) -> [[String: Any]] {
        guard let doc = m.index else { return [] }
        var out: [[String: Any]] = []
        for p in Pane.lists {
            guard let spec = ListSpec.of(p) else { continue }
            let saved = m.lists[p]
            m.lists[p] = ListState()
            let all = m.listRows(p)
            let word = all.first.flatMap { e in e.title.split(separator: " ").map(String.init).first { $0.count > 4 } } ?? "the"
            let col = spec.chipColumn
            let kindRows = doc.entries.filter { spec.kinds.contains($0.kind) }
            let counts = col.map { c in Dictionary(grouping: kindRows, by: { $0.fields?[c] ?? "?" }).mapValues(\.count) } ?? [:]
            let top = counts.sorted { $0.value != $1.value ? $0.value > $1.value : $0.key < $1.key }.first?.key
            var states: [(String, ListState)] = [("no filter", ListState()), ("a word from the newest row", ListState(search: word.uppercased())),
                                                 ("no match", ListState(search: "zzzz-nothing"))]
            if let top {
                states.append(("the commonest chip", ListState(chip: top)))
                states.append(("the commonest chip and a word", ListState(search: word, chip: top)))
            }
            for (name, st) in states {
                m.lists[p] = st
                let rows = m.listRows(p)
                out.append(["pane": p.rawValue, "name": name, "filter": ["search": st.search, "chip": st.chip.map { $0 as Any } ?? NSNull()],
                            "count": rows.count, "ids": rows.prefix(ListPane.cap).map(\.id),
                            "more": rows.count > ListPane.cap ? "\((rows.count - ListPane.cap).formatted(.number.locale(Locale(identifier: "en_US")))) more; narrow the search to see them" : NSNull(),
                            "chips": counts])
            }
            // An opened row past the first 200: drawn first, pinned.
            m.lists[p] = ListState()
            if let deep = m.listRows(p).dropFirst(ListPane.cap).first {
                m.lists[p] = ListState(expanded: deep.id)
                out.append(["pane": p.rawValue, "name": "an opened row past the first 200", "filter": ["search": "", "chip": NSNull()],
                            "expanded": deep.id, "visibleFirst": m.visibleRows(p).first?.id ?? NSNull(), "count": m.listRows(p).count])
            }
            m.lists[p] = saved
        }
        return out
    }

    /// How an id with several kinds resolves, and how the card names a link: Swift's `resolve` and first-by-id.
    static func resolveStates(_ m: AppModel) -> [[String: Any]] {
        guard let doc = m.index else { return [] }
        let shared = doc.byId.filter { $0.value.count > 1 }.keys.sorted().prefix(20)
        // Linked ids from every kind that links, spread across the index rather than its first rows.
        let all = Array(Set(doc.entries.flatMap { $0.related ?? [] })).sorted()
        let linked = stride(from: 0, to: all.count, by: max(1, all.count / 40)).map { all[$0] }
        return (Array(shared) + linked + ["zzzz-no-such-id"]).map { id in
            ["id": id, "resolves": AppModel.resolve(id, in: doc)?.uid ?? NSNull(),
             "first": doc.entries.first { $0.id == id }?.uid ?? NSNull()]
        }
    }

    /// Findings copied from the record with one fact changed each, so every
    /// chain state is drawn whatever today's data holds.
    static func demoChain(_ r: Record) -> [[String: Any]] {
        guard let base = r.findings.first else { return [] }
        let slugs = r.effects.map(\.slug)
        let url = r.runs.compactMap(\.page_url).first.flatMap(URL.init(string:)) ?? URL(string: "https://example.invalid/page")!
        func f(_ i: Int, _ change: (inout Finding) -> Void) -> Finding {
            var x = r.findings[safe: i] ?? base
            x.cluster = "c-demo-\(i)"
            change(&x)
            return x
        }
        let rows: [Finding] = [
            f(0) { $0.outcome = "filed"; $0.proposalStatus = "open"; $0.pageSlug = "2026-W49"; $0.key = slugs[safe: 0] },
            f(1) { $0.outcome = nil; $0.awaiting = true; $0.pageURL = url; $0.pageSlug = "2026-W50"; $0.key = nil },
            f(2) { $0.outcome = nil; $0.awaiting = false; $0.pageSlug = "2026-W48"; $0.key = slugs[safe: 1] },
            f(3) { $0.outcome = nil; $0.awaiting = false; $0.pageSlug = nil; $0.key = nil },
            f(4) { $0.outcome = "filed"; $0.proposalStatus = "done"; $0.pageSlug = "2026-W47"; $0.key = slugs[safe: 2] },
            f(5) { $0.outcome = "armed"; $0.proposalStatus = nil; $0.pageSlug = "2026-W47"; $0.key = nil },
        ]
        return rows.map { WindowDoc.chainRow(r, $0) }
    }

    static func exportFixture(_ m: AppModel, out: URL, indexFile: URL?) -> Int32 {
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        let doc = WindowDoc(model: m)
        doc.rebuild()
        let r = m.record!
        var lines: [String] = []
        func write(_ name: String, _ body: Data) {
            var d = Data("window.__FIXTURE__ = window.__FIXTURE__ || {};\nwindow.__FIXTURE__.\(name) = ".utf8)
            d.append(body)
            d.append(Data(";\n".utf8))
            try? d.write(to: out.appendingPathComponent("\(name).js"))
            lines.append("wrote \(name).js (\(d.count) bytes)")
        }
        var rec = Data(#"{"sections":{"#.utf8)
        for (i, name) in doc.sections.keys.sorted().enumerated() {
            rec.append(Data("\(i == 0 ? "" : ",")\"\(name)\":".utf8))
            rec.append(doc.sections[name]!.bytes)
        }
        rec.append(Data("}}".utf8))
        write("record", rec)
        let json = { (o: Any) in (try? JSONSerialization.data(withJSONObject: o, options: [.sortedKeys])) ?? Data("null".utf8) }
        var exp = expected(r)
        exp["patternStates"] = patternStates(m)
        exp["ledgerStates"] = ledgerStates(m)
        exp["readerStates"] = readerStates(m)
        exp["landingStates"] = landingStates(m)
        exp["searchStates"] = searchStates(m)
        exp["resolveStates"] = resolveStates(m)
        exp["listStates"] = listStates(m)
        write("expected", json(exp))
        let reading: [String: Any] = [
            "loading": ["state": "loading"],
            "failed": ["state": "failed", "why": "i-dream status --json did not finish in 25 s"],
            "unavailable": ["state": "unavailable", "why": "the i-dream CLI is not installed (looked in ~/.local/bin, ~/.cargo/bin, /opt/homebrew/bin)"],
        ]
        write("demo", json(["chain": demoChain(r), "reading": reading, "settings": settingsDemo(m)]))
        write("config", Data("{}".utf8))
        if let indexFile, let bytes = try? Data(contentsOf: indexFile) { write("index", bytes) }
        print(lines.joined(separator: "\n"))
        return 0
    }

    // MARK: the WebKit lane

    @MainActor struct Lane {
        let out: URL
        let tag: String
        var lines: [String] = []
        /// How long the perf lane lets the closed app idle.
        var idleSecs: TimeInterval = 30

        init(out: URL, tag: String) { self.out = out; self.tag = tag }

        mutating func check(_ ok: Bool, _ name: String, _ detail: String = "") {
            lines.append("\(ok ? "PASS" : "FAIL") \(name)\(detail.isEmpty ? "" : ": \(detail)")")
        }
        mutating func info(_ s: String) { lines.append("INFO \(s)") }
        mutating func note(_ s: String) { lines.append("NOTE \(s)") }

        func finish() -> Int32 {
            let fails = lines.filter { $0.hasPrefix("FAIL") }.count
            let text = lines.joined(separator: "\n") + "\n\(fails == 0 ? "all passed" : "\(fails) failed")\n"
            try? text.write(to: out.appendingPathComponent("web-\(tag).log"), atomically: true, encoding: .utf8)
            print(text, terminator: "")
            return Int32(fails)
        }

        mutating func run(model makeModel: () -> AppModel, status: StatusDoc, perf: Bool) {
            guard let res = Bundle.main.resourceURL?.appendingPathComponent("web"),
                  FileManager.default.fileExists(atPath: res.appendingPathComponent("index.html").path) else {
                check(false, "bundle ships web/index.html", "run from build/i-dream-bar.app/Contents/MacOS")
                return
            }
            // The source tree's web/test/, for the drive and the sub-frame fixture; never in the bundle.
            let src = Bundle.main.bundleURL.deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("web/test")
            let fm = FileManager.default
            check(!fm.fileExists(atPath: res.appendingPathComponent("test").path) && fm.fileExists(atPath: res.appendingPathComponent("manifest.json").path)
                  && fm.fileExists(atPath: res.appendingPathComponent("index.html").path),
                  "bundle ships index.html and manifest.json and leaves out web/test")

            let m = makeModel()
            let dash = WebDashboard(model: m, root: res, offscreen: true)
            dash.testRoot = src
            dash.layoutDir = freshLayoutDir()
            var opened: [URL] = []
            var copied: [String] = []
            dash.openURL = { opened.append($0) }
            dash.copyText = { copied.append($0) }
            m.webOpen = { [weak dash] d in dash?.open(d) }
            m.openDashboard = { [weak dash] in dash?.show() }
            // The Dock switch and Forget my last look write the owner's defaults: recorded here, in the probe's own suite.
            let sr = SettingsRecorder.shared
            sr.reset()
            dash.setDock = { [weak m] on in sr.docks.append(on); m?.defaults.set(on, forKey: DockPresence.switcherKey) }
            dash.forgetLook = { _ in sr.forgot += 1 }
            let r = m.record!
            var pid: pid_t?

            // 0. The window with nothing to show yet, and the ways a page can fail to come up.
            autoreleasepool { startFailures(res: res, src: src, makeModel: makeModel, dash: dash, m: m) }

            // 1. Cold open with a forced 500 on the first data fetch: the cover offers Retry, and Retry loads.
            autoreleasepool {
                dash.failNextData = true
                dash.show()
                let failed = WebProbe.waitUntil(10) { dash.coverShowsRetry }
                check(failed && dash.coverText.contains("did not load"), "forced 500 on the first data fetch shows the Retry cover", "'\(dash.coverText)'")
                saveNative(dash.window?.contentView, "native-wait-load-failed-\(tag).png")
                dash.retryButton?.performClick(nil)
                let ready = WebProbe.waitUntil(10) { dash.ready }
                check(ready && dash.coverHidden, "Retry loads the page and the cover goes", "events \(dash.events.suffix(4))")
            }
            // 1a. A dive that opened the window is not lost to a failed first fetch: Retry still lands it.
            autoreleasepool { dash.requestClose() }
            _ = WebProbe.waitUntil(1) { false }
            autoreleasepool {
                dash.failNextData = true
                dash.open(Dive(pane: .ledger))
                let failed = WebProbe.waitUntil(10) { dash.coverShowsRetry }
                dash.retryButton?.performClick(nil)
                let ready = WebProbe.waitUntil(10) { dash.ready }
                let landed = WebProbe.waitUntil(3) { (WebProbe.js(dash.web, "return app.pane()") as? String) == "ledger" }
                check(failed && ready && landed, "a dive that opened the window survives a failed first fetch: after Retry the pane is Ledger", "failed \(failed), ready \(ready), pane \(WebProbe.js(dash.web, "return app.pane()") ?? "?"), events \(dash.events.suffix(4))")
            }
            // 1b. A section that moves on between the manifest and its first fetch (404) is asked for again, and the page comes up with the dive.
            autoreleasepool { dash.requestClose() }
            _ = WebProbe.waitUntil(1) { false }
            autoreleasepool {
                dash.staleNextData = true
                dash.open(Dive(pane: .reader))
                let ready = WebProbe.waitUntil(10) { dash.ready }
                let landed = WebProbe.waitUntil(3) { (WebProbe.js(dash.web, "return app.pane()") as? String) == "reader" }
                check(ready && landed && !dash.coverShowsRetry, "a 404 on a first fetch is reconciled by the page: no Retry cover, and the dive lands on Reader", "ready \(ready), pane \(WebProbe.js(dash.web, "return app.pane()") ?? "?"), events \(dash.events.suffix(4))")
                dash.open(Dive(pane: .flow))
                _ = WebProbe.waitUntil(0.5) { false }
            }
            // A clean cold open, timed.
            autoreleasepool { dash.requestClose() }
            _ = WebProbe.waitUntil(1) { false }
            autoreleasepool {
                dash.show()
                let ready = WebProbe.waitUntil(10) { dash.ready }
                check(ready, "ready in \(dash.openMs ?? -1) ms", "page t0 \(Int(dash.pageTimes["t0"] ?? -1)) ms, first data at \(Int(dash.pageTimes["firstData"] ?? -1)) ms after t0")
                // The record existed before the page loaded: its numbers are on screen with no refresh.
                let heads = (WebProbe.js(dash.web, "return app.flow.state().headlines") as? [String]) ?? []
                let want = (WindowDoc.stages(r, range: nil).map { "\($0["n"] as? Int ?? -1)" })
                check(heads == want, "a preloaded record renders its data without a refresh", "headlines \(heads), want \(want)")
                let fonts = WebProbe.js(dash.web, "await document.fonts.ready; return [document.fonts.check(\"16px 'EB Garamond'\"), document.fonts.check(\"12px 'IBM Plex Mono'\")]") as? [Bool]
                check(fonts == [true, true], "the bundled fonts load under the CSP", "\(fonts ?? [])")
                let inlineCSP = WebProbe.js(dash.web, "const s = document.createElement('script'); s.textContent = 'window.__inl = 1'; document.head.append(s); return window.__inl === 1") as? Bool
                check(inlineCSP == false, "the CSP blocks an inline script")
                pid = WebProbe.contentPid(dash.web)
                check(pid.map { kill($0, 0) == 0 } ?? false, "content-process pid attributed and alive while open", "pid \(pid.map(String.init) ?? "none")")
                snapshot(dash, "native-flow-\(tag).png")
            }

            // 1b. Patterns: the first open lays the map out and stores it; the next open reads it back.
            autoreleasepool { patternsLayout(dash, m) }

            // 2. Bridge refusals.
            autoreleasepool {
                let unk = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: 'run.job', args: {name: 'x'}})") as? [String: Any]
                check(unk?["error"] as? String == "refused", "bridge refuses unknown action")
                let badURL = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: 'openURL', args: {url: 'https://evil.example/'}})") as? [String: Any]
                check(badURL?["error"] as? String == "refused" && opened.isEmpty, "bridge refuses a link the record does not name")
                let badRange = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: 'setFlowRange', args: {from: 0, to: 1000}})") as? [String: Any]
                check(badRange?["error"] as? String == "refused", "bridge refuses a range outside the journal window")
                let badUI = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: 'ui.set', args: {key: 'ui.scale', value: 'XXL'}})") as? [String: Any]
                check(badUI?["error"] as? String == "refused", "bridge refuses a setting value outside its set")
                let badNative = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: 'nav.native', args: {pane: 'flow'}})") as? [String: Any]
                check(badNative?["error"] as? String == "refused", "bridge refuses nav.native: the window has no native pane left")
                if let u = r.findings.compactMap(\.pageURL).first ?? r.runs.compactMap(\.page_url).first.flatMap(URL.init(string:)) {
                    let okURL = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: 'openURL', args: {url: u}})", ["u": u.absoluteString]) as? [String: Any]
                    check(okURL?["ok"] as? Bool == true && opened.last == u, "openURL opens a page the record names, through the recorder", u.absoluteString)
                } else { note("no page URL in the record: an allowed openURL was not exercised") }
            }

            // 3. setFlowRange equals flowSum and the run filters for the same range.
            autoreleasepool {
                let rg = r.now.addingTimeInterval(-2 * 86400)...min(r.now, WindowDoc.flowWindow(r).upperBound.addingTimeInterval(-1))
                let from = WindowDoc.ms(rg.lowerBound), to = WindowDoc.ms(rg.upperBound)
                let reply = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: 'setFlowRange', args: {from: a, to: b}})", ["a": from, "b": to]) as? [String: Any]
                let got = Dictionary(uniqueKeysWithValues: ((reply?["stages"] as? [[String: Any]]) ?? []).map { ($0["key"] as? String ?? "", $0["n"] as? Int ?? -1) })
                let exact = Date(timeIntervalSince1970: from / 1000)...Date(timeIntervalSince1970: to / 1000)
                let inR: (Date) -> Bool = { exact.contains($0) }
                let runsIn = r.runs.filter { parseDate($0.at).map(inR) ?? false }
                let want: [String: Int] = [
                    "patterns": r.flowSum(\.patterns, in: inR), "associations": r.flowSum(\.associations, in: inR),
                    "findings": r.findings.filter { f in runsIn.contains { $0.week == f.week } }.count,
                    "filed": runsIn.flatMap(\.items).count, "landed": r.armed.filter { parseDate($0.ts).map(inR) ?? false }.count,
                ]
                let same = want.allSatisfy { got[$0.key] == $0.value }
                check(same, "setFlowRange equals flowSum and the run filters for the same range", "got \(got.filter { want[$0.key] != nil }), want \(want)")
            }

            // 4. A late, older section answer is dropped.
            autoreleasepool {
                let seq0 = dash.doc?.sections["meta"]?.seq ?? 0
                dash.slowData["meta"] = 1.2
                m.verifying = true
                _ = WebProbe.waitUntil(0.4) { false }
                dash.slowData = [:]
                m.verifying = false
                m.verifyError = "probe: a newer answer"
                _ = WebProbe.waitUntil(0.5) { false }
                let applied = WebProbe.js(dash.web, "return app.store.seqOf('meta')") as? Int
                let dropped0 = WebProbe.js(dash.web, "return app.stats.dropped") as? Int ?? 0
                _ = WebProbe.waitUntil(1.5) { false }
                let dropped1 = WebProbe.js(dash.web, "return app.stats.dropped") as? Int ?? 0
                let held = WebProbe.js(dash.web, "return app.store.seqOf('meta')") as? Int
                check(applied == seq0 + 2 && held == seq0 + 2 && dropped1 == dropped0 + 1, "a late older section response is dropped",
                      "applied seq \(applied ?? -1) then held \(held ?? -1) (sent \(seq0 + 1) slow, \(seq0 + 2) fast), dropped \(dropped0) -> \(dropped1)")
                m.verifyError = nil
                _ = WebProbe.waitUntil(0.3) { false }
            }

            // 5. A delayed outcome check: the status line says it runs, then says it failed, with the reason.
            autoreleasepool {
                m.verifyFetch = { Thread.sleep(forTimeInterval: 0.8); return (nil, "the outcome check did not finish in 25 s") }
                m.refreshVerifyIfDue(force: true)
                let busy = WebProbe.waitUntil(2) { (WebProbe.js(dash.web, "return !!document.querySelector('[data-st=verifying]')") as? Bool) == true }
                let failed = WebProbe.waitUntil(3) { (WebProbe.js(dash.web, "return document.querySelector('[data-st=\"verify-failed\"]')?.title ?? null") as? String) == "the outcome check did not finish in 25 s" }
                check(busy && failed, "delayed verify completion updates the status line", "busy shown \(busy), failure with its reason \(failed)")
                m.verifyFetch = nil
                m.verifyError = nil
            }

            // 6. The drive, dry: the same lines the browser lane runs.
            autoreleasepool {
                if let source = try? String(contentsOf: src.appendingPathComponent("drive.js"), encoding: .utf8),
                   let exp = try? JSONSerialization.jsonObject(with: JSONSerialization.data(withJSONObject: WebProbe.expected(r))) {
                    let res = WebProbe.js(dash.web, source + "\nreturn await window.__drive('flow', e, {dry: true});", ["e": exp], wait: 20) as? [String]
                    for l in res ?? ["FAIL drive.js returned nothing"] { lines.append(l.replacingOccurrences(of: "PASS ", with: "PASS drive: ").replacingOccurrences(of: "FAIL ", with: "FAIL drive: ")) }
                    var pexp = (exp as? [String: Any]) ?? [:]
                    pexp["patternStates"] = WebProbe.patternStates(m)
                    let pres = WebProbe.js(dash.web, source + "\nreturn await window.__drive('patterns', e, {dry: true});", ["e": pexp], wait: 40) as? [String]
                    for l in pres ?? ["FAIL drive.js (patterns) returned nothing"] { lines.append(l.replacingOccurrences(of: "PASS ", with: "PASS drive patterns: ").replacingOccurrences(of: "FAIL ", with: "FAIL drive patterns: ")) }
                    var lexp = (exp as? [String: Any]) ?? [:]
                    lexp["ledgerStates"] = WebProbe.ledgerStates(m)
                    let lres = WebProbe.js(dash.web, source + "\nreturn await window.__drive('ledger', e, {dry: true});", ["e": lexp], wait: 30) as? [String]
                    for l in lres ?? ["FAIL drive.js (ledger) returned nothing"] { lines.append(l.replacingOccurrences(of: "PASS ", with: "PASS drive ledger: ").replacingOccurrences(of: "FAIL ", with: "FAIL drive ledger: ")) }
                    var rexp = (exp as? [String: Any]) ?? [:]
                    rexp["readerStates"] = WebProbe.readerStates(m)
                    rexp["landingStates"] = WebProbe.landingStates(m)
                    rexp["demoChain"] = WebProbe.demoChain(r)
                    for pane in ["reader", "landing"] {
                        let res = WebProbe.js(dash.web, source + "\nreturn await window.__drive(p, e, {dry: true});", ["e": rexp, "p": pane], wait: 30) as? [String]
                        for l in res ?? ["FAIL drive.js (\(pane)) returned nothing"] { lines.append(l.replacingOccurrences(of: "PASS ", with: "PASS drive \(pane): ").replacingOccurrences(of: "FAIL ", with: "FAIL drive \(pane): ")) }
                    }
                    var sexp = (exp as? [String: Any]) ?? [:]
                    sexp["searchStates"] = WebProbe.searchStates(m)
                    sexp["resolveStates"] = WebProbe.resolveStates(m)
                    for pane in ["search", "changes"] {
                        let res = WebProbe.js(dash.web, source + "\nreturn await window.__drive(p, e, {dry: true});", ["e": sexp, "p": pane], wait: 60) as? [String]
                        for l in res ?? ["FAIL drive.js (\(pane)) returned nothing"] { lines.append(l.replacingOccurrences(of: "PASS ", with: "PASS drive \(pane): ").replacingOccurrences(of: "FAIL ", with: "FAIL drive \(pane): ")) }
                    }
                    var lsexp = (exp as? [String: Any]) ?? [:]
                    lsexp["listStates"] = WebProbe.listStates(m)
                    let calls0 = CLIRecorder.shared.calls.count
                    let lsres = WebProbe.js(dash.web, source + "\nreturn await window.__drive('lists', e, {dry: true});", ["e": lsexp], wait: 90) as? [String]
                    for l in lsres ?? ["FAIL drive.js (lists) returned nothing"] { lines.append(l.replacingOccurrences(of: "PASS ", with: "PASS drive lists: ").replacingOccurrences(of: "FAIL ", with: "FAIL drive lists: ")) }
                    check(CLIRecorder.shared.calls.count == calls0, "the dry lists drive runs no CLI command", "\(CLIRecorder.shared.calls.count - calls0) calls")
                    let set0 = SettingsRecorder.shared.calls.count
                    var stexp = (exp as? [String: Any]) ?? [:]
                    stexp["settingsDemo"] = WebProbe.settingsDemo(m)
                    let stres = WebProbe.js(dash.web, source + "\nreturn await window.__drive('settings', e, {dry: true});", ["e": stexp], wait: 40) as? [String]
                    for l in stres ?? ["FAIL drive.js (settings) returned nothing"] { lines.append(l.replacingOccurrences(of: "PASS ", with: "PASS drive settings: ").replacingOccurrences(of: "FAIL ", with: "FAIL drive settings: ")) }
                    check(SettingsRecorder.shared.calls.count == set0, "the dry settings drive runs no settings command", "\(SettingsRecorder.shared.calls.count - set0) calls")
                    // The drive's ui.set went to the probe's own defaults; put the lane's appearance back for the frames that follow.
                    for k in ["ui.appearance", "ui.scale", "ui.settingsTab", DockPresence.switcherKey] + Looks.paletteValues.keys { m.defaults.removeObject(forKey: k) }
                    NSApp.appearance = NSAppearance(named: tag == "dark" ? .darkAqua : .aqua)
                    dash.refreshDoc()
                    _ = WebProbe.waitUntil(0.5) { false }
                    m.open(Dive(pane: .flow))
                    _ = WebProbe.waitUntil(0.5) { false }
                } else { check(false, "drive.js readable from the source tree", src.path) }
                _ = WebProbe.js(dash.web, "app.flow.clear(); return true")
            }

            // 7. Every dive the dropdown, its constellation and change rows make, and the Flow entries.
            autoreleasepool {
                var dives: [(String, Dive)] = (r.you + r.system + r.quiet).map { ("row \"\($0.title)\"", $0.dive) }
                dives += r.patterns.prefix(12).map { ("constellation mark \($0.id.prefix(8))", Dive(pane: .patterns, scope: .pattern($0.id))) }
                dives += WebProbe.olderLookChanges(r, status: status).map { ("change \"\($0.kind)\"", $0.dive) }
                // Every Ledger scope, whatever today's rows hold: the last source (often past the fold) and each health.
                if let s = r.sources.last { dives.append(("ledger source \(s.id)", Dive(pane: .ledger, scope: .source(s.id)))) }
                dives += Health.allCases.map { ("ledger health \($0.rawValue)", Dive(pane: .ledger, scope: .sourceState($0))) }
                // Every Reader and Landing scope: each run, the last finding and last effect (often past the fold), each group.
                dives += r.runs.prefix(3).map { ("reader run \($0.week)", Dive(pane: .reader, scope: .run($0.week))) }
                if let f = r.findings.last { dives.append(("reader finding \(f.cluster.prefix(12))", Dive(pane: .reader, scope: .cluster(f.cluster)))) }
                if let e = r.effects.last { dives.append(("landing slug \(e.slug)", Dive(pane: .landing, scope: .slug(e.slug)))) }
                dives += ["worsening", "easing", "flat", "credited", "unattributed", "gate candidate"].map { ("landing group \($0)", Dive(pane: .landing, scope: .landingGroup($0))) }
                // Every list: its newest item, and its first item past the 200 drawn (pinned at the top).
                if let doc = m.index {
                    for p in Pane.lists {
                        let saved = m.lists[p]
                        m.lists[p] = ListState()
                        let rows = m.listRows(p)
                        m.lists[p] = saved
                        if let first = rows.first { dives.append(("list \(p.rawValue) newest item", Dive(pane: p, scope: .item(first.id)))) }
                        if let deep = rows.dropFirst(ListPane.cap).first { dives.append(("list \(p.rawValue) item past 200", Dive(pane: p, scope: .item(deep.id)))) }
                        if rows.isEmpty { dives.append(("list \(p.rawValue), empty", Dive(pane: p))) }
                    }
                    _ = doc
                }
                dives += [("dropdown Dashboard button", Dive(pane: .flow)), ("change list button", Dive(pane: .changes)), ("landing strip button", Dive(pane: .landing)),
                          ("Settings", Dive(pane: .settings))]
                for (entry, d) in dives {
                    let before = dash.diveReplies.count
                    m.open(d)
                    // Every pane is on the page now: each dive lands there, its target in view.
                    let got = WebProbe.waitUntil(12) { dash.diveReplies.count > before }
                    let rep = got ? dash.diveReplies.last! : [:]
                    let ok = WebPanes.ported.contains(d.pane) && rep["landed"] as? Bool == true && rep["visible"] as? Bool == true
                    check(ok, "dive \(entry) -> \(d.pane.title) \(Probe.describe(d.scope)) landed visible", "\(rep)")
                }
                // From the page, Findings and Effect now open panes the page draws: no native switch.
                for (i, pane) in [(3, "reader"), (6, "landing")] {
                    m.open(Dive(pane: .flow))
                    _ = WebProbe.waitUntil(0.5) { false }
                    _ = WebProbe.js(dash.web, "app.flow.focusStages(); for (let i = 0; i < n; i++) document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key: 'ArrowRight', bubbles: true})); "
                                    + "document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key: 'Enter', bubbles: true})); return true", ["n": i])
                    _ = WebProbe.waitUntil(1) { false }
                    let shown = (WebProbe.js(dash.web, "return document.querySelector('.pane-' + p)?.hidden === false", ["p": pane]) as? Bool) == true
                    check(shown && dash.lastPane == pane, "a stage dives to a pane the page draws (\(pane == "reader" ? "Findings -> Reader" : "Effect -> Landing")), no native switch",
                          "page \(pane) \(shown), last pane \(dash.lastPane)")
                }
                // A Flow chain cell lands in a web pane: the first row's finding opens its card in Reader.
                m.open(Dive(pane: .flow))
                _ = WebProbe.waitUntil(0.5) { false }
                if let f = r.findings.first {
                    let before = dash.diveReplies.count
                    _ = WebProbe.js(dash.web, "document.querySelector('.pane-flow [data-row=\"0\"][data-cell=\"finding\"]')?.click(); return true")
                    _ = WebProbe.waitUntil(1) { false }
                    let st = WebProbe.js(dash.web, "return [document.querySelector('.pane-reader')?.hidden === false, app.reader.state().expanded]") as? [Any]
                    check((st?[0] as? Bool) == true && (st?[1] as? String) == f.cluster && dash.diveReplies.count == before,
                          "a Flow chain finding cell lands in the page's Reader with its card open", "\(st ?? []), want \(f.cluster)")
                }
                m.open(Dive(pane: .flow))
                _ = WebProbe.waitUntil(0.5) { false }
                // And Signals now opens Ledger on the page itself.
                let n2 = dash.events.count
                _ = WebProbe.js(dash.web, "app.flow.focusStages(); document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key: 'Enter', bubbles: true})); return true")
                _ = WebProbe.waitUntil(1) { false }
                let onLedger = (WebProbe.js(dash.web, "return document.querySelector('.pane-ledger')?.hidden === false") as? Bool) == true
                check(onLedger && dash.lastPane == "ledger", "a stage dives to a pane the page draws (Signals -> Ledger), no native switch",
                      "page ledger \(onLedger), events \(dash.events.dropFirst(n2).suffix(3))")
            }

            // 7b. Id chips: the page asks Swift, Swift resolves with its index and routes, here or natively.
            autoreleasepool {
                idChips(dash, m)
                m.open(Dive(pane: .flow))
                _ = WebProbe.waitUntil(0.5) { false }
            }

            // 7c. The Ledger in WebKit, with a row open, for the frame list.
            autoreleasepool {
                if let s = r.sources.first {
                    m.open(Dive(pane: .ledger, scope: .source(s.id)))
                    _ = WebProbe.waitUntil(0.6) { false }
                    snapshot(dash, "native-ledger-\(tag).png")
                }
                if let f = r.findings.first {
                    m.open(Dive(pane: .reader, scope: .cluster(f.cluster)))
                    _ = WebProbe.waitUntil(0.6) { false }
                    snapshot(dash, "native-reader-\(tag).png")
                }
                if let e = r.effects.first {
                    m.open(Dive(pane: .landing, scope: .slug(e.slug)))
                    _ = WebProbe.waitUntil(0.6) { false }
                    snapshot(dash, "native-landing-\(tag).png")
                }
                m.open(Dive(pane: .flow))
                _ = WebProbe.waitUntil(0.5) { false }
            }

            // 7d. Search on the page: the index's cost, two identical reads, cards, unknown ids, and Back.
            autoreleasepool { searchAndBack(dash, m) }
            autoreleasepool { tallFlow(dash, m) }
            autoreleasepool { smallWindow(dash, m) }

            // 7e. The lists in WebKit: promote with a burst of clicks through the real bridge, into the CLI recorder.
            autoreleasepool { listsFlip(dash, m) }

            // 7f. Settings through the real bridge: every command into the recorder, refusals, the Dock, the look, a live system appearance change.
            autoreleasepool { settingsChecks(dash, m) }

            // 8. The snapshot across close and reopen, by the Dock and by Open Dashboard.
            autoreleasepool {
                let marks = r.cycles.filter { WindowDoc.flowWindow(r).contains($0.at) }
                if let pick = marks.last(where: { $0.kind == "cycle" }) ?? marks.last {
                    let rg = r.now.addingTimeInterval(-2 * 86400)...min(r.now, WindowDoc.flowWindow(r).upperBound.addingTimeInterval(-1))
                    let from = WindowDoc.ms(rg.lowerBound), to = WindowDoc.ms(rg.upperBound)
                    _ = WebProbe.js(dash.web, "await app.flow.setRange(a, b); app.flow.pick(c); return true", ["a": from, "b": to, "c": pick.id])
                    _ = WebProbe.waitUntil(0.5) { false }
                    if let w = dash.window {
                        info("before close: visible \(w.isVisible), delegate is the host \(w.delegate === dash), ready \(dash.ready), "
                             + "first responder \(w.firstResponder.map { "\(type(of: $0))" } ?? "nil"), sheets \(w.sheets.count)")
                    }
                    dash.requestClose()
                    _ = WebProbe.waitUntil(1) { false }
                    check(dash.web == nil, "the window closed", dash.web == nil ? "" : "events \(dash.events.suffix(6))")
                    _ = WebProbe.waitUntil(1) { false }
                    info("after the first close: web view \(dash.weakWeb == nil ? "released" : "alive"), host \(dash.weakHost == nil ? "released" : "alive")")
                    dash.show()
                    _ = WebProbe.waitUntil(10) { dash.ready }
                    _ = WebProbe.waitUntil(0.4) { false }
                    let st = WebProbe.js(dash.web, "const s = app.flow.state(); return [s.picked, s.range ? s.range.from : null, s.range ? s.range.to : null]") as? [Any]
                    check((st?[0] as? String) == pick.id && (st?[1] as? Double) == from && (st?[2] as? Double) == to,
                          "Dock reopen restores the picked cycle and the range", "\(st ?? [])")
                    let since = WebProbe.js(dash.web, "return document.querySelector('.pstatus')?.textContent ?? ''") as? String ?? ""
                    check(since.contains("nothing moved"), "markLooked after close and reopen shows 'nothing moved'", since)
                    dash.requestClose()
                    _ = WebProbe.waitUntil(1) { false }
                    dash.open(Dive(pane: .flow))
                    _ = WebProbe.waitUntil(10) { dash.ready }
                    _ = WebProbe.waitUntil(0.6) { false }
                    let st2 = WebProbe.js(dash.web, "const s = app.flow.state(); return [s.range ? s.range.from : null, s.range ? s.range.to : null]") as? [Any]
                    let rep = dash.diveReplies.last ?? [:]
                    check((st2?[0] as? Double) == from && (st2?[1] as? Double) == to && rep["pane"] as? String == "flow" && rep["landed"] as? Bool == true,
                          "Open Dashboard reopens on Flow with the same range", "\(st2 ?? []), reply \(rep)")
                    _ = WebProbe.js(dash.web, "app.flow.clear(); return true")
                } else { note("no cycle in the week: snapshot of a picked cycle not exercised") }
            }
            // 8b. Ledger: open a row, close, reopen from the Dock: the same row is open.
            autoreleasepool {
                guard let s = r.sources.dropFirst(2).first ?? r.sources.first else { return }
                m.open(Dive(pane: .ledger, scope: .source(s.id)))
                _ = WebProbe.waitUntil(0.6) { false }
                dash.requestClose()
                _ = WebProbe.waitUntil(1) { false }
                dash.show()
                _ = WebProbe.waitUntil(10) { dash.ready }
                _ = WebProbe.waitUntil(0.4) { false }
                let st = WebProbe.js(dash.web, "return [app.ledger.state().expanded, document.querySelector('.pane-ledger')?.hidden === false]") as? [Any]
                check((st?[0] as? String) == s.id && (st?[1] as? Bool) == true, "Dock reopen restores Ledger with the same row open", "\(st ?? []), want \(s.id)")
                m.open(Dive(pane: .flow))
                _ = WebProbe.waitUntil(0.5) { false }
            }
            // 8c. Reader: open a card, close, reopen from the Dock: the same card is open.
            autoreleasepool {
                guard let f = r.findings.dropFirst().first ?? r.findings.first else { return }
                m.open(Dive(pane: .reader, scope: .cluster(f.cluster)))
                _ = WebProbe.waitUntil(0.6) { false }
                dash.requestClose()
                _ = WebProbe.waitUntil(1) { false }
                dash.show()
                _ = WebProbe.waitUntil(10) { dash.ready }
                _ = WebProbe.waitUntil(0.4) { false }
                let st = WebProbe.js(dash.web, "return [app.reader.state().expanded, document.querySelector('.pane-reader')?.hidden === false]") as? [Any]
                check((st?[0] as? String) == f.cluster && (st?[1] as? Bool) == true, "Dock reopen restores Reader with the same card open", "\(st ?? []), want \(f.cluster)")
                m.open(Dive(pane: .flow))
                _ = WebProbe.waitUntil(0.5) { false }
            }

            // 9. The sub-frame refusal, on the frame-host fixture served from web/test.
            autoreleasepool {
                dash.cspOverride["/test/frames/frame-host.html"] = WebDashboard.csp + "; frame-src 'self'"
                dash.allowSubframes = ["/test/frames/sub.html"]
                dash.web?.load(URLRequest(url: URL(string: "idream://app/test/frames/frame-host.html")!))
                _ = WebProbe.waitUntil(5) { (WebProbe.js(dash.web, "return window.__subReply || null") as? [String: Any]) != nil }
                let sub = WebProbe.js(dash.web, "return window.__subReply || null") as? [String: Any]
                check((sub?["error"] as? String) == "refused" && dash.events.contains("refused: subframe"), "bridge refuses sub-frame", "\(sub ?? [:])")
                dash.allowSubframes = []
                dash.cspOverride = [:]
                dash.retryLoad()
                _ = WebProbe.waitUntil(10) { dash.ready }
            }

            // Every call into the web view runs inside a pool, or what it autoreleases
            // (the view among it) outlives the close (found in the spike).
            if perf { autoreleasepool { measure(dash, m) } }

            // 10. Close during an in-flight fetch; everything is released.
            let wasPid = autoreleasepool { WebProbe.contentPid(dash.web) } ?? pid
            autoreleasepool {
                let seq = dash.doc?.sections["meta"]?.seq ?? 1
                dash.slowData["meta"] = 1.5
                _ = WebProbe.js(dash.web, "fetch('data/meta.json?seq=' + s).catch(() => 0); return true", ["s": seq])
                let inFlight = WebProbe.waitUntil(3) { dash.liveTasks.count >= 1 }
                check(inFlight, "a slow data fetch is in flight before close", "live tasks \(dash.liveTasks.count)")
                dash.closeWindow()
            }
            _ = WebProbe.waitUntil(2.5) { false }
            check(dash.liveTasks.isEmpty && dash.skippedAfterStop >= 1, "close during an in-flight fetch: no callback after stop",
                  "live \(dash.liveTasks.count), skipped \(dash.skippedAfterStop), stopped by close \(dash.stoppedByClose), WebKit stops \(dash.stopCalls)")
            check(dash.weakWeb == nil && dash.weakHost == nil && dash.doc == nil,
                  "web view, host and section cache released after close (weak refs nil)",
                  "web \(dash.weakWeb == nil ? "nil" : "alive"), host \(dash.weakHost == nil ? "nil" : "alive")")
            if let wasPid {
                let gone = WebProbe.waitUntil(10) { kill(wasPid, 0) != 0 }
                check(gone, "content process \(wasPid) gone within 10 s of close")
            }
            if perf { afterClose(dash) }
            _ = copied
        }

        /// An id chip clicked on the page: the page sends `openId`, Swift resolves the id with
        /// its own index and routes the dive, back to the page for a pane it draws, natively otherwise.
        mutating func idChips(_ dash: WebDashboard, _ m: AppModel) {
            guard let doc = m.index, let r = m.record else { note("no index (pass --index): id chips not exercised"); return }
            let kind = { (id: String) in AppModel.resolve(id, in: doc)?.kind }
            guard let s = r.sources.first(where: { kind($0.id) == "source" }) else { note("no source id resolves to a source: Ledger id chip not exercised"); return }
            m.open(Dive(pane: .ledger, scope: .source(s.id)))
            _ = WebProbe.waitUntil(0.6) { false }
            var before = dash.diveReplies.count
            let clicked = WebProbe.js(dash.web, "const c = document.querySelector('.ldg-detail .idchip-open'); c?.click(); return c?.textContent ?? null") as? String
            var got = WebProbe.waitUntil(12) { dash.diveReplies.count > before }
            var rep = got ? dash.diveReplies.last! : [:]
            check(clicked == s.id && rep["pane"] as? String == "ledger" && rep["landed"] as? Bool == true
                  && rep["visible"] as? Bool == true && rep["selected"] as? String == s.id,
                  "the Ledger id chip sends openId and Swift routes it back: \(s.id) -> Ledger, row open and visible", "chip '\(clicked ?? "none")', reply \(rep)")
            if let p = r.patterns.first(where: { kind($0.id) == "pattern" }) {
                before = dash.diveReplies.count
                _ = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: 'openId', args: {id: i}})", ["i": p.id])
                got = WebProbe.waitUntil(12) { dash.diveReplies.count > before }
                rep = got ? dash.diveReplies.last! : [:]
                check(rep["pane"] as? String == "patterns" && rep["visible"] as? Bool == true,
                      "openId on a pattern id lands on the page's Patterns, visible", "\(rep)")
            }
            if let f = r.findings.first(where: { kind($0.cluster) == "finding" }) {
                before = dash.diveReplies.count
                _ = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: 'openId', args: {id: i}})", ["i": f.cluster])
                got = WebProbe.waitUntil(12) { dash.diveReplies.count > before }
                rep = got ? dash.diveReplies.last! : [:]
                check(rep["pane"] as? String == "reader" && rep["visible"] as? Bool == true && rep["selected"] as? String == f.cluster,
                      "openId on a finding id lands on the page's Reader with its card open, visible", "\(rep)")
            } else { note("no finding id resolves to a finding: Reader id chip not exercised") }
            // The Reader card's own id chip, clicked on the page, round-trips through Swift.
            if let f = r.findings.first(where: { kind($0.cluster) == "finding" }) {
                m.open(Dive(pane: .reader, scope: .cluster(f.cluster)))
                _ = WebProbe.waitUntil(0.6) { false }
                before = dash.diveReplies.count
                let clicked = WebProbe.js(dash.web, "const c = document.querySelector('.rd-card.open .rd-foot .idchip-open'); c?.click(); return c?.textContent ?? null") as? String
                got = WebProbe.waitUntil(12) { dash.diveReplies.count > before }
                rep = got ? dash.diveReplies.last! : [:]
                check(clicked == f.cluster && rep["pane"] as? String == "reader" && rep["visible"] as? Bool == true,
                      "the Reader card's id chip sends openId and Swift routes it back to the card", "chip '\(clicked ?? "none")', reply \(rep)")
            }
            let refused = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: 'openId', args: {id: ''}})") as? [String: Any]
            check(refused?["error"] as? String == "refused", "bridge refuses an empty id")
        }

        /// What happens before the page is up: a window opened while no record has been read, an index
        /// read that failed after a good one, a window closed without ever showing the record, a page
        /// whose script never starts, and a bundle with no route table.
        mutating func startFailures(res: URL, src: URL, makeModel: () -> AppModel, dash: WebDashboard, m: AppModel) {
            let fm = FileManager.default
            // No record yet: the first asynchronous read has not landed, or the CLI failed. Six sections are
            // a bare null then; opening must encode them (an exception here ends the app) and come up.
            do {
                let bare = makeModel()
                bare.record = nil
                let d = WebDashboard(model: bare, root: res, offscreen: true)
                d.layoutDir = freshLayoutDir()
                d.show()
                let up = WebProbe.waitUntil(10) { d.ready || d.coverShowsRetry }
                let nulls = ["flow", "patterns", "ledger", "reader", "landing", "changes"].map { d.doc?.sections[$0].map { String(decoding: $0.bytes, as: UTF8.self) } }
                check(up && d.ready && nulls.allSatisfy { $0 == "null" },
                      "opening the window with no record encodes its null sections and the page comes up",
                      "ready \(d.ready), cover '\(d.coverText)', sections \(nulls.map { $0 ?? "missing" })")
                d.closeWindow()
                _ = WebProbe.waitUntil(1) { false }
            }
            // An index read that failed after a good one: the decoded index is held, its bytes are not.
            if m.index != nil {
                let m2 = makeModel()
                m2.keepIndexBytes = false
                m2.indexError = "probe: index --json did not finish"
                let state = WindowDoc.indexState(m2)["state"] as? String
                check(m2.index != nil && state == "failed", "a failed read after a good one reports failed, not reading, though the old index is held", "state \(state ?? "nil")")
            } else { note("no index (pass --index): the failed-reopen index state was not exercised") }
            // A window that never got past its cover has shown the owner nothing: closing it is not looking.
            do {
                let had = m.defaults.data(forKey: AppModel.lookKey)
                dash.failNextData = true
                dash.show()
                let failed = WebProbe.waitUntil(10) { dash.coverShowsRetry }
                dash.closeWindow()
                _ = WebProbe.waitUntil(0.5) { false }
                check(failed && had == nil && m.defaults.data(forKey: AppModel.lookKey) == nil,
                      "closing a window that never got past its cover does not move the last look", "cover retry \(failed), look kept \(m.defaults.data(forKey: AppModel.lookKey) != nil)")
            }
            // A page whose script never starts cannot say it failed: the host gives up after its wait and offers Retry.
            do {
                let d = WebDashboard(model: nil, root: res, offscreen: true)
                d.readyTimeout = 1.5
                d.cspOverride["/index.html"] = "default-src 'none'"
                d.show()
                let retry = WebProbe.waitUntil(8) { d.coverShowsRetry }
                check(retry && !d.ready, "a page that never says ready is given up on: the cover offers Retry after the wait", "cover '\(d.coverText)', events \(d.events.suffix(3))")
                d.closeWindow()
            }
            // No route table (missing or unreadable manifest): nothing in the bundle folder is served.
            do {
                let tmp = fm.temporaryDirectory.appendingPathComponent("idream-noroutes-\(getpid())")
                try? fm.removeItem(at: tmp)
                try? fm.createDirectory(at: tmp, withIntermediateDirectories: true)
                try? Data("secret".utf8).write(to: tmp.appendingPathComponent("secret.txt"))
                let d = WebDashboard(model: nil, root: tmp, offscreen: true)
                d.testRoot = src
                d.show()
                d.web?.load(URLRequest(url: URL(string: "idream://app/test/frames/sub.html")!))
                _ = WebProbe.waitUntil(5) { (WebProbe.js(d.web, "return location.href") as? String)?.hasSuffix("sub.html") == true }
                let status = WebProbe.js(d.web, "const r = await fetch('/secret.txt'); return r.status") as? Int
                check(status == 404 && d.coverShowsRetry, "a bundle with no route table serves nothing and shows Retry", "secret.txt answered \(status.map(String.init) ?? "nil"), cover retry \(d.coverShowsRetry)")
                d.closeWindow()
                try? fm.removeItem(at: tmp)
            }
        }

        /// Promote and demote on the page, not dry: three clicks reach Swift as one `flip`, one
        /// `i-dream promotions` call goes to the recorder (never the real CLI), the row is busy
        /// while it runs, and then shows the answer. Also an item past the 200, pinned, for the frames.
        mutating func listsFlip(_ dash: WebDashboard, _ m: AppModel) {
            guard let doc = m.index else { note("no index (pass --index): promote and demote not exercised"); return }
            guard let h = doc.entries.first(where: { $0.kind == "hint" && $0.fields?["state"] != "live" }) else { note("no hint that is not live: promote not exercised"); return }
            let rec = CLIRecorder.shared
            rec.reset()
            rec.delay = 0.8
            m.open(Dive(pane: .hints, scope: .item(h.id)))
            _ = WebProbe.waitUntil(0.6) { false }
            // The snapshot shows where the row sits on the page: bring it to the middle.
            _ = WebProbe.js(dash.web, "document.querySelector('.pane-hints .ls-entry.open')?.scrollIntoView({block: 'center'}); return true")
            let flips0 = (WebProbe.js(dash.web, "return app.actions.filter((a) => a.action === 'flip').length") as? Int) ?? -1
            _ = WebProbe.js(dash.web, "const b = document.querySelector('.pane-hints .ls-entry.open [data-act=promote]'); b?.click(); b?.click(); b?.click(); return !!b")
            let busySeen = WebProbe.waitUntil(1.5) { (WebProbe.js(dash.web, "return !!document.querySelector('.pane-hints .ls-entry.open [data-st=flip-busy]')") as? Bool) == true }
            let swiftBusy = m.flipBusy.contains(h.id)
            snapshot(dash, "native-wait-hint-busy-\(tag).png")
            let flips = ((WebProbe.js(dash.web, "return app.actions.filter((a) => a.action === 'flip').length") as? Int) ?? -1) - flips0
            let done = WebProbe.waitUntil(5) { (WebProbe.js(dash.web, "return document.querySelector('.pane-hints .ls-entry.open [data-st=flip-note]')?.textContent ?? null") as? String) != nil }
            let noteText = WebProbe.js(dash.web, "return document.querySelector('.pane-hints .ls-entry.open [data-st=flip-note]')?.textContent ?? null") as? String
            check(flips == 1 && rec.calls == [["promotions", "--promote", h.id]] && busySeen && swiftBusy,
                  "three promote clicks reach Swift as one flip and run one i-dream promotions, into the recorder; the row is busy meanwhile",
                  "page flips \(flips), CLI calls \(rec.calls), busy on the page \(busySeen), in Swift \(swiftBusy)")
            check(done && noteText == "✓ recorded, not run (probe)" && !m.flipBusy.contains(h.id), "when the run ends the row shows its answer",
                  "note \(noteText ?? "none")")
            snapshot(dash, "native-hints-\(tag).png")
            // A refused flip: an id that is not a hint or nudge never reaches the CLI.
            let n0 = rec.calls.count
            let bad = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: 'flip', args: {id: 'zzzz-not-a-hint', promote: true}})") as? [String: Any]
            let src = doc.entries.first { $0.kind == "proposal" }?.id ?? "x"
            let bad2 = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: 'flip', args: {id: i, promote: 'yes'}})", ["i": src]) as? [String: Any]
            check(bad?["error"] as? String == "refused" && bad2?["error"] as? String == "refused" && rec.calls.count == n0,
                  "bridge refuses a flip of an id that is not a hint or nudge, or without a yes or no", "calls \(rec.calls.count - n0)")
            rec.delay = 0
            // An item past the first 200, opened by a dive: pinned at the top, for the frame list.
            let saved = m.lists[.evidence]
            m.lists[.evidence] = ListState()
            let deep = m.listRows(.evidence).dropFirst(ListPane.cap).first
            m.lists[.evidence] = saved
            if let deep {
                m.open(Dive(pane: .evidence, scope: .item(deep.id)))
                _ = WebProbe.waitUntil(0.6) { false }
                snapshot(dash, "native-list-pinned-\(tag).png")
            }
            m.open(Dive(pane: .flow))
            _ = WebProbe.waitUntil(0.5) { false }
        }

        /// Without the gcc daily run, i-dream's own schedules are switches: each says why it is off when the
        /// scheduler tool is missing, and switching one runs gcc-schedule for it.
        mutating func scheduleSwitchChecks(_ dash: WebDashboard, _ m: AppModel, _ cfg: ConfigDoc, _ rec: SettingsRecorder) {
            func post(_ action: String, _ args: Any) -> [String: Any]? {
                WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: a, args: g})", ["a": action, "g": args], wait: 8) as? [String: Any]
            }
            func page(_ body: String) -> Any? { WebProbe.js(dash.web, body) }
            func idle() { _ = WebProbe.waitUntil(6) { m.settings.busy == nil }; _ = WebProbe.waitUntil(0.4) { false } }
            let tool = m.settings.scheduleToolPath
            m.settings.scheduleToolPath = { nil }
            dash.refreshDoc()
            _ = WebProbe.waitUntil(0.6) { false }
            let sched = page("return app.settings.state().rows.filter((r) => r.kind === 'schedule').map((r) => [r.enabled, r.reason, document.querySelector('.st-row[data-key=\"' + r.key + '\"] [data-st=reason]')?.textContent ?? null])") as? [[Any]] ?? []
            let name = cfg.schedules.first?.name ?? "none"
            let e0 = rec.calls.count
            let refusedSched = post("settings.schedule", ["name": name, "on": false])
            check(!sched.isEmpty && sched.allSatisfy { ($0[safe: 0] as? Bool) == false && ($0[safe: 1] as? String) == "The gcc-schedule tool was not found" && ($0[safe: 2] as? String) == "The gcc-schedule tool was not found" }
                  && refusedSched?["error"] as? String == "refused" && rec.calls.count == e0,
                  "with no scheduler tool each schedule is off and says why, and the bridge refuses to switch it", "\(sched), reply \(refusedSched ?? [:])")
            snapshot(dash, "native-settings-no-tool-\(tag).png")
            m.settings.scheduleToolPath = tool
            dash.refreshDoc()
            _ = WebProbe.waitUntil(0.4) { false }
            // With the tool: the page's switch pauses the schedule through gcc-schedule (recorded).
            let t0 = rec.calls.count
            let wasOn = (page("return app.settings.state().rows.find((r) => r.kind === 'schedule')?.value ?? null") as? Bool) ?? false
            _ = page("document.querySelector('.st-row[data-kind=schedule] .st-switch')?.click(); return true")
            idle()
            let want = [["schedule.sh", wasOn ? "disable" : "enable", name]]
            check(Array(rec.calls.dropFirst(t0)) == want, "a schedule's switch runs gcc-schedule for that schedule (recorded)", "\(rec.calls.dropFirst(t0)), want \(want)")
        }

        /// Settings on the page, through the real bridge and Swift's SettingsModel, with every command
        /// it runs going to `SettingsRecorder`: a change saves and says so, a value the CLI turns down
        /// puts the field back, the usage guard's one switch sends two writes and names the one that
        /// failed, a schedule with no scheduler tool says why it is off, and every bad key or value is
        /// refused before anything runs. Then the Dock switch, the look and palette, Forget my last
        /// look, and a system appearance change while Appearance follows the system.
        mutating func settingsChecks(_ dash: WebDashboard, _ m: AppModel) {
            let rec = SettingsRecorder.shared
            guard let cfg = m.settings.doc else { note("no config (pass --config): Settings in WebKit not exercised"); return }
            func post(_ action: String, _ args: Any) -> [String: Any]? {
                WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: a, args: g})", ["a": action, "g": args], wait: 8) as? [String: Any]
            }
            func page(_ body: String) -> Any? { WebProbe.js(dash.web, body) }
            func idle() { _ = WebProbe.waitUntil(6) { m.settings.busy == nil }; _ = WebProbe.waitUntil(0.4) { false } }
            m.open(Dive(pane: .settings))
            _ = WebProbe.waitUntil(1) { (page("return app.settings.state().loaded") as? Bool) == true }
            let st0 = page("return app.settings.state()") as? [String: Any] ?? [:]
            let rows0 = (st0["rows"] as? [[String: Any]]) ?? []
            check((st0["loaded"] as? Bool) == true && rows0.count >= 9, "Settings opens on the page with Swift's controls", "loaded \(st0["loaded"] ?? "?"), \(rows0.count) controls")
            snapshot(dash, "native-settings-\(tag).png")

            // a. A change saves: busy while it runs, then "saved", through `i-dream config set` (recorded).
            rec.delay = 0.6
            let n0 = rec.calls.count
            let r1 = post("settings.set", ["key": "modules.dreaming.enabled", "value": "false"])
            let busy = WebProbe.waitUntil(1) { (page("return !!document.querySelector('.pane-settings [data-st=busy]')") as? Bool) == true }
            let controlsOff = (page("return app.settings.state().rows.filter((r) => r.key.startsWith('modules.')).every((r) => !r.enabled)") as? Bool) == true
            idle()
            let notice = page("return document.querySelector('.pane-settings [data-st=notice]')?.textContent ?? null") as? String
            check(r1?["ok"] as? Bool == true && Array(rec.calls.dropFirst(n0)).map { Array($0.dropFirst()) } == [["config", "set", "modules.dreaming.enabled", "false"]] && busy && controlsOff && notice == "✓ saved",
                  "settings.set runs one config set (recorded), the controls wait while it runs, then the page says saved",
                  "calls \(rec.calls.dropFirst(n0)), busy \(busy), controls off \(controlsOff), notice \(notice ?? "none")")

            // b. A value the CLI turns down: the error shows and the field goes back to the saved value (revision).
            let saved5h = rows0.first { $0["key"] as? String == "limits.output_tokens_5h" }?["value"] as? String
            let rev0 = m.settings.revision
            _ = page("const f = app.settings.field('limits.output_tokens_5h'); f.focus(); f.value = '999999999'; f.dispatchEvent(new KeyboardEvent('keydown', {key: 'Enter', bubbles: true})); return true")
            _ = WebProbe.waitUntil(5) { m.settings.revision > rev0 }
            idle()
            let back5h = page("return app.settings.field('limits.output_tokens_5h')?.value ?? null") as? String
            let err = page("return document.querySelector('.pane-settings [data-st=failed]')?.textContent ?? null") as? String
            check(rec.calls.last == ["i-dream", "config", "set", "limits.output_tokens_5h", "999999999"] && back5h != nil && back5h == saved5h && (err ?? "").hasPrefix("Not done"),
                  "a value the CLI turns down shows the error and the field goes back to the saved value",
                  "last call \(rec.calls.last ?? []), field \(back5h ?? "nil") (saved \(saved5h ?? "nil")), error \(err ?? "none")")
            snapshot(dash, "native-settings-failed-\(tag).png")

            // b2. The usage guard's two writes, whichever fails: the page says which, and never "saved".
            for (label, keys, named) in [("the 5-hour write fails", ["limits.output_tokens_5h"], ["5-hour limit"]),
                                         ("the 7-day write fails", ["limits.output_tokens_7d"], ["7-day limit"]),
                                         ("both fail", ["limits.output_tokens_5h", "limits.output_tokens_7d"], ["5-hour limit", "7-day limit"])] {
                rec.failKeys = Set(keys)
                _ = post("settings.usageGuard", ["on": true])
                idle()
                let said = page("return document.querySelector('.pane-settings [data-st=failed]')?.textContent ?? null") as? String
                let saved = page("return document.querySelector('.pane-settings [data-st=notice]')?.textContent ?? null") as? String
                check((said ?? "").hasPrefix("Not done") && named.allSatisfy { (said ?? "").contains($0) } && saved == nil,
                      "usage guard: when \(label) the page names it and does not say saved", "error \(said ?? "none"), notice \(saved ?? "none")")
            }
            rec.failKeys = []

            // b3. A second click or Return while one is running starts nothing: one operation, one run.
            func twice(_ action: String, _ args: [String: Any]) -> (replies: [String], calls: Int) {
                let c0 = rec.calls.count
                let r = WebProbe.js(dash.web, "const p = () => window.webkit.messageHandlers.idream.postMessage({action: a, args: g}); const r = await Promise.all([p(), p()]); return r.map((x) => x.error ?? 'ok')",
                                    ["a": action, "g": args], wait: 10) as? [String]
                idle()
                return (r ?? [], rec.calls.count - c0)
            }
            let dSet = twice("settings.set", ["key": "modules.dreaming.enabled", "value": "true"])
            let dGuard = twice("settings.usageGuard", ["on": false])
            check(dSet.replies == ["ok", "refused"] && dSet.calls == 1 && dGuard.replies == ["ok", "refused"] && dGuard.calls == 2,
                  "two clicks in one breath run one config write, and one usage guard switch runs its two writes once",
                  "set \(dSet), guard \(dGuard)")
            if m.settings.scheduleToolPath() != nil, let sc = cfg.schedules.first(where: { $0.registered }) {
                let on = m.settings.isOn(sc, jobs: m.record?.jobs ?? [])
                let dSched = twice("settings.schedule", ["name": sc.name, "on": !on])
                check(dSched.replies == ["ok", "refused"] && dSched.calls == 1, "two clicks on a schedule's switch run one gcc-schedule call", "\(dSched)")
            } else { note("no scheduler tool or registered schedule: the schedule double click was not exercised") }

            // b4. A usage limit the account-wide gate has taken over is not writable, whatever the page held.
            let gate0 = rec.calls.count
            m.settings.accountGate = { true }
            let held = [("limits.warn_pct", "0.9"), ("limits.output_tokens_5h", "1000")].map { post("settings.set", ["key": $0.0, "value": $0.1])?["error"] as? String }
            m.settings.accountGate = { false }
            let freed = post("settings.set", ["key": "limits.warn_pct", "value": "0.9"])
            idle()
            check(held.allSatisfy { $0 == "refused" } && freed?["ok"] as? Bool == true && rec.calls.count - gate0 == 1,
                  "with the account-wide gate in charge a usage limit is refused; with it gone the same write runs", "refused \(held), then \(freed ?? [:]), calls \(rec.calls.count - gate0)")

            // c. The usage guard's switch: two writes in order, and the reply names the one that failed.
            rec.failKeys = ["limits.output_tokens_7d"]
            let g0 = rec.calls.count
            let rg = post("settings.usageGuard", ["on": false])
            idle()
            let gcalls = Array(rec.calls.dropFirst(g0)).map { Array($0.dropFirst()) }
            check(rg?["ok"] as? Bool == false && (rg?["failed"] as? [String]) == ["limits.output_tokens_7d"]
                  && gcalls == [["config", "set", "limits.output_tokens_5h", "0"], ["config", "set", "limits.output_tokens_7d", "0"]],
                  "the usage guard switch sends both writes, in order, and reports the second one's failure", "reply \(rg ?? [:]), calls \(gcalls)")
            rec.failKeys = []
            rec.delay = 0

            // d. The 5-hour write passed and needs a restart: the card offers Restart daemon, which runs `service start`.
            let pending = WebProbe.waitUntil(2) { (page("return !!document.querySelector('.pane-settings [data-st=pending] [data-act=restart]')") as? Bool) == true }
            snapshot(dash, "native-settings-restart-pending-\(tag).png")
            let s0 = rec.calls.count
            _ = page("document.querySelector('.pane-settings [data-act=restart]')?.click(); return true")
            idle()
            let gone = (page("return !document.querySelector('.pane-settings [data-st=pending]')") as? Bool) == true
            check(pending && Array(rec.calls.dropFirst(s0)).map { Array($0.dropFirst()) } == [["service", "start"]] && gone && m.settings.pendingRestart.isEmpty,
                  "a restart-needing change shows Restart daemon; it runs service start (recorded) and the card goes",
                  "card \(pending), calls \(rec.calls.dropFirst(s0)), gone \(gone)")

            // e. With the gcc daily run in charge, its card changes a time through `config set` and refuses a bad one.
            if cfg.daily_run != nil {
                let keys = ["first_at", "second_at", "tuesday_at", "usage_limit", "triage_cap", "snooze"].map { "daily_run.\($0)" }
                let shown = page("return app.settings.state().rows.map((r) => r.key)") as? [String] ?? []
                check(keys.allSatisfy(shown.contains) && !shown.contains { $0.hasPrefix("gcc-") }, "the daily run's six settings are on the page, its slots are not switches", "\(shown)")
                let d0 = rec.calls.count
                _ = page("const s = document.querySelector('.st-select[data-key=\"daily_run.first_at\"]'); s.value = '10:30'; s.dispatchEvent(new Event('change', {bubbles: true})); return true")
                idle()
                check(rec.calls.dropFirst(d0).map { Array($0.dropFirst()) } == [["config", "set", "daily_run.first_at", "10:30"]],
                      "picking a time for the daily run runs one config set (recorded)", "\(rec.calls.dropFirst(d0))")
                let d1 = rec.calls.count
                let bad = [("first_at", "25:00"), ("second_at", "soon"), ("usage_limit", "101"), ("triage_cap", "-1"), ("snooze", "paused")]
                    .map { post("settings.set", ["key": "daily_run.\($0.0)", "value": $0.1])?["error"] as? String }
                check(bad.allSatisfy { $0 == "refused" } && rec.calls.count == d1, "a time or number the daily run cannot take is refused, and nothing runs", "\(bad)")
            } else { scheduleSwitchChecks(dash, m, cfg, rec) }

            // f. Refusals: a key the report cannot set, a value of the wrong type, an unknown schedule, an unbuilt look, a palette of the other scheme.
            let f0 = rec.calls.count, d0 = sr(dash)
            let bad: [(String, [String: Any])] = [
                ("settings.set", ["key": "budget.model", "value": "1"]), ("settings.set", ["key": "limits.warn_pct", "value": "abc"]),
                ("settings.set", ["key": "modules.dreaming.enabled", "value": "7"]), ("settings.set", ["key": "limits.output_tokens_5h", "value": "-5"]),
                ("settings.schedule", ["name": "nope", "on": true]), ("settings.usageGuard", ["on": "yes"]),
                ("ui.set", ["key": "ui.theme", "value": "no-such-look"]), ("ui.set", ["key": "ui.palette.librarium.dark", "value": "day"]),
                ("ui.set", ["key": "appSwitcher", "value": "maybe"]), ("ui.set", ["key": "ui.settingsTab", "value": "other"]),
            ]
            let replies = bad.map { post($0.0, $0.1)?["error"] as? String }
            check(replies.allSatisfy { $0 == "refused" } && rec.calls.count == f0 && sr(dash) == d0,
                  "the bridge refuses every bad settings key or value, and nothing runs", "\(zip(bad.map(\.0), replies).filter { $0.1 != "refused" })")

            // g. The Dock switch, the look and the palette, Forget my last look, and the All settings tab.
            let dk0 = rec.docks.count, fg0 = rec.forgot
            _ = page("document.querySelector('.st-switch[data-key=appSwitcher]')?.click(); return true")
            _ = WebProbe.waitUntil(1) { (page("return app.settings.state().dock") as? Bool) == true }
            let dockOn = (page("return app.settings.state().dock") as? Bool) == true
            _ = page("document.querySelector('.st-switch[data-key=appSwitcher]')?.click(); return true")
            _ = WebProbe.waitUntil(1) { (page("return app.settings.state().dock") as? Bool) == false }
            check(Array(rec.docks.dropFirst(dk0)) == [true, false] && dockOn, "the Dock switch turns presence on and off through Swift (recorded), and the switch follows", "\(rec.docks)")
            let lk = post("ui.set", ["key": "ui.theme", "value": "librarium"]), pl = post("ui.set", ["key": "ui.palette.librarium.dark", "value": "night"])
            let looks = page("return app.settings.state().looks.map((l) => [l.id, l.enabled, l.checked])") as? [[Any]] ?? []
            check(lk?["ok"] as? Bool == true && pl?["ok"] as? Bool == true && looks.count == 4 && looks.filter { ($0[safe: 1] as? Bool) == true }.count == Looks.built.count
                  && (looks.first?[safe: 2] as? Bool) == true, "the look and palette Swift accepts are stored; four looks listed, the built ones usable and Librarium in use", "\(looks)")
            _ = page("document.querySelector('.pane-settings [data-act=forget]')?.click(); return true")
            _ = WebProbe.waitUntil(0.6) { false }
            check(rec.forgot == fg0 + 1, "Forget my last look reaches Swift once (recorded)", "\(rec.forgot - fg0)")
            _ = page("document.querySelector('.st-tab[data-tab=all]')?.click(); return true")
            _ = WebProbe.waitUntil(1) { ((page("return app.settings.state().columns") as? [Int]) ?? []).count == 2 }
            let cols = page("return app.settings.state().columns") as? [Int] ?? []
            check(cols.count == 2 && m.defaults.string(forKey: "ui.settingsTab") == "all", "All settings shows two columns of read-only sections and the tab is kept", "\(cols)")
            snapshot(dash, "native-settings-all-\(tag).png")
            _ = post("ui.set", ["key": "ui.settingsTab", "value": "controls"])

            // h. A system appearance change while Appearance follows the system: page palette and window both follow.
            let was = NSApp.appearance
            _ = post("ui.set", ["key": "ui.appearance", "value": "system"])
            NSApp.appearance = NSAppearance(named: .aqua)
            let light = WebProbe.waitUntil(3) { (page("return [document.documentElement.dataset.scheme, document.documentElement.dataset.palette].join()") as? String) == "light,day" && dash.windowScheme == "light" }
            NSApp.appearance = NSAppearance(named: .darkAqua)
            let dark = WebProbe.waitUntil(3) { (page("return [document.documentElement.dataset.scheme, document.documentElement.dataset.palette].join()") as? String) == "dark,night" && dash.windowScheme == "dark" }
            check(light && dark, "following the system, a system appearance change switches the page's palette and the window (stand-in: NSApp.appearance)",
                  "to light \(light), back to dark \(dark)")
            m.defaults.removeObject(forKey: "ui.appearance")
            NSApp.appearance = was
            dash.refreshDoc()
            _ = WebProbe.waitUntil(0.6) { false }
            m.open(Dive(pane: .flow))
            _ = WebProbe.waitUntil(0.5) { false }
        }

        /// How many Dock writes the recorder holds.
        func sr(_ dash: WebDashboard) -> Int { SettingsRecorder.shared.docks.count }

        /// Search everything on the page, through the real scheme handler and bridge: what the
        /// index costs the content process, that a second read of the same entries moves
        /// nothing, that an id with no pane opens the page's card, and that Back walks the
        /// page's panes, into a native list and out, and steps out of a card first.
        mutating func searchAndBack(_ dash: WebDashboard, _ m: AppModel) {
            guard let doc = m.index, let r = m.record, let indexFile = m.indexFixture else { note("no index (pass --index): search in WebKit not exercised"); return }
            // a. A fresh page holds no index: its cost, measured from that page.
            dash.requestClose()
            _ = WebProbe.waitUntil(1) { false }
            dash.show()
            _ = WebProbe.waitUntil(10) { dash.ready }
            _ = WebProbe.waitUntil(2) { false }
            let wc = WebProbe.contentPid(dash.web)
            let held0 = (WebProbe.js(dash.web, "return !!app.search.index()") as? Bool) ?? true
            let f0 = wc.map { footprint($0) } ?? "no pid"
            let served0 = dash.indexServed
            let t0 = Date()
            let res = WebProbe.js(dash.web, "app.searchOverlay.open({keepQuery: false}); app.search.setQuery('claim'); const i = await app.search.ready(20000); "
                                  + "return [!!i, JSON.stringify(app.stats.index), app.search.state().groups.length]", wait: 30) as? [Any] ?? []
            let ms = Int(Date().timeIntervalSince(t0) * 1000)
            _ = WebProbe.waitUntil(3) { false }
            let f1 = wc.map { footprint($0) } ?? "no pid"
            check(!held0 && (res[safe: 0] as? Bool) == true && ((res[safe: 2] as? Int) ?? 0) > 0 && dash.indexServed == served0 + 1,
                  "a fresh page fetches the index once, through the scheme handler, and searches it", "held before \(held0), groups \(res[safe: 2] ?? "?"), served \(served0) -> \(dash.indexServed)")
            info("index: search open to results in \(ms) ms, including Swift's re-read of the index (its bytes are let go at each close); page stats \(res[safe: 1] ?? "?")")
            info("index memory, WebContent \(wc.map(String.init) ?? "?"): before the index \(f0); with it loaded and searched \(f1)")
            snapshot(dash, "native-search-\(tag).png")

            // b. The same entries read again (a new `generated` stamp only): announced, and nothing moves.
            let fetches = { (WebProbe.js(dash.web, "return app.stats.index.fetches") as? Int) ?? -1 }
            let raw = (try? Data(contentsOf: indexFile)) ?? Data()
            let text = String(decoding: raw, as: UTF8.self)
            func variant(_ name: String, _ change: (String) -> String) -> URL {
                let u = out.appendingPathComponent("index-\(name)-\(tag).json")
                try? Data(change(text).utf8).write(to: u)
                return u
            }
            let restamped = variant("restamped") { $0.replacingOccurrences(of: #""generated":"[^"]*""#, with: #""generated":"2099-01-01T00:00:00Z""#, options: .regularExpression) }
            let v0 = m.indexVersion, seq0 = dash.doc?.sections["index.state"]?.seq ?? 0, n0 = fetches(), s0 = dash.indexServed
            m.indexFixture = restamped
            m.loadIndex(sync: true, force: true)
            _ = WebProbe.waitUntil(1.5) { false }
            let seq1 = dash.doc?.sections["index.state"]?.seq ?? 0, page1 = (WebProbe.js(dash.web, "return app.store.seqOf('index.state')") as? Int) ?? -1
            check(m.indexVersion == v0 && seq1 > seq0 && page1 == seq1 && fetches() == n0 && dash.indexServed == s0,
                  "a second read of the same index is announced and transfers nothing",
                  "version \(v0 ?? "nil") -> \(m.indexVersion ?? "nil"), index.state seq \(seq0) -> \(seq1) (page holds \(page1)), page fetches \(n0) -> \(fetches()), served \(s0) -> \(dash.indexServed)")
            // c. One title changed: a new version, fetched once while search is open.
            let edited = variant("edited") { $0.replacingOccurrences(of: #""title":""#, with: #""title":"probe-edited "#, options: [], range: $0.range(of: #""title":""#)) }
            m.indexFixture = edited
            m.loadIndex(sync: true, force: true)
            let moved = WebProbe.waitUntil(5) { fetches() == n0 + 1 }
            check(m.indexVersion != v0 && moved && dash.indexServed == s0 + 1, "a read with one entry changed is a new version, fetched once",
                  "version \(v0 ?? "nil") -> \(m.indexVersion ?? "nil"), page fetches \(n0) -> \(fetches()), served \(s0) -> \(dash.indexServed)")
            m.indexFixture = indexFile
            m.loadIndex(sync: true, force: true)
            _ = WebProbe.waitUntil(5) { fetches() == n0 + 2 }
            _ = WebProbe.js(dash.web, "app.searchOverlay.close(); return true")

            // d. An id with no pane opens the page's card; Back steps out of it first.
            if let assoc = doc.entries.first(where: { $0.kind == "association" }) {
                let pane0 = WebProbe.js(dash.web, "return app.pane()") as? String
                let rep = WebProbe.js(dash.web, "return await app.openId(i)", ["i": assoc.id]) as? [String: Any]
                _ = WebProbe.waitUntil(1.5) { (WebProbe.js(dash.web, "return app.search.state().detail") as? String) != nil }
                let st = WebProbe.js(dash.web, "const s = app.search.state(); const c = document.querySelector('.dcard'); const b = c?.getBoundingClientRect(); "
                                     + "return [s.open, s.detail, !!b && b.height > 0 && b.top < innerHeight && b.bottom > 0]") as? [Any] ?? []
                check((rep?["card"] as? [String: Any])?["kind"] as? String == "association" && (st[safe: 0] as? Bool) == true
                      && (st[safe: 1] as? String) == assoc.uid && (st[safe: 2] as? Bool) == true,
                      "openId on an association, which no pane carries, opens the page's search card, visible", "reply \(rep ?? [:]), state \(st)")
                snapshot(dash, "native-search-detail-\(tag).png")
                dash.command("back")
                _ = WebProbe.waitUntil(0.6) { false }
                let after = WebProbe.js(dash.web, "return [app.search.state().open, app.pane()]") as? [Any] ?? []
                check((after[safe: 0] as? Bool) == false && (after[safe: 1] as? String) == pane0,
                      "⌘[ steps out of the card first: the search closes and the pane stays", "\(after), pane before \(pane0 ?? "nil")")
            } else { note("no association in the index: the card from an id chip not exercised") }
            // e. An id the index does not know becomes a search for it.
            _ = WebProbe.js(dash.web, "return await app.openId('zzzz-no-such-id')")
            _ = WebProbe.waitUntil(0.6) { false }
            let unk = WebProbe.js(dash.web, "const s = app.search.state(); return [s.open, s.query]") as? [Any] ?? []
            check((unk[safe: 0] as? Bool) == true && (unk[safe: 1] as? String) == "zzzz-no-such-id",
                  "an id the index does not know opens the search on it", "\(unk)")
            _ = WebProbe.js(dash.web, "app.searchOverlay.close(); return true")

            // f. Back across the page's panes, Settings among them now, from the page's sidebar.
            _ = WebProbe.js(dash.web, "app.command('pane:flow'); app.command('pane:ledger'); app.command('pane:reader'); return true")
            _ = WebProbe.waitUntil(0.5) { false }
            let nativeAsks0 = dash.events.filter { $0.hasPrefix("native dive") || $0.contains("nav.native") }.count
            _ = WebProbe.js(dash.web, "document.querySelector('.nav-item[data-pane=\"settings\"]').click(); return true")
            let onSettings = WebProbe.waitUntil(3) { dash.lastPane == "settings" }
            dash.command("back")
            let backIn = WebProbe.waitUntil(3) { dash.lastPane == "reader" && (WebProbe.js(dash.web, "return app.pane()") as? String) == "reader" }
            let nativeAsks = dash.events.filter { $0.hasPrefix("native dive") || $0.contains("nav.native") }.count - nativeAsks0
            check(onSettings && backIn && nativeAsks == 0, "Settings opens on the page from its sidebar, and ⌘[ returns to Reader",
                  "on Settings \(onSettings), back on Reader \(backIn), native asks \(nativeAsks)")
            dash.command("back")
            _ = WebProbe.waitUntil(0.5) { false }
            let p1 = WebProbe.js(dash.web, "return app.pane()") as? String
            dash.command("back")
            _ = WebProbe.waitUntil(0.5) { false }
            let p2 = WebProbe.js(dash.web, "return app.pane()") as? String
            check(p1 == "ledger" && p2 == "flow", "⌘[ steps back across the page's panes: Reader, Ledger, Flow", "\(p1 ?? "nil"), \(p2 ?? "nil")")
            // g. From Settings into Reader by an id, and ⌘[ back to Settings.
            if let f = r.findings.first {
                m.open(Dive(pane: .settings))
                _ = WebProbe.waitUntil(1) { dash.lastPane == "settings" }
                _ = m.openId(f.cluster)
                let inReader = WebProbe.waitUntil(3) { dash.lastPane == "reader" }
                dash.command("back")
                let out = WebProbe.waitUntil(3) { (WebProbe.js(dash.web, "return app.pane()") as? String) == "settings" }
                check(inReader && out, "an id opened from Settings opens the page's Reader; ⌘[ returns to Settings",
                      "in Reader \(inReader), back on Settings \(out) (\(dash.lastPane))")
            }
            // h. Changes on the page, for the frame list.
            m.open(Dive(pane: .changes))
            _ = WebProbe.waitUntil(0.6) { false }
            snapshot(dash, "native-changes-\(tag).png")
            m.open(Dive(pane: .flow))
            _ = WebProbe.waitUntil(0.5) { false }
        }

        // MARK: perf

        /// The window's cost alone, in a fresh process: idle before, cold open, Flow
        /// still for 60 s, close, idle after. Nothing else runs first, so the app
        /// figures compare with today's window.
        mutating func perfOnly(_ m: AppModel) {
            guard let res = Bundle.main.resourceURL?.appendingPathComponent("web") else { return }
            let me = getpid()
            _ = WebProbe.waitUntil(3) { false }
            info("perf before open: app \(footprint(me)), cputime \(cpu(me) ?? -1) s")
            let dash = WebDashboard(model: m, root: res, offscreen: true)
            dash.layoutDir = freshLayoutDir()
            m.webOpen = { [weak dash] d in dash?.open(d) }
            autoreleasepool {
                dash.show()
                let ready = WebProbe.waitUntil(10) { dash.ready }
                check(ready, "cold open: ready in \(dash.openMs ?? -1) ms", "first data \(Int(dash.pageTimes["firstData"] ?? -1)) ms after page t0")
                info("perf look worn: \(WebProbe.js(dash.web, "return [app.looks.theme(), app.looks.palette(), app.looks.scheme()].join(' ')") ?? "?")")
            }
            var wc: pid_t?
            autoreleasepool { measure(dash, m); wc = WebProbe.contentPid(dash.web) }
            autoreleasepool { patternsStill(dash, m) }
            autoreleasepool { hoverSweep(dash, m) }
            autoreleasepool { hiddenPane(dash, m) }
            autoreleasepool { switches(dash) }
            autoreleasepool { stress(dash, m) }
            if let last = WebProbe.contentPid(dash.web) { wc = last }
            autoreleasepool { dash.closeWindow() }
            _ = WebProbe.waitUntil(2) { false }
            check(dash.weakWeb == nil && dash.weakHost == nil, "web view and host released after close")
            if let wc { check(WebProbe.waitUntil(10) { kill(wc, 0) != 0 }, "content process \(wc) gone within 10 s of close") }
            afterClose(dash)
            // Reopen after the idle: the page comes back, and the closed window cost nothing it keeps.
            autoreleasepool {
                dash.show()
                let ready = WebProbe.waitUntil(10) { dash.ready }
                check(ready, "reopen after idle: ready in \(dash.openMs ?? -1) ms", "first data \(Int(dash.pageTimes["firstData"] ?? -1)) ms after page t0")
                _ = WebProbe.waitUntil(2) { false }
                let wc2 = WebProbe.contentPid(dash.web)
                info("perf reopened: app \(footprint(me)), WebContent \(wc2.map { "\($0) \(footprint($0))" } ?? "no pid")")
            }
            autoreleasepool { dash.closeWindow() }
        }

        /// Only the §4.5 step 7 stress, in a fresh process: the quick loop for a memory fix.
        mutating func stressOnly(_ m: AppModel) {
            guard let res = Bundle.main.resourceURL?.appendingPathComponent("web") else { return }
            let dash = WebDashboard(model: m, root: res, offscreen: true)
            dash.layoutDir = freshLayoutDir()
            m.webOpen = { [weak dash] d in dash?.open(d) }
            dash.show()
            check(WebProbe.waitUntil(10) { dash.ready }, "cold open")
            autoreleasepool { stress(dash, m) }
            autoreleasepool { dash.closeWindow() }
        }

        /// Only the pane switches and a refresh, in a fresh process: about ten seconds.
        mutating func switchOnly(_ m: AppModel) {
            guard let res = Bundle.main.resourceURL?.appendingPathComponent("web") else { return }
            let dash = WebDashboard(model: m, root: res, offscreen: true)
            dash.layoutDir = freshLayoutDir()
            m.webOpen = { [weak dash] d in dash?.open(d) }
            dash.show()
            check(WebProbe.waitUntil(10) { dash.ready }, "cold open")
            autoreleasepool { switches(dash) }
            autoreleasepool { dash.closeWindow() }
        }

        /// How long the page takes to swap panes, layout included, and to take in a refresh of every section.
        mutating func switches(_ dash: WebDashboard) {
            _ = WebProbe.js(dash.web, "app.searchOverlay.open({keepQuery: false}); await app.search.ready(20000); app.searchOverlay.close(); return true", wait: 30)
            let js = """
            const ids = app.store.get("meta").panes.map((p) => p.id).filter((p) => p !== "flow");
            const lay = () => document.body.offsetHeight;
            for (const id of ids) { app.command("pane:" + id); lay(); }
            await app.patterns.whenLaid();
            const time = (f) => { const a = []; for (let i = 0; i < 7; i++) { app.command("pane:flow"); lay(); const t = performance.now(); f(); lay(); a.push(performance.now() - t); } return a.sort((x, y) => x - y)[3]; };
            const out = {};
            for (const id of ids) out[id] = time(() => app.command("pane:" + id));
            out.refresh = time(() => { for (const n of ["flow", "meta", "ledger", "reader", "landing", "changes", "settings", "lists"]) { const d = app.store.get(n); if (d) app.store.apply(n, app.store.seqOf(n) + 1, structuredClone(d)); } });
            return JSON.stringify(out);
            """
            info("perf pane switch from Flow, median ms: \(WebProbe.js(dash.web, js, wait: 60) ?? "no answer")")
        }

        /// Patterns with the index loaded, still for 60 s: the window's CPU and the memory limits of §4.2.
        mutating func patternsStill(_ dash: WebDashboard, _ m: AppModel) {
            guard let wc = WebProbe.contentPid(dash.web) else { note("patterns still: no content pid"); return }
            let me = getpid()
            m.open(Dive(pane: .patterns))
            _ = WebProbe.waitUntil(5) { (WebProbe.js(dash.web, "return app.stats.layout?.key ?? null") as? String) != nil }
            _ = WebProbe.js(dash.web, "app.patterns.settle(); return true")
            _ = WebProbe.waitUntil(2) { false }
            let f0 = (footprint(me), footprint(wc))
            // The index, read once the way search reads it (a Swift re-read, one fetch, one parse), then search shut.
            _ = WebProbe.js(dash.web, "app.searchOverlay.open({keepQuery: false}); app.search.setQuery('claim'); await app.search.ready(20000); app.searchOverlay.close(); return true", wait: 30)
            _ = WebProbe.waitUntil(3) { false }
            let idx = WebProbe.js(dash.web, "return JSON.stringify(app.stats.index)") as? String ?? "?"
            let f1 = (footprint(me), footprint(wc))
            info("perf index: WebContent before \(f0.1) -> with the index loaded \(f1.1); page stats \(idx)")
            info("perf Patterns, index loaded, t0: app \(f1.0), WebContent \(f1.1)")
            let d0 = WebProbe.js(dash.web, "return JSON.stringify([app.stats.frames, app.stats.draws])") as? String ?? ""
            let c0 = (cpu(me), cpu(wc))
            _ = WebProbe.waitUntil(60) { false }
            let c1 = (cpu(me), cpu(wc))
            let d1 = WebProbe.js(dash.web, "return JSON.stringify([app.stats.frames, app.stats.draws])") as? String ?? ""
            let pct = { (a: Double?, b: Double?) in (a != nil && b != nil) ? (b! - a!) / 60 * 100 : -1 }
            let f2 = (footprint(me), footprint(wc))
            let appCPU = pct(c0.0, c1.0), wcCPU = pct(c0.1, c1.1)
            info("perf Patterns still 60 s: app CPU \(String(format: "%.2f%%", appCPU)) (\(c0.0 ?? -1) -> \(c1.0 ?? -1) s), WebContent CPU \(String(format: "%.2f%%", wcCPU)) (\(c0.1 ?? -1) -> \(c1.1 ?? -1) s)")
            info("perf Patterns still after 60 s: app \(f2.0), WebContent \(f2.1)")
            check(d0 == d1, "Patterns still 60 s: frames and draws flat", "before \(d0), after \(d1)")
            check(appCPU >= 0 && appCPU < 2 && wcCPU >= 0 && wcCPU < 0.5, "Patterns still 60 s: app CPU under 2%, WebContent CPU about 0", String(format: "app %.2f%%, WebContent %.2f%%", appCPU, wcCPU))
            if let a = mb(footprint: f2.0), let w = mb(footprint: f2.1) {
                check(a + w <= 250 && w <= 150, "Patterns, index loaded, 60 s: app + WebContent at most 250 MB, WebContent at most 150 MB", "app \(a) MB + WebContent \(w) MB = \(a + w) MB")
            } else { check(false, "memory figures readable", "\(f2)") }
        }

        /// A pane that is not shown draws nothing and holds no animation, even while data lands.
        mutating func hiddenPane(_ dash: WebDashboard, _ m: AppModel) {
            _ = WebProbe.js(dash.web, "app.patterns.settle(); return true")
            m.open(Dive(pane: .flow))
            _ = WebProbe.waitUntil(1) { false }
            let read = "return JSON.stringify([app.stats.draws.patterns ?? {}, app.stats.animations, app.stats.frames])"
            let a = WebProbe.js(dash.web, read) as? String ?? ""
            dash.refreshDoc()
            _ = WebProbe.waitUntil(5) { false }
            let b = WebProbe.js(dash.web, read) as? String ?? ""
            check(a == b && a != "", "Patterns hidden behind Flow: no draws, no animations, no frames over 5 s and a refresh", "before \(a), after \(b)")
        }

        /// The §4.5 step 7 stress: the window at a large size, 20 filter changes and 20 look changes with the index loaded.
        mutating func stress(_ dash: WebDashboard, _ m: AppModel) {
            let me = getpid()
            func post(_ action: String, _ args: Any) { _ = WebProbe.js(dash.web, "return await window.webkit.messageHandlers.idream.postMessage({action: a, args: g})", ["a": action, "g": args], wait: 8) }
            m.open(Dive(pane: .patterns))
            _ = WebProbe.waitUntil(3) { false }
            dash.window?.setContentSize(NSSize(width: 2560, height: 1440))
            _ = WebProbe.waitUntil(2) { false }
            let cats = WebProbe.js(dash.web, "return [...new Set(app.patterns.graph().nodes.map((n) => n.category))]") as? [String] ?? []
            for i in 0..<20 {
                let pick = cats.isEmpty ? [] : [cats[i % cats.count]]
                _ = WebProbe.js(dash.web, "app.patterns.setFilter({cats: c, search: s}); return true", ["c": pick, "s": i % 3 == 0 ? "claim" : ""])
                _ = WebProbe.waitUntil(0.15) { false }
            }
            _ = WebProbe.js(dash.web, "app.patterns.clear(); return true")
            let bytes1 = WebProbe.js(dash.web, "return app.stats.canvasBytes ?? 0") as? Int ?? 0
            let wc1 = WebProbe.contentPid(dash.web)
            info("perf stress 2560x1440, 20 filter changes: canvas backing stores \(bytes1 / 1_000_000) MB, WebContent \(wc1.map { footprint($0) } ?? "no pid")")
            let looks = Array(Looks.built.keys).sorted()
            let start = Looks.theme(m.defaults)
            let shape = "return JSON.stringify([document.querySelectorAll('*').length, document.querySelectorAll('canvas').length, document.querySelectorAll('.pane').length, app.watches()])"
            var grown: [Int] = []
            var shapes: [String] = []
            for i in 0..<20 {
                post("ui.set", ["key": "ui.theme", "value": looks[i % looks.count]])
                _ = WebProbe.waitUntil(0.6) { false }
                if i % 4 == 3, let w = WebProbe.contentPid(dash.web) {
                    let fp = footprint(w)
                    let sh = WebProbe.js(dash.web, shape) as? String ?? "?"
                    info("perf stress look change \(i + 1): WebContent \(fp); page [nodes, canvases, panes, resize watches] \(sh)")
                    if let n = mb(footprint: fp) { grown.append(n) }
                    shapes.append(sh)
                }
            }
            post("ui.set", ["key": "ui.theme", "value": start])
            _ = WebProbe.waitUntil(2) { false }
            let bytes2 = WebProbe.js(dash.web, "return app.stats.canvasBytes ?? 0") as? Int ?? 0
            let wc2 = WebProbe.contentPid(dash.web)
            let f = wc2.flatMap { mb(footprint: footprint($0)) }
            info("perf stress after 20 look changes (\(looks.joined(separator: ", "))): canvas backing stores \(bytes2 / 1_000_000) MB, app \(footprint(me)), WebContent \(wc2.map { footprint($0) } ?? "no pid")")
            check(bytes2 <= 72_000_000 && bytes1 <= 72_000_000, "canvas pixel memory within the 72 MB budget", "\(bytes1 / 1_000_000) MB after filters, \(bytes2 / 1_000_000) MB after look changes")
            // A look change tears one set of panes down and builds another: what stands afterwards is one set.
            let flat = shapes.count == 5 && Set(shapes.dropFirst()).count == 1
            check(flat, "20 look changes leave one set of panes: nodes, canvases, panes and resize watches stop growing", "\(shapes)")
            // Memory is read, not capped, here (§4.2 caps only the 60 s Patterns state); growth from change 5 to 20 must stay small.
            if let a = grown.first, let z = grown.last { check(z - a <= 60, "WebContent grew at most 60 MB from the 4th to the 20th look change (same look each time)", "\(a) -> \(z) MB, final \(f ?? -1) MB") }
            dash.window?.setContentSize(NSSize(width: 1240, height: 820))
        }

        /// A tall window is full of findings at every text size, in the Mac's own engine: its rounding differs from Chrome's.
        mutating func tallFlow(_ dash: WebDashboard, _ m: AppModel) {
            let was = m.defaults.string(forKey: "ui.scale")
            m.open(Dive(pane: .flow))
            dash.window?.setContentSize(NSSize(width: 1811, height: 1379))
            var said: [String] = [], full = true
            for size in UIScale.allCases {
                _ = dash.setUI("ui.scale", size.rawValue)
                _ = WebProbe.waitUntil(0.5) { false }
                // A window off screen draws no frames, so the resize watcher waits; a fresh record fits the rows at once.
                _ = WebProbe.js(dash.web, "app.store.apply('flow', app.store.seqOf('flow') + 1, { ...app.store.get('flow') }); return true")
                _ = WebProbe.waitUntil(0.3) { false }
                // How much of the pane's height is left empty under its last card.
                let left = WebProbe.js(dash.web, "const s = document.querySelector('.pane:not([hidden]) .pane-scroll'), b = s.getBoundingClientRect(); return (b.bottom - Math.max(...[...s.querySelectorAll('*')].map((e) => e.getBoundingClientRect().bottom))) / b.height") as? Double ?? 1
                said.append(String(format: "%@ %.0f%%", size.rawValue, left * 100) + " \(WebProbe.js(dash.web, "return document.querySelectorAll('.pane-flow [data-id^=\"chain:\"]').length") as? Int ?? -1) rows"); full = full && left < 0.12
            }
            check(full, "Flow fills a tall window at every text size", said.joined(separator: ", "))
            _ = dash.setUI("ui.scale", was ?? UIScale.standard.rawValue)
            dash.window?.setContentSize(NSSize(width: 1240, height: 820))
        }

        /// The smallest window at the largest text: no words run past the edge of any page. The size changes
        /// live, as an owner changes it, since the Mac's engine then kept the layout of the size before.
        mutating func smallWindow(_ dash: WebDashboard, _ m: AppModel) {
            let was = m.defaults.string(forKey: "ui.scale"), look = Looks.theme(m.defaults)
            dash.window?.setContentSize(NSSize(width: 1000, height: 640))
            var off: [String] = []
            let past = """
                const v = document.querySelector('.pane:not([hidden]) .pane-scroll'); if (!v) return ''; const b = v.getBoundingClientRect(), out = new Set();
                const scrolls = (e) => { for (let p = e.parentElement; p && p !== v; p = p.parentElement) if (/^pt-/.test(p.className) && /auto|scroll/.test(getComputedStyle(p).overflowX)) return true; return false; };
                for (const e of v.querySelectorAll('*')) { if (e.children.length || !e.textContent.trim() || (e.closest('svg') && !/^(text|tspan)$/.test(e.localName))) continue; const r = e.getBoundingClientRect();
                  if (r.width > 1 && r.height > 1 && r.right > b.right + 1 && !scrolls(e)) out.add(`${e.textContent.trim().slice(0, 24)} (${Math.round(r.left)} to ${Math.round(r.right)}, page ends ${Math.round(b.right)})`); }
                return [...out].slice(0, 3).join(' / ')
                """
            for theme in Looks.order {
                _ = dash.setUI("ui.scale", UIScale.small.rawValue)
                _ = dash.setUI(Looks.themeKey, theme)
                _ = WebProbe.waitUntil(1.2) { false }
                _ = dash.setUI("ui.scale", UIScale.largest.rawValue)
                for pane in Pane.allCases {
                    m.open(Dive(pane: pane))
                    _ = WebProbe.waitUntil(0.25) { false }
                    if let s = WebProbe.js(dash.web, past) as? String, !s.isEmpty { off.append("\(theme) \(pane): \(s)"); snapshot(dash, "small-\(theme)-\(pane).png") }
                }
            }
            check(off.isEmpty, "the smallest window at the largest text keeps every word on the page, in all four looks", off.joined(separator: "; "))
            _ = dash.setUI("ui.scale", was ?? UIScale.standard.rawValue)
            _ = dash.setUI(Looks.themeKey, look)
            _ = WebProbe.waitUntil(1) { false }
            dash.window?.setContentSize(NSSize(width: 1240, height: 820))
        }

        /// phys_footprint in MB from `footprint(_:)`'s text.
        func mb(footprint s: String) -> Int? {
            guard let r = s.range(of: #"phys_footprint: (\d+) (KB|MB|GB)"#, options: .regularExpression) else { return nil }
            let parts = s[r].split(separator: " ")
            guard parts.count >= 3, let n = Int(parts[1]) else { return nil }
            switch parts[2] { case "KB": return n / 1024; case "GB": return n * 1024; default: return n }
        }

        mutating func measure(_ dash: WebDashboard, _ m: AppModel) {
            guard let wc = WebProbe.contentPid(dash.web) else { note("perf: no content pid"); return }
            let me = getpid()
            _ = WebProbe.js(dash.web, "app.flow.clear(); document.activeElement?.blur(); return true")
            _ = WebProbe.waitUntil(2) { false }
            let f0 = WebProbe.js(dash.web, "return [app.stats.frames, JSON.stringify(app.stats.draws)]") as? [Any]
            let c0 = (cpu(me), cpu(wc)), m0 = (footprint(me), footprint(wc))
            info("perf open t0: app \(me) \(m0.0), WebContent \(wc) \(m0.1)")
            _ = WebProbe.waitUntil(60) { false }
            let c1 = (cpu(me), cpu(wc)), m1 = (footprint(me), footprint(wc))
            let f1 = WebProbe.js(dash.web, "return [app.stats.frames, JSON.stringify(app.stats.draws)]") as? [Any]
            let pct = { (a: Double?, b: Double?) in (a != nil && b != nil) ? String(format: "%.2f%%", (b! - a!) / 60 * 100) : "?" }
            info("perf Flow open still 60 s: app CPU \(pct(c0.0, c1.0)) (\(c0.0 ?? -1) -> \(c1.0 ?? -1) s), WebContent CPU \(pct(c0.1, c1.1)) (\(c0.1 ?? -1) -> \(c1.1 ?? -1) s)")
            info("perf Flow open after 60 s: app \(m1.0), WebContent \(m1.1)")
            check("\(f0 ?? [])" == "\(f1 ?? [])", "frames and draws flat over 60 s still", "before \(f0 ?? []), after \(f1 ?? [])")
            // A reopen, timed.
            dash.requestClose()
            _ = WebProbe.waitUntil(1) { false }
            dash.show()
            _ = WebProbe.waitUntil(10) { dash.ready }
            info("perf reopen: ready in \(dash.openMs ?? -1) ms, first data \(Int(dash.pageTimes["firstData"] ?? -1)) ms after page t0")
        }

        /// A layout folder of the probe's own, emptied, so the first open always lays out.
        func freshLayoutDir() -> URL {
            let d = out.appendingPathComponent("layout-\(tag)")
            if FileManager.default.fileExists(atPath: d.path) { try? FileManager.default.trashItem(at: d, resultingItemURL: nil) }
            return d
        }

        mutating func patternsLayout(_ dash: WebDashboard, _ m: AppModel) {
            let r = m.record!
            func openPatterns() -> [String: Any]? {
                m.open(Dive(pane: .patterns))
                _ = WebProbe.waitUntil(5) { (WebProbe.js(dash.web, "return app.stats.layout?.key ?? null") as? String) != nil }
                return WebProbe.js(dash.web, "return app.stats.layout ?? null") as? [String: Any]
            }
            let first = openPatterns()
            let key = first?["key"] as? String ?? ""
            let saved = WebProbe.waitUntil(2) { FileManager.default.fileExists(atPath: dash.layoutDir.appendingPathComponent("\(key).json").path) }
            check(first?["hit"] as? Bool == false && saved, "first open lays out \(r.patterns.count) nodes in \(first?["ms"] ?? "?") ms and saves layout \(key)",
                  "\(first ?? [:])")
            _ = WebProbe.waitUntil(0.3) { false }
            snapshot(dash, "native-patterns-\(tag).png")
            dash.requestClose()
            _ = WebProbe.waitUntil(1) { false }
            dash.show()
            _ = WebProbe.waitUntil(10) { dash.ready }
            let second = openPatterns()
            check(second?["hit"] as? Bool == true && second?["key"] as? String == key, "second open logs layout: cache hit", "\(second ?? [:])")
            let served = dash.events.contains { $0 == "layout served \(key)" }
            check(served, "the cached layout came through the scheme handler", "events \(dash.events.suffix(5))")
            m.open(Dive(pane: .flow))
            _ = WebProbe.waitUntil(0.5) { false }
        }

        /// Patterns with the pointer sweeping the map for 10 s, at about 60 moves a second, as today's baseline did by hand.
        mutating func hoverSweep(_ dash: WebDashboard, _ m: AppModel) {
            guard let wc = WebProbe.contentPid(dash.web) else { note("hover: no content pid"); return }
            let me = getpid()
            m.open(Dive(pane: .patterns))
            _ = WebProbe.waitUntil(5) { (WebProbe.js(dash.web, "return app.stats.layout?.key ?? null") as? String) != nil }
            _ = WebProbe.js(dash.web, "app.patterns.settle(); return true")
            _ = WebProbe.waitUntil(2) { false }
            let rect = WebProbe.js(dash.web, "const r = document.querySelector('.pt-over').getBoundingClientRect(); return [r.left, r.top, r.width, r.height]") as? [Double] ?? [0, 0, 0, 0]
            let d0 = WebProbe.js(dash.web, "return [app.stats.draws.patterns?.main ?? 0, app.stats.draws.patterns?.over ?? 0, app.stats.frames]") as? [Int] ?? []
            let c0 = (cpu(me), cpu(wc)), f0 = footprint(wc)
            let start = Date()
            var moves = 0
            while Date().timeIntervalSince(start) < 10 {
                let t = Double(moves)
                let x = rect[0] + 10 + (t * 7).truncatingRemainder(dividingBy: max(1, rect[2] - 20))
                let y = rect[1] + 10 + (t * 3.1).truncatingRemainder(dividingBy: max(1, rect[3] - 20))
                _ = WebProbe.js(dash.web, "app.patterns.hoverAt(x, y); return true", ["x": x, "y": y])
                moves += 1
                _ = WebProbe.waitUntil(0.012) { false }
            }
            let secs = Date().timeIntervalSince(start)
            let c1 = (cpu(me), cpu(wc))
            let d1 = WebProbe.js(dash.web, "return [app.stats.draws.patterns?.main ?? 0, app.stats.draws.patterns?.over ?? 0, app.stats.frames]") as? [Int] ?? []
            let pct = { (a: Double?, b: Double?) in (a != nil && b != nil) ? String(format: "%.1f%%", (b! - a!) / secs * 100) : "?" }
            info("perf Patterns hover sweep \(String(format: "%.1f", secs)) s, \(moves) moves: WebContent CPU \(pct(c0.1, c1.1)) (\(c0.1 ?? -1) -> \(c1.1 ?? -1) s), "
                 + "app CPU \(pct(c0.0, c1.0)) (includes the probe's own \(moves) script calls), WebContent \(f0) -> \(footprint(wc))")
            check(d0.count == 3 && d1.count == 3 && d1[0] == d0[0] && d1[1] - d0[1] <= moves,
                  "hover sweep: main layer draws unchanged, at most one overlay draw per move", "main \(d0.first ?? -1) -> \(d1.first ?? -1), overlay \(d0[safe: 1] ?? -1) -> \(d1[safe: 1] ?? -1), frames \(d0[safe: 2] ?? -1) -> \(d1[safe: 2] ?? -1)")
            let canvas = WebProbe.js(dash.web, "return app.stats.canvasBytes ?? 0") as? Int ?? 0
            info("perf Patterns canvas backing stores \(canvas / 1_000_000) MB (3 canvases)")
        }

        mutating func afterClose(_ dash: WebDashboard) {
            let me = getpid()
            info("perf closed t0: app \(footprint(me))")
            let c0 = cpu(me)
            // Wakeups over the first 10 s of the idle, as the spec reads them (`top` is its own process).
            let top = Runner.run("/usr/bin/top", ["-l", "2", "-s", "10", "-stats", "pid,command,cpu,idlew", "-pid", String(me)], timeout: 40)
            // `idlew` is a running count of idle wakeups: the second sample minus the first, over the 10 s between them.
            let rows = String(decoding: top.out, as: UTF8.self).split(separator: "\n").filter { $0.hasPrefix("\(me) ") }.map(String.init)
            let counts = rows.compactMap { $0.split(separator: " ").last.flatMap { Int($0.trimmingCharacters(in: CharacterSet(charactersIn: "+"))) } }
            let perSec = counts.count == 2 ? Double(counts[1] - counts[0]) / 10 : nil
            info("perf closed top, two samples 10 s apart (pid, command, CPU %, idle wakeups): \(rows.joined(separator: " | ")); wakeups per second \(perSec.map { String(format: "%.1f", $0) } ?? "unread")")
            check(perSec.map { $0 <= 1 } ?? false, "closed: wakeups 1 per second or fewer", rows.joined(separator: " | "))
            // The run loop is let sleep for a second at a time, so the probe adds one wakeup a second and the app's own timers fire as they would.
            let end = Date().addingTimeInterval(max(0, idleSecs - 10))
            while Date() < end { autoreleasepool { _ = RunLoop.current.run(mode: .default, before: min(end, Date().addingTimeInterval(1))) } }
            let c1 = cpu(me)
            let pct = c0 != nil && c1 != nil ? (c1! - c0!) / idleSecs * 100 : -1
            info("perf closed after \(Int(idleSecs)) s: app \(footprint(me)), app CPU \(pct >= 0 ? String(format: "%.2f%%", pct) : "?")")
            check(pct >= 0 && pct < 0.1, "closed idle \(Int(idleSecs)) s: app CPU under 0.1%", String(format: "%.2f%%", pct))
        }

        func cpu(_ pid: pid_t) -> Double? {
            let r = Runner.run("/bin/ps", ["-o", "cputime=", "-p", String(pid)], timeout: 5)
            let s = String(decoding: r.out, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
            let parts = s.split(separator: ":").compactMap { Double($0) }
            guard !parts.isEmpty else { return nil }
            return parts.reduce(0) { $0 * 60 + $1 }
        }

        func footprint(_ pid: pid_t) -> String {
            let r = Runner.run("/usr/bin/footprint", ["-p", String(pid)], timeout: 20)
            let text = String(decoding: r.out, as: UTF8.self)
            let pick = text.split(separator: "\n").filter { $0.contains("phys_footprint") }.map { $0.trimmingCharacters(in: .whitespaces) }
            return pick.isEmpty ? "footprint unread" : pick.joined(separator: ", ")
        }

        // MARK: helpers

        func saveNative(_ view: NSView?, _ name: String) {
            guard let v = view, let rep = v.bitmapImageRepForCachingDisplay(in: v.bounds) else { return }
            v.cacheDisplay(in: v.bounds, to: rep)
            try? rep.representation(using: .png, properties: [:])?.write(to: out.appendingPathComponent(name))
        }

        mutating func snapshot(_ dash: WebDashboard, _ name: String) {
            guard let web = dash.web else { return }
            var image: NSImage?
            var done = false
            web.takeSnapshot(with: nil) { i, _ in image = i; done = true }
            _ = WebProbe.waitUntil(10) { done }
            guard let img = image, let tiff = img.tiffRepresentation, let rep = NSBitmapImageRep(data: tiff),
                  let png = rep.representation(using: .png, properties: [:]) else {
                check(false, "takeSnapshot of the page", name)
                return
            }
            try? png.write(to: out.appendingPathComponent(name))
            info("snapshot \(name) \(rep.pixelsWide)x\(rep.pixelsHigh)")
        }
    }

    // MARK: run loop helpers

    /// Spins the run loop until the condition holds or the time is up, draining a pool per turn.
    static func waitUntil(_ seconds: TimeInterval, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(seconds)
        while Date() < end {
            if cond() { return true }
            autoreleasepool { _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.05)) }
        }
        return cond()
    }

    /// Runs a function body in the page and waits for its value.
    static func js(_ web: WKWebView?, _ body: String, _ args: [String: Any] = [:], wait: TimeInterval = 5) -> Any? {
        guard let web else { return nil }
        var done = false
        var value: Any?
        web.callAsyncJavaScript(body, arguments: args, in: nil, in: .page) { result in
            switch result {
            case .success(let v): value = v
            case .failure(let e): value = ["jsError": "\(e)"]
            }
            done = true
        }
        _ = WebProbe.waitUntil(wait) { done }
        return value
    }

    static func contentPid(_ web: WKWebView?) -> pid_t? {
        guard let web, web.responds(to: NSSelectorFromString("_webProcessIdentifier")) else { return nil }
        let n = (web.value(forKey: "_webProcessIdentifier") as? NSNumber)?.int32Value ?? 0
        return n > 0 ? n : nil
    }
}

