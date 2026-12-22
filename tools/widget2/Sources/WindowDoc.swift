import AppKit
import Combine
import CryptoKit

/// What the HTML dashboard reads: the record and the window's settings, cut
/// into named sections the page fetches as JSON.
///
/// Every number the page shows is computed here, from the same `Record` the
/// native views read. Each section carries a hash of its bytes and a sequence
/// number that rises when the hash changes, so the page fetches only what
/// moved and can drop a late, older answer. Design: SPEC.md §2.2.
@MainActor
final class WindowDoc {
    struct Section { var bytes: Data; var hash: String; var seq: Int }

    let model: AppModel
    private(set) var sections: [String: Section] = [:]
    /// Called with the sections whose bytes changed, after a coalesced rebuild.
    var onChange: (([String: Int]) -> Void)?
    private(set) var rebuilds = 0
    private var subs = Set<AnyCancellable>()
    private var pending: DispatchWorkItem?

    init(model: AppModel) { self.model = model }

    /// Starts following the model: one rebuild per 50 ms of changes.
    func start() {
        guard subs.isEmpty else { return }
        model.objectWillChange.sink { [weak self] _ in self?.schedule() }.store(in: &subs)
        model.settings.objectWillChange.sink { [weak self] _ in self?.schedule() }.store(in: &subs)
        rebuild()
    }

    /// Stops following and drops every cached section; the window has closed.
    func stop() {
        subs.removeAll()
        pending?.cancel()
        pending = nil
        sections = [:]
    }

    private func schedule() {
        guard pending == nil else { return }
        let w = DispatchWorkItem { [weak self] in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.pending = nil
                let changed = self.rebuild()
                if !changed.isEmpty { self.onChange?(changed) }
            }
        }
        pending = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05, execute: w)
    }

    /// Encodes every section and returns the ones whose bytes changed, with their new seq.
    @discardableResult
    func rebuild() -> [String: Int] {
        rebuilds += 1
        var changed: [String: Int] = [:]
        for (name, value) in Self.build(model) {
            // With no record a section is a bare null; without `.fragmentsAllowed` Foundation raises an
            // Objective-C exception for it, which `try?` cannot catch and which ends the app.
            guard let bytes = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .fragmentsAllowed]) else { continue }
            let hash = SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined().prefix(12)
            if sections[name]?.hash == String(hash) { continue }
            let seq = (sections[name]?.seq ?? 0) + 1
            sections[name] = Section(bytes: bytes, hash: String(hash), seq: seq)
            changed[name] = seq
        }
        return changed
    }

    var versions: [String: Int] { sections.mapValues(\.seq) }

    // MARK: sections

    static func build(_ m: AppModel) -> [String: Any] {
        var out: [String: Any] = ["meta": meta(m), "copy": copy(), "prefs": prefs(m)]
        out["flow"] = m.record.map { flow($0) } ?? NSNull()
        out["patterns"] = m.record.map { patterns($0) } ?? NSNull()
        out["ledger"] = m.record.map { ledger($0) } ?? NSNull()
        out["reader"] = m.record.map { reader($0) } ?? NSNull()
        out["landing"] = m.record.map { landing($0) } ?? NSNull()
        out["changes"] = m.record.map { changes($0, history: m.changeHistory) } ?? NSNull()
        out["index.state"] = indexState(m)
        out["lists"] = lists()
        out["index.flip"] = flip(m)
        out["settings"] = SettingsExport.build(m.settings, jobs: m.record?.jobs ?? [], dock: DockPresence.showsInSwitcher(in: m.defaults), cli: m.settings.binary())
        return out
    }

    // MARK: the lists

    /// What each list home shows: its kinds, its columns with the tooltip each
    /// header carries, and the column its chips are made from (`ListSpec`). The
    /// rows themselves come from the index, which the page fetches once.
    static func lists() -> [String: Any] {
        var specs: [String: Any] = [:]
        for p in Pane.lists {
            guard let s = ListSpec.of(p) else { continue }
            specs[p.rawValue] = [
                "title": p.title, "kinds": s.kinds, "chipColumn": s.chipColumn.map { $0 as Any } ?? NSNull(),
                "columns": s.columns.map { ["key": $0, "title": ListPane.columnHelp($0)] },
            ]
        }
        return ["cap": ListPane.cap, "specs": specs, "chipsShown": 10, "logShown": LogBlock.shown, "linksShown": 40]
    }

    /// A promotion or demotion in flight, and the last one's answer (`flipIntervention`).
    static func flip(_ m: AppModel) -> [String: Any] {
        ["busy": m.flipBusy.sorted(),
         "note": m.flipNote.map { ["id": $0.id, "text": $0.text, "failed": $0.failed] as [String: Any] } ?? NSNull()]
    }

    // MARK: Changes and the index

    /// Every change kept, newest first, each with where it happened. The words
    /// are `ChangesPane`'s: unseen means the record still counts it.
    static func changes(_ r: Record, history: [Change]) -> [String: Any] {
        let unseen = Set(r.since.unseen.map(\.id))
        let rows: [[String: Any]] = history.map { c in
            let age = r.now.timeIntervalSince(c.seen)
            return ["id": c.id, "kind": c.kind, "word": c.kindWord, "text": c.text, "cause": "because " + c.cause,
                    "unseen": unseen.contains(c.id), "age": ageText(age), "ageTip": absoluteTime(age: age, now: r.now),
                    "dive": diveDict(c.dive)]
        }
        return [
            "line": "\(plural(unseen.count, "unseen change")) · \(plural(history.count, "change")) kept",
            "rows": rows,
            "empty": "nothing yet: changes are counted from your first look onwards",
        ]
    }

    /// Whether the page can have the index: its content version, how many items
    /// it holds, or why it could not be read. The bytes themselves are served at
    /// `data/index.json?v=<version>`, only while the window keeps them.
    static func indexState(_ m: AppModel) -> [String: Any] {
        // A finished read that left nothing to serve is a failure, even when an older decoded index is still held.
        let state = m.indexBytes != nil ? "ready" : (m.indexError != nil && !m.indexLoading) ? "failed" : "reading"
        return [
            "state": state,
            "version": (m.indexBytes != nil ? m.indexVersion : nil) ?? NSNull(),
            "error": m.indexError ?? NSNull(),
            "items": m.index?.entries.count ?? NSNull(),
            "itemsText": m.index.map { $0.entries.count.formatted() } ?? NSNull(),
            "readAt": m.indexAt.map { absoluteTime($0) } ?? NSNull(),
            // Every read is announced, so the page can see a re-read whose version did not move.
            "readAtMs": m.indexAt.map { ms($0) } ?? NSNull(),
            "loading": m.indexLoading,
        ]
    }

    static func meta(_ m: AppModel) -> [String: Any] {
        let r = m.record
        var reading: [String: Any]
        let now = Date()
        switch m.reading {
        case .loading: reading = ["state": "loading"]
        case .fresh(let at): reading = ["state": "fresh", "ago": ageText(now.timeIntervalSince(at)), "abs": absoluteTime(at)]
        case .stale(let at, let why): reading = ["state": "stale", "ago": ageText(now.timeIntervalSince(at)), "abs": absoluteTime(at), "why": why]
        case .failed(let why): reading = ["state": "failed", "why": why]
        case .unavailable(let why): reading = ["state": "unavailable", "why": why]
        }
        var verify: Any = NSNull()
        if let o = r?.outcomes, !o.isEmpty {
            let pass = o.filter { $0.verdict == "pass" }.count
            let failing = o.filter { $0.verdict == "fail" }.count
            // A row that cannot be measured yet is not a fault.
            verify = ["pass": pass, "total": o.count, "text": failing == 0 ? "nothing broken" : "\(plural(failing, "check")) failing",
                      "sev": failing == 0 ? "ok" : "bad"]
        }
        let attention: [[String: Any]] = r.map { rec in
            Pane.allCases.compactMap { p in rec.attention(p).map { ["pane": p.rawValue, "sev": sevWord($0), "phrase": rec.attentionPhrase(p)] } }
        } ?? []
        let last = m.globalSearch.query.isEmpty ? (m.defaults.string(forKey: AppModel.savedQueryKey) ?? "") : m.globalSearch.query
        return [
            "appVersion": AppFacts.version(m.record),
            "hasRecord": r != nil,
            "reading": reading,
            "verifying": m.verifying,
            "verifyError": m.verifyError ?? NSNull(),
            "verify": verify,
            "attention": attention,
            // The menu's red rows, each with the pane that explains it.
            "broken": (r?.system ?? []).filter { $0.sev == .bad }.map { ["title": $0.title, "detail": $0.detail, "dive": diveDict($0.dive)] as [String: Any] },
            "lastSearch": last,
            "panes": Pane.allCases.map { ["id": $0.rawValue, "title": $0.title,
                                          "key": Pane.work.firstIndex(of: $0).map { "⌘\($0 + 1)" } ?? NSNull()] as [String: Any] },
            "ported": WebPanes.ported.map(\.rawValue).sorted(),
        ]
    }

    static func copy() -> [String: Any] {
        var panes: [String: Any] = [:]
        for p in Pane.allCases {
            let a = Copy.about(p)
            panes[p.rawValue] = ["title": p.title, "line": a.line, "more": a.more.map { $0 as Any } ?? NSNull(),
                                 "terms": Glossary.terms(p).map { [$0.0, $0.1] }]
        }
        return ["panes": panes]
    }

    /// The window's look: size, appearance and the scheme it resolves to now, the
    /// look and its palette for each scheme (null means the look's first), the
    /// Dock switch and the Settings tab. Read from the model's own defaults.
    static func prefs(_ m: AppModel) -> [String: Any] {
        let d = m.defaults
        let dark = NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        let theme = Looks.theme(d)
        return ["scale": UIScale(rawValue: d.string(forKey: "ui.scale") ?? "")?.rawValue ?? UIScale.standard.rawValue,
                "shuffle": d.bool(forKey: Looks.shuffleKey),
                "appearance": d.string(forKey: "ui.appearance") ?? "system",
                "scheme": dark ? "dark" : "light",
                "theme": theme,
                "palettes": ["dark": d.string(forKey: Looks.paletteKey(theme, "dark")).map { $0 as Any } ?? NSNull(),
                             "light": d.string(forKey: Looks.paletteKey(theme, "light")).map { $0 as Any } ?? NSNull()] as [String: Any],
                "dock": DockPresence.showsInSwitcher(in: d),
                "settingsTab": d.string(forKey: "ui.settingsTab") ?? "controls"]
    }

    static func sevWord(_ s: Sev) -> String {
        switch s { case .ok: "ok"; case .wait: "wait"; case .warn: "warn"; case .bad: "bad"; case .none: "none" }
    }

    // MARK: Flow

    /// The seven days the cycle track shows, ending today.
    static func flowWindow(_ r: Record) -> ClosedRange<Date> {
        let start = Calendar.current.startOfDay(for: r.now).addingTimeInterval(-6 * 86400)
        return start...Calendar.current.startOfDay(for: r.now).addingTimeInterval(86400)
    }

    static func flow(_ r: Record) -> [String: Any] {
        let win = flowWindow(r)
        let cal = Calendar.current
        let day = DateFormatter(); day.dateFormat = "EEE dd"
        let days: [[String: Any]] = (0..<7).map { i in
            let ds = win.lowerBound.addingTimeInterval(Double(i) * 86400)
            return ["t": ms(ds), "label": day.string(from: ds).uppercased(), "today": cal.isDate(ds, inSameDayAs: r.now)]
        }
        let marks = r.cycles.filter { win.contains($0.at) }
        let latest = r.cycles.last.map { c -> [String: Any] in
            let f = DateFormatter(); f.dateFormat = "HH:mm"
            return ["text": "\(kindWord(c)) \(f.string(from: c.at))", "produced": c.produced]
        }
        return [
            "since": r.sinceSentence,
            "first": r.since.first,
            "caption": r.flowCaption,
            "window": ["from": ms(win.lowerBound), "to": ms(win.upperBound)],
            "now": ms(r.now),
            "days": days,
            "cycles": marks.map { cycle($0) },
            "stages": stages(r, range: nil),
            // More than a small window shows; the page draws as many as fit.
            "chain": r.findings.prefix(40).map { chainRow(r, $0) },
            "chainTotal": r.findings.count,
            "latest": latest ?? NSNull(),
            // The stamp and the caption count the same cycles.
            "stamp": ["n": r.weekCycles.count, "days": 7],
            "filedMix": r.filedByStatus.map { ["status": $0.status, "count": $0.count] },
            "filedLine": r.filedStatusLine,
            "filedTotal": r.filed.count,
        ]
    }

    static func kindWord(_ c: CycleMark) -> String {
        c.kind == "reader" ? "reader run" : (c.produced ? "cycle" : "idle cycle")
    }

    static func cycle(_ c: CycleMark) -> [String: Any] {
        let f = DateFormatter(); f.dateFormat = "EEE d MMM HH:mm"
        let h = DateFormatter(); h.dateFormat = "EEE HH:mm"
        let s = DateFormatter(); s.dateFormat = "HH:mm"
        let what = c.kind == "reader" ? "reader run" : c.kind == "consolidation" ? "idle cycle" : (c.produced ? "cycle, produced" : "cycle, idle")
        let lines: [[String]] = c.lines.map { l in
            guard let cut = l.range(of: "  ") else { return ["", l] }
            return [String(l[..<cut.lowerBound]), String(l[cut.upperBound...]).trimmingCharacters(in: .whitespaces)]
        }
        let title = c.kind == "reader" ? "reader run" : c.kind == "consolidation" ? "idle cycle" : "dream cycle"
        return ["id": c.id, "t": ms(c.at), "kind": c.kind, "produced": c.produced, "depth": c.depth,
                "stamp": s.string(from: c.at), "title": "\(title) · \(f.string(from: c.at))",
                "hover": "\(h.string(from: c.at)) · \(what) · \(c.lines.first ?? "")",
                "lines": lines, "dive": c.dive.map(diveDict) ?? NSNull()]
    }

    /// The seven stage cards for a range, or for the last seven days when there is none.
    /// Five stages re-count over the range; Signals and Effect are snapshots.
    static func stages(_ r: Record, range: ClosedRange<Date>?) -> [[String: Any]] {
        let inRange: (Date) -> Bool = { d in range.map { $0.contains(d) } ?? (d >= r.now.addingTimeInterval(-7 * 86400)) }
        let cycles = r.cycles.filter { $0.kind == "cycle" && inRange($0.at) }
        let extracted = r.flowSum(\.patterns, in: inRange)
        let linked = r.flowSum(\.associations, in: inRange)
        let runsIn = r.runs.filter { parseDate($0.at).map(inRange) ?? false }
        let findingsIn = r.findings.filter { f in runsIn.contains { $0.week == f.week } }
        let filedIn = runsIn.flatMap(\.items).count
        let landedIn = r.armed.filter { parseDate($0.ts).map(inRange) ?? false }
        func age(_ a: TimeInterval?, _ tip: String) -> [String: Any] {
            guard let a else { return [:] }
            return ["age": ageText(a), "ageTip": "\(tip.prefix(1).uppercased())\(tip.dropFirst()) \(absoluteTime(age: a, now: r.now))"]
        }
        func stage(_ key: String, _ name: String, _ n: Int, _ noun: String, _ ranged: Bool, _ a: [String: Any],
                   _ lines: [String], _ d: Dive) -> [String: Any] {
            ["key": key, "name": name, "n": n, "noun": noun, "ranged": ranged, "lines": lines, "dive": diveDict(d)]
                .merging(a) { x, _ in x }
        }
        return [
            stage("signals", "Signals", r.sources.count, "sources", false,
                  age(r.sources.compactMap(\.writtenAge).min(), "newest write"),
                  ["\(r.eventsTotal.formatted()) events, 28-day window", "\(r.count(.fresh)) fresh · \(r.count(.stale)) stale · \(r.dead.count) dead", "not ranged: a window, not a time series"],
                  Dive(pane: .ledger)),
            stage("patterns", "Patterns", extracted, "extracted", true,
                  age(r.lastProductive.map { r.now.timeIntervalSince($0) }, "last productive cycle"),
                  ["\(r.patternTotal) in the store", "\(r.patterns.filter { $0.trend == "worsening" }.count) worsening this week", "from \(plural(cycles.count, "cycle")) in range"],
                  Dive(pane: .patterns)),
            stage("associations", "Associations", linked, "found", true,
                  age(r.lastProductive.map { r.now.timeIntervalSince($0) }, "last productive cycle"),
                  ["\(r.associations.count) live links", "\(r.patterns.filter { $0.links.isEmpty }.count) drawn patterns unlinked"],
                  Dive(pane: .patterns)),
            stage("findings", "Findings", findingsIn.count, "named", true,
                  age(r.reconAt.map { r.now.timeIntervalSince($0) }, "latest daily recon"),
                  ["\(r.reconClusters.count) clusters in the latest recon", "\(r.noiseNamed) named as noise", "\(plural(runsIn.count, "weekly run")) in range"],
                  Dive(pane: .reader)),
            stage("filed", "Filed", filedIn, "on a page", true,
                  age(parseDate(r.runs.first?.at).map { r.now.timeIntervalSince($0) }, "latest weekly run"),
                  ["items the weekly run put on a page for you", "\(r.filed.count) filed as proposals from your answers" + (r.filed.isEmpty ? "" : ": " + r.filedStatusLine), "\(r.awaitingItems) still waiting on you"],
                  Dive(pane: .reader)),
            stage("landed", "Landed", landedIn.count, "hooks on", true,
                  age(r.armed.compactMap { parseDate($0.ts) }.max().map { r.now.timeIntervalSince($0) }, "latest hook switched on"),
                  ["hooks your answers switched on", "\(r.interventions.live) live nudges overall"],
                  Dive(pane: .landing)),
            stage("effect", "Effect", r.fixes.dropped, "of \(r.fixes.judged) fixes", false,
                  // One number alone reads as success; the verdict beside it says whether it is.
                  ["state": r.fixBrief],
                  [r.fixVerdict.word, r.fixVerdict.detail, r.recordingShort],
                  Dive(pane: .landing)),
        ]
    }

    // MARK: Patterns

    static let trendOrder = ["new", "worsening", "reinforced", "easing", "steady", "quiet"]

    /// The drawn patterns with every association as a whole group, and the
    /// pane's fact counts. Counts that follow the owner's filters are the
    /// page's (select.js), checked against `AppModel.patternRows`.
    static func patterns(_ r: Record) -> [String: Any] {
        let day = DateFormatter(); day.dateFormat = "d MMM yyyy"
        let nodes: [[String: Any]] = r.patterns.map { p in
            ["id": p.id, "text": p.text, "category": p.category, "valence": p.valence,
             "strength": p.strength, "confidence": p.confidence, "rank": p.rank, "occurrences": p.occurrences,
             "last7": p.last7, "prior7": p.prior7, "trend": p.trend, "links": p.links, "projects": p.projects,
             "lastSeen": p.lastSeen.map { ageText(r.now.timeIntervalSince($0)) } ?? NSNull(),
             "firstSeen": p.firstSeen.map { day.string(from: $0) } ?? NSNull()]
        }
        let drawn = Set(r.patterns.map(\.id))
        let assocs: [[String: Any]] = r.associations.map { a in
            ["id": a.id, "members": a.allMembers.filter { drawn.contains($0) }, "size": a.allMembers.count,
             "hypothesis": a.hypothesis, "confidence": a.confidence, "promoted": a.promoted ?? false, "rule": a.rule ?? NSNull()]
        }
        let reinforced = r.patterns.filter { $0.trend == "reinforced" }.max { ($0.last7 - $0.prior7) < ($1.last7 - $1.prior7) }
        return [
            "total": r.patternTotal,
            "drawn": r.patterns.count,
            "status": "The \(r.patterns.count) strongest of \(r.patternTotal) patterns, linked by \(r.associations.count) associations.",
            "categories": r.patternsByCategory.keys.sorted(),
            "trends": trendOrder,
            "nodes": nodes,
            "associations": assocs,
            "highlights": [
                "strongest": r.patterns.first.map { ["id": $0.id, "text": "strongest: rank 1, \(String(format: "%.2f", $0.strength))"] } ?? NSNull(),
                "reinforced": reinforced.map { ["id": $0.id, "text": "most reinforced: +\($0.last7 - $0.prior7) this week"] } ?? NSNull(),
                "worsening": r.patterns.filter { $0.trend == "worsening" }.count,
                "unlinked": r.patterns.filter { $0.links.isEmpty }.count,
            ] as [String: Any],
        ]
    }

    // MARK: Ledger

    /// Every source and every retired one, each with the words its row and
    /// detail show, and the pane's fact counts. Which rows a filter keeps and
    /// each chip's count are the page's (select.js), checked against
    /// `AppModel.ledgerRows`.
    static func ledger(_ r: Record) -> [String: Any] {
        let maxAge = max(1, r.sources.compactMap(\.writtenAge).max() ?? 1)
        func when(_ word: String, _ age: TimeInterval?) -> Any {
            age.map { "\(word) \(absoluteTime(age: $0, now: r.now))" } ?? NSNull()
        }
        func source(_ s: Source) -> [String: Any] {
            // An age past twice its cadence reads "as of", in amber only when the row's own verdict agrees (`AgeText`).
            let asOf = s.cadence.map { (s.writtenAge ?? 0) > 2 * $0 } ?? false
            let warn = s.health == .stale || s.health == .dead
            return [
                "id": s.id, "health": s.health.rawValue, "reason": s.reason, "consumer": s.consumer,
                "kind": s.isLane && s.isDomain ? "lane and domain" : s.isLane ? "lane" : "domain",
                "isLane": s.isLane, "isDomain": s.isDomain, "dim": s.dim || s.health == .retired,
                // Seconds since the last write: the row order's second key, as `ledgerRows` sorts.
                "age": s.writtenAge ?? NSNull(),
                "written": s.writtenAge.map { (asOf ? "as of " : "") + ageText($0) } ?? NSNull(),
                "writtenTip": when("Written", s.writtenAge), "writtenAmber": asOf && warn,
                "read": s.readAge.map { ageText($0) } ?? NSNull(), "readTip": when("Read", s.readAge),
                // Log scale, so a minute and a month both show; the longest write sets the full width.
                "bar": s.writtenAge.map { (log1p($0) / log1p(maxAge) * 1000).rounded() / 1000 } ?? 0,
                "events": s.events ?? NSNull(), "eventsText": s.events.map { $0.formatted() } ?? NSNull(),
                "cadence": s.cadence.map { "\(Int($0 / 3600))h, stale past \(Int($0 / 1800))h" } ?? "none recorded (a reader domain)",
                "writtenLine": "\(s.writtenAge.map { ageText($0) + " ago" } ?? "no write recorded"), read \(s.readAge.map { ageText($0) + " ago" } ?? "no read recorded")",
                "fix": s.fix ?? NSNull(), "path": s.path.flatMap { $0.isEmpty ? nil : $0 } ?? NSNull(),
            ]
        }
        let busiest = r.sources.filter { $0.events != nil }.max { ($0.events ?? 0) < ($1.events ?? 0) }
        let oldest = r.sources.filter { $0.writtenAge != nil }.max { ($0.writtenAge ?? 0) < ($1.writtenAge ?? 0) }
        return [
            "sources": r.sources.map(source),
            "retired": r.retired.map(source),
            "healths": Health.allCases.map(\.rawValue),
            "counts": ["dead": r.dead.count, "stale": r.count(.stale), "idle": r.count(.idle), "retired": r.retired.count],
            "busiest": busiest.map { ["id": $0.id, "text": "busiest: \($0.id), \(($0.events ?? 0).formatted()) events"] } ?? NSNull(),
            "oldest": oldest.map { ["id": $0.id, "text": "oldest write: \($0.id), \(ageText($0.writtenAge))"] } ?? NSNull(),
            "retiredNote": r.retired.isEmpty ? NSNull() : "\(plural(r.retired.count, "retired source")) collapsed: \(r.retired.map(\.id).joined(separator: ", "))",
        ]
    }

    // MARK: Reader

    /// Every weekly run and every named finding, with the words each card and
    /// its open detail show. Which cards a filter keeps and each chip's count
    /// are the page's (select.js), checked against `AppModel.readerCards`.
    static func reader(_ r: Record) -> [String: Any] {
        let f = DateFormatter(); f.dateFormat = "EEE d MMM HH:mm"
        let runs: [[String: Any]] = r.runs.map { run in
            let named = run.named.items
            let noise = named.filter { $0.kind == "noise" }
            return [
                "week": run.week,
                "chip": "\(run.week) · \(parseDate(run.at).map { f.string(from: $0) } ?? "no date") · \(plural(run.items.count, "item"))",
                "short": "\(run.week) · \(plural(run.items.count, "item"))",
                "when": parseDate(run.at).map { f.string(from: $0) } ?? "no date",
                "forwarded": run.forwarded.count,
                "named": named.filter { $0.kind != "noise" }.count,
                "noise": noise.map { ["title": $0.title, "why": $0.why] },
                "awaiting": r.findings.filter { $0.week == run.week && $0.awaiting }.count,
                "pageURL": run.page_url ?? NSNull(),
                "note": run.named.process_note.flatMap { $0.isEmpty ? nil : $0 } ?? NSNull(),
                "clusters": named.map(\.cluster),
            ]
        }
        let slugs = Set(r.effects.map(\.slug))
        let findings: [[String: Any]] = r.findings.map { fd in
            let evidence: [[String: Any]] = fd.evidenceIds.map { id in
                let ev = r.evidence[id]
                let domain = ev?.domain ?? String(id.split(separator: ":").first ?? "")
                let age = parseDate(ev?.ts).map { r.now.timeIntervalSince($0) }
                return ["id": id, "domain": domain, "text": ev?.text ?? NSNull(),
                        "meta": "\(ev?.provenance ?? "?") · \(ageText(age)) ago\(ev?.project.map { " · \($0)" } ?? "")"]
            }
            var landing: Any = NSNull()
            if fd.awaiting { landing = ["word": "waiting on you", "tone": "wait"] }
            else if let o = fd.outcome { landing = ["word": landingWord(o, status: fd.proposalStatus), "tone": sevWord(landingSev(o, status: fd.proposalStatus))] }
            return [
                "id": fd.id, "cluster": fd.cluster, "week": fd.week, "kind": fd.kind, "title": fd.title, "why": fd.why,
                "key": fd.key ?? NSNull(), "keyText": fd.key.map(keyText) ?? NSNull(), "domains": fd.joinedDomains, "evidence": evidence,
                "joinLine": fd.key.map { "linked by \(keyText($0)) across \(fd.joinedDomains.joined(separator: ", "))" } ?? NSNull(),
                "change": (fd.target != nil && fd.change != nil) ? "\(fd.target!): \(fd.change!)" : NSNull(),
                "awaiting": fd.awaiting, "pageURL": fd.awaiting ? (fd.pageURL?.absoluteString ?? NSNull()) : NSNull(),
                "landing": landing, "effect": fd.key.map { slugs.contains($0) } ?? false,
            ]
        }
        let recon: Any = r.reconAt.map { at in
            "latest daily recon \(ageText(r.now.timeIntervalSince(at))) ago: \(plural(r.reconClusters.count, "cluster")) from \(r.evidenceCount.formatted()) evidence rows"
        } ?? NSNull()
        return [
            "runs": runs,
            "latest": r.runs.first?.week ?? NSNull(),
            "recon": recon,
            "findings": findings,
            "kindWords": Dictionary(r.findings.map { ($0.kind, findingKind($0.kind)) }, uniquingKeysWith: { a, _ in a }),
            "clusters": r.reconClusters.map { c in
                ["id": c.id, "kind": c.kind, "summary": c.summary,
                 "meta": "\(c.kind) · \(plural(c.evidence.count, "evidence row")) · \(c.domains.joined(separator: ", ")) · score \(String(format: "%.1f", c.score))"]
            },
        ]
    }

    // MARK: Landing

    /// Where every finding went and what moved on its slug. Which effects a
    /// filter keeps, their order and each chip's count are the page's
    /// (select.js), checked against `AppModel.landingEffects`.
    static func landing(_ r: Record) -> [String: Any] {
        let i = r.interventions
        let awaiting = r.findings.filter(\.awaiting).count
        let effects: [[String: Any]] = r.effects.map { e in
            var groups = [e.delta > 0 ? "worsening" : (e.delta < 0 ? "easing" : "flat"), e.landing == nil ? "unattributed" : "credited"]
            if e.gateCandidate { groups.append("gate candidate") }
            let f = r.findings.first { $0.key == e.slug }
            let age = e.last.map { r.now.timeIntervalSince($0) }
            return [
                "slug": e.slug, "name": mistakeName(e.slug), "total": e.total, "last7": e.last7, "prior7": e.prior7, "delta": e.delta,
                "move": "\(e.delta > 0 ? "+" : "")\(e.delta)",
                "last": age.map { ageText($0) } ?? NSNull(), "lastTip": age.map { "Last event \(absoluteTime(age: $0, now: r.now))" } ?? NSNull(),
                "credit": e.landing ?? e.recentLanding ?? "no fix behind it", "credited": e.landing != nil,
                "gate": e.gateCandidate, "groups": groups,
                "summary": "Recorded \(plural(e.total, "time")) in all, \(e.prior7) the week before and \(e.last7) this week.",
                "named": f.map { "The reader named it: \($0.title) (\($0.week))." } ?? NSNull(),
                "chain": f.map { chainRow(r, $0) } ?? NSNull(),
            ]
        }
        return [
            "effect": ["word": r.fixVerdict.word, "sev": sevWord(r.fixVerdict.sev),
                       "fixed": [r.fixes.dropped, r.fixes.judged], "unfixed": [r.unfixed.dropped, r.unfixed.judged]] as [String: Any],
            "weeks": r.atoneWeeks.map { ["week": $0.week, "count": $0.count] as [String: Any] },
            "interventions": "\(i.live) live nudges · \(plural(i.candidate, "hint")) waiting for approval · \(i.shadow) only counted · \(i.fired_7d) matched in the last 7 days",
            "armed": r.armed.count,
            "filed": r.filed.count,
            "filedLine": r.filed.isEmpty ? NSNull() : "Filed proposals now: \(r.filedStatusLine)",
            "awaiting": awaiting,
            "awaitingURL": awaiting > 0 ? (r.awaitingPages.first?.url?.absoluteString ?? NSNull()) : NSNull(),
            "gates": r.effects.filter(\.gateCandidate).count,
            "groups": ["worsening", "easing", "flat", "credited", "unattributed", "gate candidate"],
            "chain": r.findings.map { chainRow(r, $0) },
            "effects": effects,
        ]
    }

    /// "Fri 10:00 to Sat 12:00": how the header names a picked range.
    static func rangeText(_ rg: ClosedRange<Date>) -> String {
        let f = DateFormatter(); f.dateFormat = "EEE HH:mm"
        return "\(f.string(from: rg.lowerBound)) to \(f.string(from: rg.upperBound))"
    }

    /// What joined a finding's evidence, for a person: a mistake in words, a path as it is, a session without its 36 characters.
    static func keyText(_ key: String) -> String {
        if UUID(uuidString: key) != nil { return "one session" }
        if key.hasPrefix("hook:") { return "the \(mistakeName(String(key.dropFirst(5)), mid: true)) check" }
        return key.contains("/") || key.contains(".") ? key : mistakeName(key, mid: true)
    }

    /// "answered 16 Dec": when the owner ruled on a finding.
    static func answeredText(_ r: Record, _ f: Finding) -> String {
        guard let at = r.runs.first(where: { $0.week == f.week })?.landed.first(where: { $0.cluster == f.cluster }).flatMap({ parseDate($0.ts) }) else { return "answered on the page" }
        let d = DateFormatter(); d.dateFormat = "d MMM"
        return "answered \(d.string(from: at))"
    }

    /// One row of the landing chain: the finding, where it landed, what moved.
    /// Each cell carries its state and where it leads, as `ChainRow` decides today.
    static func chainRow(_ r: Record, _ f: Finding) -> [String: Any] {
        let finding: [String: Any] = ["text": f.title, "sub": "\(findingKind(f.kind)) · \(f.week)", "kind": f.kind,
                                      "dest": ["dive": diveDict(Dive(pane: .reader, scope: .cluster(f.cluster)))]]
        var landing: [String: Any]
        if let o = f.outcome {
            landing = ["state": "answered", "text": landingWord(o, status: f.proposalStatus),
                       "sub": answeredText(r, f), "tone": sevWord(landingSev(o, status: f.proposalStatus)),
                       "dest": ["dive": diveDict(Dive(pane: .landing))]]
        } else if f.awaiting, let url = f.pageURL {
            landing = ["state": "awaiting", "text": "waiting on you", "sub": "opens the page",
                       "tone": "wait", "dest": ["url": url.absoluteString]]
        } else {
            landing = ["state": f.pageSlug == nil ? "never-paged" : "page-closed", "text": "not landed",
                       "sub": f.pageSlug == nil ? "not put on a page" : "page closed", "tone": "none",
                       "dest": ["dive": diveDict(Dive(pane: .reader, scope: .cluster(f.cluster)))]]
        }
        var effect: [String: Any]
        if let e = r.effects.first(where: { $0.slug == f.key }) {
            let credit = e.landing != nil ? "after a fix" : e.recentLanding != nil ? "fix is new" : "no fix yet"
            effect = ["state": "measured", "delta": e.delta, "text": "\(e.delta > 0 ? "+" : "")\(e.delta) this week",
                      "sub": "\(e.prior7) then \(e.last7), \(credit)",
                      "tone": e.landing == nil ? "none" : (e.delta < 0 ? "ok" : "warn"),
                      "dest": ["dive": diveDict(Dive(pane: .landing, scope: .slug(e.slug)))]]
        } else {
            effect = ["state": "none", "text": "nothing to count", "sub": f.key.map { "about \(keyText($0))" } ?? "",
                      "tone": "none", "dest": NSNull()]
        }
        return ["id": f.id, "finding": finding, "landing": landing, "effect": effect]
    }

    // MARK: dives as JSON

    static func diveDict(_ d: Dive) -> [String: Any] {
        let scope: [String: Any]
        switch d.scope {
        case .none: scope = ["kind": "none"]
        case .source(let v): scope = ["kind": "source", "value": v]
        case .sourceState(let h): scope = ["kind": "sourceState", "value": h.rawValue]
        case .pattern(let v): scope = ["kind": "pattern", "value": v]
        case .run(let v): scope = ["kind": "run", "value": v]
        case .cluster(let v): scope = ["kind": "cluster", "value": v]
        case .slug(let v): scope = ["kind": "slug", "value": v]
        case .landingGroup(let v): scope = ["kind": "landingGroup", "value": v]
        case .item(let v): scope = ["kind": "item", "value": v]
        }
        return ["pane": d.pane.rawValue, "scope": scope]
    }

    /// A dive the page sent back, checked: a known pane, a known scope kind, a short value.
    static func dive(from any: Any?) -> Dive? {
        guard let o = any as? [String: Any], let p = (o["pane"] as? String).flatMap(Pane.init(rawValue:)) else { return nil }
        let s = o["scope"] as? [String: Any] ?? ["kind": "none"]
        let kind = s["kind"] as? String ?? "none"
        let v = s["value"] as? String ?? ""
        guard v.count <= 200 else { return nil }
        let scope: Scope?
        switch kind {
        case "none": scope = Scope.none
        case "source": scope = .source(v)
        case "sourceState": scope = Health(rawValue: v).map { .sourceState($0) }
        case "pattern": scope = .pattern(v)
        case "run": scope = .run(v)
        case "cluster": scope = .cluster(v)
        case "slug": scope = .slug(v)
        case "landingGroup": scope = .landingGroup(v)
        case "item": scope = .item(v)
        default: scope = nil
        }
        return scope.map { Dive(pane: p, scope: $0) }
    }

    static func ms(_ d: Date) -> Double { (d.timeIntervalSince1970 * 1000).rounded() }
}

/// The looks the page can wear and their palettes, by scheme. Only built looks
/// are listed: the page names the coming ones, and the bridge refuses them.
/// The first palette of a scheme is the default. Design: SPEC.md §3.4.
enum Looks {
    static let themeKey = "ui.theme"
    static let defaultTheme = "librarium"
    /// On: another look each time the dashboard opens.
    static let shuffleKey = "ui.theme.shuffle"
    static func another(than id: String) -> String { built.keys.filter { $0 != id }.randomElement() ?? id }
    static let built: [String: [String: [String]]] = [
        "librarium": ["dark": ["night"], "light": ["day"]],
        "star-atlas": ["dark": ["night"], "light": ["dawn"]],
        "survey": ["dark": ["night-survey"], "light": ["printed-sheet"]],
        "culture": ["dark": ["dark-field"], "light": ["bright-field"]],
    ]

    static func paletteKey(_ theme: String, _ scheme: String) -> String { "ui.palette.\(theme).\(scheme)" }

    /// The stored look, or the default when none is stored or it is not built.
    static func theme(_ d: UserDefaults) -> String {
        d.string(forKey: themeKey).flatMap { built[$0] != nil ? $0 : nil } ?? defaultTheme
    }

    /// Every `ui.palette.<theme>.<scheme>` key and the palettes it may hold.
    static var paletteValues: [String: Set<String>] {
        var out: [String: Set<String>] = [:]
        for (t, schemes) in built { for (s, ids) in schemes { out[paletteKey(t, s)] = Set(ids) } }
        return out
    }
}

// MARK: - Shared with the native panes

extension Record {
    /// A dot beside a place only when something there is not green.
    func attention(_ p: Pane) -> Sev? {
        if !brokenRows(p).isEmpty { return .bad }
        switch p {
        case .ledger: return !dead.isEmpty ? .bad : count(.stale) > 0 ? .warn : nil
        case .reader: return awaitingItems > 0 ? .wait : nil
        case .landing: return effects.contains { $0.gateCandidate } ? .wait : nil
        case .changes: return since.unseen.isEmpty ? nil : .wait
        default: return nil
        }
    }

    /// Broken things this pane explains: the same rows the menu lists in red,
    /// so a click there and the sidebar here point at one place.
    func brokenRows(_ p: Pane) -> [Row] {
        system.filter { $0.sev == .bad && $0.dive.pane == p && !$0.id.hasPrefix("src-") }
    }

    /// What a sidebar dot counts, in words.
    func attentionPhrase(_ p: Pane) -> String {
        let broken = brokenRows(p)
        if !broken.isEmpty { return broken.map(\.title).joined(separator: ", ") }
        switch p {
        case .ledger: return !dead.isEmpty ? plural(dead.count, "dead source") : "\(plural(count(.stale), "stale source"))"
        case .reader: return "\(plural(awaitingItems, "item")) waiting on you"
        case .landing: return plural(effects.filter(\.gateCandidate).count, "gate candidate")
        case .changes: return plural(since.unseen.count, "unseen change")
        default: return ""
        }
    }

    /// "Since you last looked 3h ago: a new reader run, 2 effects moved."
    var sinceSentence: String {
        let s = since
        if s.first { return "" }
        var parts: [String] = []
        if s.newRun { parts.append("a new reader run") }
        if s.newClusters > 0 { parts.append(plural(s.newClusters, "new cluster")) }
        if s.newLanded > 0 { parts.append("\(s.newLanded) landed") }
        if s.movedEffects > 0 { parts.append(plural(s.movedEffects, "effect") + " moved") }
        if s.changes.contains(where: { $0.kind == "hint" }) { parts.append("a hint went live") }
        if s.changes.contains(where: { $0.kind == "job" }) { parts.append("a job failed") }
        if s.changes.contains(where: { $0.kind == "proposal" }) { parts.append("a proposal moved") }
        return "Since you last looked \(ageText(s.ago)) ago: " + (parts.isEmpty ? "nothing moved." : parts.joined(separator: ", ") + ".")
    }

    /// Full cycles in the seven days before now: what the caption and the Flow stamp count.
    var weekCycles: [CycleMark] { cycles.filter { $0.kind == "cycle" && $0.at >= now.addingTimeInterval(-7 * 86400) } }

    /// The line under the cycle track. The marks are each look's legend's to name.
    var flowCaption: String {
        let week = weekCycles
        let prod = week.filter(\.produced).count
        let idle = idleNow ? " · the latest cycle, \(ageText(lastCycle.map { now.timeIntervalSince($0) })) ago, was idle" : ""
        return "\(plural(week.count, "full cycle")) in 7 days, \(prod) productive\(idle)"
    }
}
