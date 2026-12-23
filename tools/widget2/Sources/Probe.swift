import AppKit
import SwiftUI

/// Headless renders and handler drives, so every surface can be read as a
/// PNG and every announced gesture can be exercised without a click.
///
///   i-dream-bar --probe <out-dir> [--appearance light|dark]
///               [--fixture <status.json> <reader.json>] [--verify <verify.json>] [--demo-states]
///
/// Writes status-item, dropdown and one PNG per dashboard pane, plus
/// `drive.txt`: every dropdown row's dive and every Work pane's key map,
/// each line PASS or FAIL. Exit status is the number of FAIL lines.
enum Probe {
    static func run(args: [String]) -> Int32 {
        let out = URL(fileURLWithPath: args[0])
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        let dark = !(args.firstIndex(of: "--appearance").map { args[safe: $0 + 1] == "light" } ?? false)
        let tag = dark ? "dark" : "light"
        var fixture: (status: URL, reader: URL)?
        if let i = args.firstIndex(of: "--fixture"), let a = args[safe: i + 1], let b = args[safe: i + 2] {
            fixture = (URL(fileURLWithPath: a), URL(fileURLWithPath: b))
        }
        let demo = args.contains("--demo-states")
        let indexFile = args.firstIndex(of: "--index").flatMap { args[safe: $0 + 1] }.map { URL(fileURLWithPath: $0) }
        let verify = args.firstIndex(of: "--verify").flatMap { args[safe: $0 + 1] }
            .flatMap { AppModel.fetchVerify(file: URL(fileURLWithPath: $0)) }

        _ = NSApplication.shared
        NSApp.setActivationPolicy(.accessory)
        let appearance = NSAppearance(named: dark ? .darkAqua : .aqua)!
        NSApp.appearance = appearance

        let suite = UserDefaults(suiteName: "dev.i-dream.bar.probe")!
        suite.removeObject(forKey: AppModel.lookKey)
        suite.removeObject(forKey: AppModel.historyKey)

        guard case .ok(let status, let reader, let at) = AppModel.fetch(fixture: fixture) else {
            if case .fail(let why) = AppModel.fetch(fixture: fixture) { FileHandle.standardError.write(Data("probe: \(why)\n".utf8)) }
            return 1
        }
        let now = Date()
        func model(_ s: StatusDoc, _ r: ReaderDoc) -> AppModel {
            let m = AppModel()
            m.defaults = suite
            m.openLogEnabled = false
            m.openURL = { _ in }
            m.record = RecordBuilder.build(status: s, reader: r, now: now, fetchedAt: at, lastLook: m.lastLook, verify: verify)
            m.recordChanges(m.record?.since.changes ?? [])
            m.reading = .fresh(at)
            return m
        }

        if args.contains("--menu-perf") { menuPerf(model(status, reader), { model(status, reader).record }, appearance); return 0 }

        var log: [String] = []
        let m = model(status, reader)
        log.append("record checks: " + (m.record!.checks.isEmpty ? "PASS none failed" : "FAIL " + m.record!.checks.joined(separator: "; ")))

        // The default popover height: You must be on screen without scrolling,
        // first look and the state after changes alike. A local vision reader
        // (OCR) finds it on the picture; skipped where lm is absent.
        func youOnScreen(_ name: String, _ mdl: AppModel) {
            let file = out.appendingPathComponent("dropdown-\(name)-540-\(tag).png")
            render(DropdownView(model: mdl, height: DropdownView.height, heightOverride: DropdownView.height), appearance, file)
            let lm = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".local/bin/lm").path
            guard FileManager.default.isExecutableFile(atPath: lm) else { log.append("NOTE dropdown 540 \(name): lm not installed, You not read"); return }
            let res = Runner.run(lm, ["see", file.path, "--ocr"], timeout: 90)
            let text = String(decoding: res.out, as: UTF8.self).lowercased()
            // The headline says what waits, what is broken, or that nothing does.
            let seen = text.contains(mdl.headline(mdl.record!).title.lowercased().prefix(12))
            log.append(seen ? "PASS dropdown 540 \(name): the headline is on screen without scrolling"
                            : "FAIL dropdown 540 \(name): no headline in the first 540 pt (read: \(text.replacingOccurrences(of: "\n", with: " ").prefix(160)))")
        }

        // The Settings window, a picture a page, read from a saved report and never written.
        if let i = args.firstIndex(of: "--config"), i + 1 < args.count {
            let ms = model(status, reader)
            ms.settings.configFile = URL(fileURLWithPath: args[i + 1])
            ms.settings.load(sync: true)
            var wrote: [[String]] = []
            ms.settings.runCommand = { exe, a in wrote.append([exe] + a); return Runner.run("/usr/bin/true", [], timeout: 5) }
            for p in SettingsPage.allCases {
                render(SettingsView(model: ms, only: p) { _, _ in }.frame(width: 800, height: 640), appearance, out.appendingPathComponent("settings-\(p.rawValue)-\(tag).png"), width: 800)
            }
            render(SettingsView(model: ms, only: .look, query: "text size") { _, _ in }.frame(width: 800, height: 640), appearance, out.appendingPathComponent("settings-search-\(tag).png"), width: 800)
            // Every control the dashboard's page has is on a page of the window.
            let groups = (SettingsExport.build(ms.settings, jobs: ms.record?.jobs ?? [], dock: false, cli: nil)["groups"] as? [[String: Any]] ?? []).map(SettingGroup.init)
            let lost = groups.filter { g in !SettingsPage.allCases.contains { $0.groups.contains(g.id) } }.map(\.id)
            log.append(!groups.isEmpty && lost.isEmpty ? "PASS settings window: every group of controls has a page (\(groups.flatMap(\.rows).count) controls)" : "FAIL settings window: no page for \(lost)")
            func first(_ q: String) -> String { let v = SettingsView(model: ms, only: .runs, query: q) { _, _ in }; return v.matches(groups, nil).first?.id ?? "none" }
            let found = [first("text size"), first("theme dark"), first("log path"), first("modules")]
            log.append(found == ["size", "appearance", "places", "page-modules"] ? "PASS settings search: an exact name first, and by other words" : "FAIL settings search: \(found)")
            log.append(ReleaseNotes.bundled.first?.version == "This build" && ReleaseNotes.bundled.count > 3 ? "PASS about: the changelog reads as \(ReleaseNotes.bundled.count) versions" : "FAIL about: \(ReleaseNotes.bundled.map(\.version))")
            log.append(wrote.isEmpty ? "PASS settings window: drawing it writes nothing" : "FAIL settings window: it ran \(wrote)")
        }

        // Status item and dropdown, first look.
        renderStatusItem(m.record, m.reading, appearance, out.appendingPathComponent("status-item-\(tag).png"))
        render(DropdownView(model: m, height: DropdownView.height), appearance, out.appendingPathComponent("dropdown-\(tag).png"))
        youOnScreen("first", m)
        render(HoverCard(model: m), appearance, out.appendingPathComponent("hover-card-\(tag).png"), width: 290)
        panelChecks(model(status, reader), appearance, tag, out, &log)

        // The same dropdown while someone is changing i-dream (source newer than
        // the installed build): the first-look check reads this one too.
        var building = status
        building.build?.binary_behind_source = true
        building.build?.daemon_stale = false
        render(DropdownView(model: model(building, reader), height: DropdownView.height), appearance, out.appendingPathComponent("dropdown-inprogress-\(tag).png"))

        // Every job row opened: what it runs, how to run it by hand, its log.
        let mj = model(status, reader)
        mj.openJobs = Set(mj.record!.jobs.map(\.name))
        render(DropdownView(model: mj, height: DropdownView.height), appearance, out.appendingPathComponent("dropdown-jobs-\(tag).png"))
        // The menu height is capped, so the later jobs get a picture of their own.
        let ml = model(status, reader)
        ml.openJobs = Set(ml.record!.jobs.map(\.name).filter { !$0.hasSuffix("reader-daily") })
        render(DropdownView(model: ml, height: DropdownView.height), appearance, out.appendingPathComponent("dropdown-jobs-later-\(tag).png"))
        log.append(mj.record!.jobs.allSatisfy { $0.manual != nil }
                   ? "PASS jobs: every job has a by-hand command"
                   : "FAIL jobs: a job has no by-hand command")

        // The owner closes it; the next open compares against that look.
        m.markLooked()
        let m2 = model(status, reader)
        render(DropdownView(model: m2), appearance, out.appendingPathComponent("dropdown-relook-\(tag).png"))
        let noise = m2.record!.since.changes
        // Every pane's fixed line is one sentence a glance can take in.
        let wordy = Pane.allCases.compactMap { p -> String? in
            let line = Copy.about(p).line
            let sentences = line.split(separator: ".").filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }.count
            return line.count > Copy.maxLine || sentences > 1 ? "\(p.rawValue) (\(line.count) chars)" : nil
        }
        log.append(wordy.isEmpty ? "PASS copy: every pane line is one sentence of at most \(Copy.maxLine) characters"
                                 : "FAIL copy: too long for a glance: " + wordy.joined(separator: ", "))
        log.append(noise.isEmpty ? "PASS relook: nothing changed, no change reported" : "FAIL relook: nothing changed but it reports " + noise.map(\.text).joined(separator: "; "))
        log.append(m2.record!.since.first ? "FAIL since-last-look: second open still says first look" : "PASS since-last-look: second open compares (\(m2.record!.since.anything ? "something moved" : "nothing moved"))")

        // One change of each kind against a made-up older look: each must
        // become a row with a cause, the menu bar must count them, and each
        // row must open where it happened.
        let mc = model(status, reader)
        var rc = mc.record!
        let past = now.addingTimeInterval(-2 * 86400)
        if !rc.landed.isEmpty {
            rc.landed[0].ts = ISO8601DateFormatter().string(from: now.addingTimeInterval(-3600))
            rc.landed[0].proposal_status = "done"
        }
        if !rc.jobs.isEmpty { rc.jobs[0].lastFailed = true; rc.jobs[0].lastRun = now.addingTimeInterval(-1800) }
        let live = status.interventions.live_items ?? []
        let look = LastLook(at: past, clusterIds: Array(rc.reconClusters.map(\.id).dropFirst()), landed: 0,
                            awaitingItems: max(0, rc.awaitingItems - 1), week: "an older week",
                            slugLast7: Dictionary(rc.effects.map { ($0.slug, $0.last7 + 1) }, uniquingKeysWith: { a, _ in a }),
                            liveIds: live.dropFirst().map(\.id),
                            proposalStatus: rc.landed.first.map { [RecordBuilder.landedKey($0): "open"] } ?? [:])
        rc.since.changes = RecordBuilder.changes(rc, since: look, status: status)
        rc.since.first = false
        rc.since.ago = 2 * 86400
        mc.record = rc
        mc.recordChanges(rc.since.changes)
        let kinds = Set(rc.since.changes.map(\.kind))
        let wanted = ["hint", "proposal", "job", "run", "recon", "landed", "effect"] + (rc.awaitingItems > 0 ? ["awaiting"] : [])
        for k in wanted {
            log.append(kinds.contains(k) ? "PASS change \(k): \(rc.since.changes.first { $0.kind == k }!.text)" : "FAIL change \(k): no row for it")
        }
        log.append(rc.since.changes.allSatisfy { !$0.cause.isEmpty } ? "PASS change causes: every row says why" : "FAIL change causes: a row has no cause")
        let face = StatusFace.title(rc, reading: mc.reading).string
        log.append(face.contains("\(rc.since.unseen.count) new") ? "PASS menu bar: reads \"\(face.trimmingCharacters(in: .whitespaces))\"" : "FAIL menu bar: reads \"\(face)\", not the \(rc.since.unseen.count) unseen changes")
        log.append(rc.since.unseen.contains { $0.id.hasPrefix("effects:") } ? "FAIL menu bar: counts the 7-day window sliding" : "PASS menu bar: the 7-day window row is kept but not counted")
        let landedRows = rc.since.changes.filter { $0.kind == "landed" }
        log.append(Set(landedRows.map(\.id)).count == landedRows.count ? "PASS landed: one row per answer, no repeated ids" : "FAIL landed: repeated ids")
        // A look saved by an older build has no hint or proposal baseline: no
        // rows of those kinds, rather than every one at once.
        let oldJSON = #"{"at":\#(past.timeIntervalSinceReferenceDate),"clusterIds":[],"landed":0,"awaitingItems":0,"slugLast7":{}}"#
        if let old = try? JSONDecoder().decode(LastLook.self, from: Data(oldJSON.utf8)) {
            let n = RecordBuilder.changes(rc, since: old, status: status).filter { ["hint", "proposal"].contains($0.kind) }.count
            log.append(n == 0 ? "PASS old look: decodes, no hint or proposal flood" : "FAIL old look: \(n) hint or proposal rows from a look with no baseline")
        } else { log.append("FAIL old look: an older build's look does not decode") }
        // A read where the hints store was unreadable carries no list: no rows,
        // and the look taken then keeps the old baseline.
        var blip = status
        blip.interventions.live_items = nil
        let blipRows = RecordBuilder.changes(rc, since: look, status: blip).filter { $0.kind == "hint" }.count
        var blipRec = rc; blipRec.interventions = blip.interventions
        let kept = RecordBuilder.snapshotLook(blipRec, previous: look).liveIds == look.liveIds
        log.append(blipRows == 0 && kept ? "PASS hints blip: an unreadable hints store reports nothing and keeps the baseline" : "FAIL hints blip: rows=\(blipRows) baseline kept=\(kept)")
        for c in rc.since.changes {
            let d = model(status, reader)
            var opened = false
            d.openDashboard = { opened = true }
            d.open(c.dive)
            log.append("\(opened && d.pane == c.dive.pane && scopeHolds(d, c.dive) ? "PASS" : "FAIL") change \"\(c.kind)\" -> \(c.dive.pane.title) \(describe(c.dive.scope))")
        }
        renderStatusItem(rc, mc.reading, appearance, out.appendingPathComponent("status-item-changes-\(tag).png"))
        render(DropdownView(model: mc, height: DropdownView.height), appearance, out.appendingPathComponent("dropdown-changes-\(tag).png"))
        youOnScreen("changes", mc)
        mc.markLooked()
        log.append(StatusFace.title(mc.record, reading: mc.reading).string.contains("new") ? "FAIL menu bar: count stays after the owner looked" : "PASS menu bar: count clears once looked")
        // Put back the baseline the later renders compare against.
        m.markLooked()

        // Dragged taller than its rows, the panel ends at the last row; dragged shorter, it scrolls.
        func panelHeight(_ cap: CGFloat) -> CGFloat {
            NSHostingView(rootView: DropdownView(model: model(status, reader), height: cap, heightOverride: cap)).fittingSize.height
        }
        let (tall, short) = (panelHeight(4000), panelHeight(300))
        log.append(tall > 300 && tall < 700 && short == 300 ? "PASS panel height: \(Int(tall)) at most, 300 when dragged to 300" : "FAIL panel height: \(tall) under a 4000 cap, \(short) under 300")

        // Health states today's data may lack, each read the way the menu reads it:
        // i-dream's own failure is red everywhere, another tool's never is.
        if let run = status.daily_run {
            func shown(_ name: String, _ change: (inout StatusDoc) -> Void) -> AppModel {
                var s = status
                change(&s)
                let x = model(s, reader)
                render(DropdownView(model: x), appearance, out.appendingPathComponent("state-\(name)-\(tag).png"))
                return x
            }
            func daily(_ x: Record) -> [JobRow] { x.jobs.filter { $0.name.hasPrefix("gcc-") } }
            let other = shown("other-tool-failed") { s in
                s.daily_run!.failed = ["Backlog sort"]
                s.daily_run!.ours = run.ours.map { var j = $0; j.state = "done"; return j }
                s.jobs = s.jobs.map { var j = $0; j.last_outcome = "failed"; return j }
            }.record!
            let otherRow = other.quiet.first { $0.id == "daily-others" }
            log.append(otherRow?.sev == .warn && !other.system.contains { $0.id == "daily-others" } && !daily(other).isEmpty && daily(other).allSatisfy { $0.lastFailed && $0.failedOutside }
                       ? "PASS state: another tool's failure is an amber note, and amber in the schedule" : "FAIL state: another tool's failure reads as i-dream's")
            let own = shown("daily-read-failed") { s in
                s.daily_run!.failed = ["i-dream's daily read"]
                s.daily_run!.ours = run.ours.map { var j = $0; if j.name == "idream-daily" { j.state = "failed"; j.reason = "exit 1" }; return j }
                s.jobs = s.jobs.map { var j = $0; j.last_outcome = "failed"; return j }
            }.record!
            log.append(own.system.contains { $0.id == "daily-read" && $0.sev == .bad } && own.statusSev == .bad && !daily(own).contains { $0.failedOutside }
                       ? "PASS state: a failed daily read is red in System, the menu bar and the schedule" : "FAIL state: a failed daily read is not red everywhere")
        }

        // Every check made to fail on its own: only a stop may be red, and the headline is the issue and where to look.
        if let v = verify {
            func words(_ s: String) -> Int { s.split(separator: " ").count }
            var wrong: [String] = []
            for c in v.checks {
                for sort in [c.meaning, "chore"] {
                    var one = v
                    one.checks = v.checks.map { var x = $0; x.verdict = x.row == c.row ? "fail" : "pass"; if x.row == c.row { x.meaning = sort }; return x }
                    let x = AppModel(); x.defaults = m.defaults
                    var quiet = status; quiet.reader.awaiting = []
                    var rq = reader; rq.state.pending_pages = []
                    x.record = RecordBuilder.build(status: quiet, reader: rq, now: now, fetchedAt: now, lastLook: m.lastLook, verify: one)
                    let r = x.record!, h = x.headline(r), stop = sort == "stopped"
                    if (r.statusSev == .bad) != stop { wrong.append("\(c.row) as \(sort ?? "?"): red is \(r.statusSev == .bad)") }
                    if stop, words(h.title) > 5 || words(h.sub) > 3 || h.sub.isEmpty || h.title == "All is well" { wrong.append("\(c.row): \"\(h.title)\" / \"\(h.sub)\"") }
                    if !stop, h.sev == .bad || h.sev == .warn { wrong.append("\(c.row) as \(sort ?? "?"): headline \"\(h.title)\"") }
                    if c.row == "cycle-ran" || c.row == "gate-replay", sort == c.meaning {
                        render(HoverCard(model: x), appearance, out.appendingPathComponent("alarm-card-\(c.row)-\(tag).png"), width: 290)
                        render(DropdownView(model: x, height: DropdownView.height), appearance, out.appendingPathComponent("alarm-menu-\(c.row)-\(tag).png"))
                    }
                }
            }
            log.append(wrong.isEmpty && v.checks.contains { $0.meaning == "stopped" } ? "PASS alarms: \(v.checks.count) checks failed one by one, red for a stop only, issue and place in the headline"
                       : "FAIL alarms: \(wrong.joined(separator: "; "))")
        }

        // Search everything: every kind in the index is found by its id, and
        // items the panes do not carry (a pattern past the top 90, evidence
        // outside the recon) are found by their words and open somewhere.
        if let indexFile {
            let ms = model(status, reader)
            ms.indexFixture = indexFile
            ms.loadIndex(sync: true)
            if let doc = ms.index {
                for kind in SearchIndex.kinds {
                    guard let e = doc.entries.first(where: { $0.kind == kind }) else { log.append("FAIL search \(kind): none in the index"); continue }
                    let found = SearchIndex.flat(SearchIndex.results(doc, e.id.uppercased())).contains(e)
                    log.append(found ? "PASS search \(kind): \(e.id) found, case ignored" : "FAIL search \(kind): \(e.id) not found by its id")
                }
                let shownPatterns = Set(ms.record!.patterns.map(\.id))
                let shownEvidence = Set(ms.record!.evidence.keys)
                let deep: [(String, IndexEntry?)] = [
                    ("pattern past the top 90", doc.entries.first { $0.kind == "pattern" && !shownPatterns.contains($0.id) }),
                    ("evidence outside the recon", doc.entries.first { $0.kind == "evidence" && !shownEvidence.contains($0.id) }),
                ]
                for (what, e) in deep {
                    guard let e else { log.append("FAIL search \(what): the index has none"); continue }
                    let words = e.title.components(separatedBy: " ").filter { $0.count > 4 }.prefix(3).joined(separator: " ")
                    ms.globalSearch = GlobalSearch(open: true, query: words)
                    let hit = SearchIndex.flat(SearchIndex.results(doc, words)).contains(e)
                    ms.openResult(e)
                    let opened = ms.globalSearch.detail == e || ms.home(e) != nil
                    log.append(hit && opened ? "PASS search \(what): \"\(words)\" finds and opens \(e.id)" : "FAIL search \(what): \"\(words)\" found=\(hit) opened=\(opened)")
                }
                // Items a pane already carries open in that pane, scoped to them.
                let rec = ms.record!
                let homes: [(String, Pane, (IndexEntry) -> Bool)] = [
                    ("pattern", .patterns, { e in rec.patterns.contains { $0.id == e.id } }),
                    ("finding", .reader, { e in rec.findings.contains { $0.cluster == e.id } }),
                    ("slug", .landing, { e in rec.effects.contains { $0.slug == e.id } }),
                    ("source", .ledger, { e in rec.sources.contains { $0.id == e.id } }),
                ]
                for (kind, pane, carried) in homes {
                    guard let e = doc.entries.first(where: { $0.kind == kind && carried($0) }) else { log.append("FAIL search home \(kind): none carried by a pane"); continue }
                    let h = model(status, reader); h.indexFixture = indexFile; h.loadIndex(sync: true)
                    var opened = false
                    h.openDashboard = { opened = true }
                    h.globalSearch = GlobalSearch(open: true, query: e.id)
                    h.openResult(e)
                    let ok = opened && h.pane == pane && !h.globalSearch.open && h.home(e).map { scopeHolds(h, $0) } == true
                    log.append(ok ? "PASS search home \(kind): return opens \(pane.title) at \(e.id)" : "FAIL search home \(kind): went to \(h.pane.title), search open=\(h.globalSearch.open)")
                }
                // ⌘F reopens the last search after a relaunch; ⌘G and ⇧⌘G step through
                // its results without the panel; clearing forgets it. Scratch defaults.
                do {
                    let suite = "i-dream-probe-search"
                    let store = UserDefaults(suiteName: suite)!
                    store.removePersistentDomain(forName: suite)
                    let a = model(status, reader); a.defaults = store; a.indexFixture = indexFile; a.loadIndex(sync: true)
                    a.setSearchQuery("claim")
                    let b = model(status, reader); b.defaults = store; b.indexFixture = indexFile; b.loadIndex(sync: true)
                    let opened = { b.openSearch(); return true }() && b.globalSearch.open && b.globalSearch.query == "claim"
                    log.append(opened ? "PASS search ⌘F: a relaunch opens on the last query"
                                      : "FAIL search ⌘F: open=\(b.globalSearch.open) query=\"\(b.globalSearch.query)\"")
                    let n = SearchIndex.flat(SearchIndex.results(b.index, "claim")).count
                    b.globalSearch.open = false
                    b.stepResult(1); let s1 = b.globalSearch.selected
                    b.stepResult(1); let s2 = b.globalSearch.selected
                    b.stepResult(-1); let s3 = b.globalSearch.selected
                    let stepped = n >= 3 && s1 == 1 && s2 == 2 && s3 == 1
                    log.append(stepped ? "PASS search ⌘G: steps 1, 2, then ⇧⌘G back to 1 of \(n)"
                                       : "FAIL search ⌘G: \(n) results, steps \(s1), \(s2), back \(s3)")
                    b.setSearchQuery("")
                    log.append(store.string(forKey: AppModel.savedQueryKey) == nil ? "PASS search clear: the saved query is forgotten"
                                                                                    : "FAIL search clear: the saved query is still kept")
                    // After a relaunch the in-memory query starts empty while the saved one is stored: clearing must still reach it.
                    store.set("claim", forKey: AppModel.savedQueryKey)
                    let c = model(status, reader); c.defaults = store
                    c.setSearchQuery("")
                    log.append(store.string(forKey: AppModel.savedQueryKey) == nil ? "PASS search clear after a relaunch: the saved query is forgotten even though memory was empty"
                                                                                    : "FAIL search clear after a relaunch: the saved query came back")
                    store.removePersistentDomain(forName: suite)
                }
                // Every list home renders its rows, first one open.
                for p in Pane.lists {
                    let d = model(status, reader)
                    d.indexFixture = indexFile; d.loadIndex(sync: true)
                    d.pane = p
                    let rows = d.listRows(p)
                    let inIndex = doc.entries.contains { ListSpec.of(p)!.kinds.contains($0.kind) }
                    if let first = rows.first { d.lists[p] = ListState(expanded: first.id) }
                    log.append(rows.isEmpty == !inIndex ? "PASS list \(p.title): \(rows.count) rows" : "FAIL list \(p.title): \(rows.count) rows, index has \(inIndex ? "some" : "none")")
                }
                // Every chip the panes show opens a home or a card, never only a search.
                var chips: [(String, [String])] = [
                    ("Reader", ms.record!.findings.flatMap { $0.evidenceIds + [$0.cluster] }),
                    ("Patterns", ms.record!.patterns.map(\.id)),
                ]
                for p in Pane.lists {
                    let d = model(status, reader); d.indexFixture = indexFile; d.loadIndex(sync: true)
                    let rows = d.listRows(p)
                    // The first rows are checked down to the pixel; the rest by where they land.
                    chips.append((p.title, rows.flatMap { [$0.id] + ($0.related ?? []) }))
                }
                let follower = model(status, reader); follower.indexFixture = indexFile; follower.loadIndex(sync: true)
                for (where_, ids) in chips {
                    var bad: [String] = []
                    for id in Set(ids) {
                        follower.globalSearch = GlobalSearch()
                        follower.pane = .flow
                        let ok = follower.openId(id)
                        // Landed means the target itself is on screen: the open row of
                        // a list, the scoped item of a pane, or the search card for it.
                        let p = follower.pane
                        let landed: Bool
                        if let card = follower.globalSearch.detail { landed = card.id == id }
                        else if let spec = ListSpec.of(p) {
                            // visibleRows pins the opened row (its own check below went red when broken),
                            // so landing is: this list holds the row and it is the opened one.
                            landed = follower.lists[p]?.expanded == id && (AppModel.resolve(id, in: doc).map { spec.kinds.contains($0.kind) } ?? false)
                        }
                        else { landed = p != .flow && !follower.globalSearch.open }
                        if !(ok && landed) { bad.append(id) }
                    }
                    log.append(bad.isEmpty ? "PASS chips on \(where_): all \(Set(ids).count) open a home or a card"
                               : "FAIL chips on \(where_): \(bad.count) of \(Set(ids).count) open only a search, e.g. \(bad.prefix(4).joined(separator: ", "))")
                }
                // Promote and demote call the CLI with the row's id, never live in a probe.
                let flip = model(status, reader); flip.indexFixture = indexFile; flip.loadIndex(sync: true)
                var calls: [[String]] = []
                let callsLock = NSLock()
                // Each flip runs off the main thread, so the stub records under a lock.
                let stub: ([String]) -> (ok: Bool, out: String) = { a in callsLock.lock(); calls.append(a); callsLock.unlock(); return (true, "✓ stubbed") }
                flip.runCLI = stub
                let flipDemote = model(status, reader); flipDemote.indexFixture = indexFile; flipDemote.loadIndex(sync: true)
                flipDemote.runCLI = stub
                if let h = doc.entries.first(where: { $0.kind == "hint" }) {
                    flip.flipIntervention(h.id, promote: true)
                    flipDemote.flipIntervention(h.id, promote: false)
                    for _ in 0..<20 where calls.count < 2 { Thread.sleep(forTimeInterval: 0.05) }
                    let want = [["promotions", "--promote", h.id], ["promotions", "--demote", h.id]]
                    log.append(Set(calls.map { $0.joined(separator: " ") }) == Set(want.map { $0.joined(separator: " ") })
                               ? "PASS flip: promote and demote run i-dream promotions with the row id"
                               : "FAIL flip: ran \(calls)")
                    // A second click while the first is still running does nothing.
                    var dbl = 0
                    let dblLock = NSLock()
                    let twice = model(status, reader); twice.indexFixture = indexFile; twice.loadIndex(sync: true)
                    twice.runCLI = { _ in dblLock.lock(); dbl += 1; dblLock.unlock(); Thread.sleep(forTimeInterval: 0.3); return (true, "✓ stubbed") }
                    twice.flipIntervention(h.id, promote: true)
                    twice.flipIntervention(h.id, promote: true)
                    twice.flipIntervention(h.id, promote: false)
                    let busyWhile = twice.flipBusy.contains(h.id)
                    Thread.sleep(forTimeInterval: 0.6)
                    log.append(dbl == 1 && busyWhile ? "PASS flip double click: three clicks in a row start one promotion and the row is busy meanwhile"
                                                      : "FAIL flip double click: \(dbl) promotions started, busy while running=\(busyWhile)")
                }
                // An opened row past the first 200 is drawn: pinned at the top.
                let pin = model(status, reader); pin.indexFixture = indexFile; pin.loadIndex(sync: true)
                if let deep = pin.listRows(.evidence).dropFirst(ListPane.cap).first {
                    pin.openId(deep.id)
                    log.append(pin.visibleRows(.evidence).first?.id == deep.id ? "PASS pin: a row past the first 200 opens at the top of its list"
                               : "FAIL pin: \(deep.id) opened but is not drawn")
                }
                // No link anywhere in the index points at nothing.
                let dangling = Set(doc.entries.flatMap { $0.related ?? [] }).filter { AppModel.resolve($0, in: doc) == nil }
                log.append(dangling.isEmpty ? "PASS links: every related id in the index resolves to an item"
                           : "FAIL links: \(dangling.count) related ids resolve to nothing, e.g. \(dangling.prefix(4).joined(separator: ", "))")
                // Back restores a list as it was, and steps out of a search card first.
                let bk = model(status, reader); bk.indexFixture = indexFile; bk.loadIndex(sync: true)
                if let ev = doc.entries.first(where: { $0.kind == "evidence" }) {
                    bk.pane = .proposals
                    bk.lists[.proposals] = ListState(search: "hook", chip: "open", selected: 2, expanded: nil)
                    bk.openId(ev.id)
                    let jumped = bk.pane
                    bk.goBack()
                    let st = bk.lists[.proposals]
                    log.append(jumped == .evidence && bk.pane == .proposals && st?.search == "hook" && st?.chip == "open" && st?.selected == 2
                               ? "PASS back: a list comes back with its search, chip and selection"
                               : "FAIL back: went to \(jumped.title), came back to \(bk.pane.title) with \(String(describing: st))")
                }
                if let assoc = doc.entries.first(where: { $0.kind == "association" }) {
                    bk.pane = .reader
                    bk.openId(assoc.id)
                    let carded = bk.globalSearch.detail?.id == assoc.id
                    bk.goBack()
                    log.append(carded && !bk.globalSearch.open && bk.pane == .reader ? "PASS back: steps out of a search card first"
                               : "FAIL back: card=\(carded) search open=\(bk.globalSearch.open) pane=\(bk.pane.title)")
                }
                // Open in Claude: the copied line, parsed by a real shell, hands
                // claude exactly the prompt, apostrophes and all.
                let title = "it's the owner's \"quoted\" $HOME `x` $(echo hi) !! case"
                let cmd = OpenInClaude.command(kind: "proposal", id: "prop-x", title: title)
                // The prompt starts at the first quote after the session name.
                if let r = cmd.range(of: " '") {
                    let sh = Process(); sh.executableURL = URL(fileURLWithPath: "/bin/sh")
                    sh.arguments = ["-c", "printf '%s' " + String(cmd[cmd.index(after: r.lowerBound)...])]
                    let pipe = Pipe(); sh.standardOutput = pipe
                    try? sh.run(); sh.waitUntilExit()
                    let got = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
                    let multi = OpenInClaude.command(kind: "finding", id: "c-x", title: "line one\nline two")
                    log.append(got.contains(title) && !multi.contains("\n")
                               ? "PASS open in claude: the shell passes the prompt through unchanged"
                               : "FAIL open in claude: shell read \(got.prefix(120))")
                }
                // The line starts the owner's alias with a short, lowercase, hyphenated name.
                let longTitle = "A very long finding title that runs well past thirty characters"
                let named = [
                    OpenInClaude.command(kind: "proposal", id: "prop-x", title: title),
                    OpenInClaude.command(kind: "finding", id: "c-x", title: longTitle),
                    OpenInClaude.command(kind: "slug", id: "structural-claim", title: "!!! ???"),
                ]
                let nameOK = named.allSatisfy { c in
                    c.range(of: #"^cd ~/Code/Claude/i-dream && clo -n i-dream-[a-z0-9]+(-[a-z0-9]+)* '"#, options: .regularExpression) != nil
                        && !c.contains("&& claude ")
                }
                let slugs = [(longTitle, "c-x"), ("!!! ???", "structural-claim"), ("", "")]
                    .map { OpenInClaude.sessionSlug(title: $0.0, id: $0.1) }
                log.append(nameOK && slugs.allSatisfy { $0.count <= 30 && !$0.hasSuffix("-") } && slugs[1] == "structural-claim"
                           ? "PASS open in claude: starts clo -n i-dream-<slug>, slugs \(slugs.map { "\"\($0)\"" }.joined(separator: ", "))"
                           : "FAIL open in claude: lines \(named.map { String($0.prefix(70)) }), slugs \(slugs)")
                // Back returns to where the jump started.
                let nav = model(status, reader); nav.indexFixture = indexFile; nav.loadIndex(sync: true)
                nav.pane = .reader
                if let anyProposal = doc.entries.first(where: { $0.kind == "proposal" }) {
                    nav.openId(anyProposal.id)
                    let there = nav.pane
                    nav.goBack()
                    log.append(there == .proposals && nav.pane == .reader ? "PASS back: Reader to Proposals and back" : "FAIL back: went to \(there.title), came back to \(nav.pane.title)")
                }
            } else {
                log.append("FAIL search: \(ms.indexError ?? "index not read")")
            }
        }

        // Every dropdown row is a dive, scoped to its entity.
        let rec = m.record!
        for row in rec.you + rec.system + rec.quiet {
            let d = model(status, reader)
            var opened = false
            d.openDashboard = { opened = true }
            d.open(row.dive)
            let scoped = scopeHolds(d, row.dive)
            log.append("\(opened && d.pane == row.dive.pane && scoped ? "PASS" : "FAIL") row \"\(row.title)\" -> \(row.dive.pane.title) \(describe(row.dive.scope))\(row.url != nil ? " (+ action opens \(row.url!.absoluteString))" : "")")
        }

        // Run early: every job spends tokens, so each asks first (the daily recon
        // included). A stub stands in for the CLI so a drive never starts a real job.
        let mr = model(status, reader)
        var started: [String] = []
        mr.onRunJob = { started.append($0) }
        for j in mr.record!.jobs {
            mr.confirmRun = nil
            started = []
            mr.requestRun(j)
            let asks = mr.confirmRun == j.name && started.isEmpty
            let direct = mr.confirmRun == nil && started == [j.name]
            let right = j.asksFirst ? asks : direct
            log.append("\(right ? "PASS" : "FAIL") run early \(j.name): \(j.asksFirst ? "asks first" : "starts at once") (started \(started), asking \(mr.confirmRun ?? "-"))")
        }
        // A job paused in the registry reads paused, even under the shared scheduler.
        if var paused = mr.record!.jobs.first(where: { $0.on }) {
            let before = paused.on
            paused.enabled = false
            log.append(before && !paused.on
                       ? "PASS paused job: \(paused.name) reads off when the registry has it paused"
                       : "FAIL paused job: \(paused.name) read on=\(before) before and on=\(paused.on) after a registry pause")
        }
        for j in mr.record!.jobs where j.asksFirst && !j.name.hasSuffix("audit-monthly") {
            log.append([true, false].allSatisfy { j.runEarlyWarning(tuesday: $0).contains("tokens") }
                       ? "PASS run early \(j.name): the question states measured token cost"
                       : "FAIL run early \(j.name): no measured token cost in the question")
        }
        if let review = mr.record!.jobs.first(where: { $0.asksFirst }) {
            log.append(review.runEarlyWarning.contains("Claude usage")
                       ? "PASS run early: the question says what it costs"
                       : "FAIL run early: the question does not mention cost")
            let mq = model(status, reader)
            mq.confirmRun = review.name
            render(DropdownView(model: mq, height: DropdownView.height), appearance, out.appendingPathComponent("dropdown-confirm-\(tag).png"))
        }

        // Built proposals read as built: the reader's own status is on the row.
        let rs = m.record!
        let doneFiled = rs.landed.filter { ["filed", "already-filed"].contains($0.outcome) && $0.proposal_status == "done" }.count
        let doneRows = rs.findings.filter { f in f.outcome.map { landingWord($0, status: f.proposalStatus) == "proposal done" } ?? false }.count
        log.append(doneRows == doneFiled && rs.filedByStatus.map(\.count).reduce(0, +) == rs.filed.count
                   ? "PASS proposal status: \(doneRows) filed rows read \"proposal done\"; filed by status: \(rs.filedStatusLine)"
                   : "FAIL proposal status: \(doneRows) rows read done against \(doneFiled) done in the reader; \(rs.filedStatusLine)")
        log.append(landingWord("filed", status: "open") == "proposal open" && landingWord("armed", status: nil) == "armed" && landingWord("filed", status: nil) == "filed"
                   ? "PASS proposal status: open stays open, an armed gate and an unreadable status keep their words"
                   : "FAIL proposal status: wrong word for an open, armed or unknown row")

        // Settings: a job the shared scheduler runs is on, though launchd has
        // it unloaded; a job nobody schedules is off.
        let sm = model(status, reader)
        sm.settings.load(sync: true)
        if let cfg = sm.settings.doc {
            let jobs = sm.record!.jobs
            let cron = cfg.schedules.filter { sc in jobs.first { $0.name == sc.name }?.runner == "gcc-cron" }
            let unloaded = cron.filter { !$0.loaded }
            let wrong = unloaded.filter { !sm.settings.isOn($0, jobs: jobs) }.map(\.name)
            log.append(!unloaded.isEmpty && wrong.isEmpty
                       ? "PASS settings: \(unloaded.map(\.name).joined(separator: ", ")) run under gcc-cron, launchd has them unloaded, the switch reads on"
                       : "FAIL settings: gcc-cron jobs read off: \(wrong) (\(unloaded.count) unloaded under gcc-cron)")
            if var j = jobs.first(where: { $0.runner == "gcc-cron" }), let sc = cfg.schedules.first(where: { $0.name == j.name }) {
                j.runner = nil
                log.append(!sm.settings.isOn(sc, jobs: [j]) ? "PASS settings: a job with no scheduler and no launchd agent reads off"
                                                              : "FAIL settings: an unscheduled job reads on")
            }
        }



        // Settings decodes the live `config --json` (read only; the page draws it from this model).
        let sd = model(status, reader)
        sd.settings.load(sync: true)
        log.append(sd.settings.doc != nil ? "PASS settings: config --json decoded" : "FAIL settings: \(sd.settings.error ?? "no report")")

        // The menu bar tooltip: one idea per line, each short enough to read at a glance.
        // A stopped source is added so its line is always checked, whatever today's data holds.
        var tipRecord = model(status, reader).record
        tipRecord?.sources.append(Source(id: "ingest-queue", icon: "tray", health: .dead,
                                         reason: "oldest item waiting 4d", consumer: "", writtenAge: nil,
                                         readAge: nil, cadence: nil, events: nil, path: nil, fix: nil,
                                         isLane: true, isDomain: false))
        let tip = StatusFace.tooltip(tipRecord)
        // Plain words only: a colon or bracket means an id or raw reason leaked in.
        let tipLines = tip.split(separator: "\n")
        let longest = tipLines.map(\.count).max() ?? 0
        // A clock time ("Sun 6 Dec 04:31") is plain words too; strip it before looking for codes.
        let coded = tipLines.first { line in
            let plain = line.replacingOccurrences(of: #"\d{1,2}:\d{2}"#, with: "", options: .regularExpression)
            return plain.contains(":") || plain.contains("(")
        }
        log.append(longest <= 60 && coded == nil ? "PASS tooltip: \(tipLines.count) line(s), longest \(longest) characters"
                   : "FAIL tooltip: \(coded.map { "a line carries a code: \($0)" } ?? "a line runs \(longest) characters: \(tip.prefix(120))")")


        // Flow: a dragged range re-aggregates the stages; a cycle click loads its lines.
        let f = model(status, reader)
        f.pane = .flow
        let whole = f.record!.flowSum(\.patterns) { $0 >= now.addingTimeInterval(-7 * 86400) }
        let range = now.addingTimeInterval(-2 * 86400)...now
        f.flow.range = range
        let ranged = f.record!.flowSum(\.patterns) { range.contains($0) }
        log.append("\(ranged != whole ? "PASS" : "NOTE") flow range: patterns extracted \(whole) over 7 days, \(ranged) in the last 2 days")

        // A second click on a job's buttons while its first request runs does nothing.
        do {
            let jb = model(status, reader)
            var jobCalls: [[String]] = []
            let jobLock = NSLock()
            jb.runJobCLI = { a in jobLock.lock(); jobCalls.append(a); jobLock.unlock(); Thread.sleep(forTimeInterval: 0.3); return (true, "started", false) }
            if let j = jb.record!.jobs.first {
                jb.runJob(j.name, title: j.title)
                jb.runJob(j.name, title: j.title)
                jb.delayJob(j.name, hours: 1)
                jb.cancelHold(j.name)
                let busyWhile = jb.jobBusy[j.name]
                Thread.sleep(forTimeInterval: 0.7)
                log.append(jobCalls.count == 1 && busyWhile != nil ? "PASS job double click: four clicks in a row send one request, busy meanwhile (\(busyWhile ?? ""))"
                                                                   : "FAIL job double click: \(jobCalls.count) requests sent, busy=\(busyWhile ?? "no")")
            }
        }

        // The record shows as soon as status and the reader are read; the slow
        // outcome check fills in later, or says why it could not.
        if let fixture {
            func pump(_ seconds: Double, until done: () -> Bool) {
                let end = Date().addingTimeInterval(seconds)
                while !done() && Date() < end { RunLoop.main.run(until: Date().addingTimeInterval(0.03)) }
            }
            for (name, answer) in [("lands", verify.map { (doc: Optional($0), error: Optional<String>.none) }),
                                   ("fails", (doc: Optional<VerifyDoc>.none, error: Optional("the outcome check did not finish in 25 s")))] {
                guard let answer else { continue }
                let g = AppModel(); g.defaults = suite; g.openLogEnabled = false; g.openURL = { _ in }
                g.fixture = fixture
                var verifyCalls = 0
                g.verifyFetch = { verifyCalls += 1; Thread.sleep(forTimeInterval: 1.2); return answer }
                g.refresh()
                g.refresh()
                pump(1.0) { g.record != nil }
                let early = g.record != nil && g.verifying && g.record?.outcomes == nil
                g.refreshVerifyIfDue()
                pump(4.0) { !g.verifying && g.verifyAt != nil }
                let settled = name == "lands" ? (g.record?.outcomes != nil && g.verifyError == nil) : (g.verifyError != nil && g.record?.outcomes == nil)
                log.append(early && verifyCalls == 1 && settled
                           ? "PASS verify \(name): status shows while the outcome check runs, one check runs, then \(name == "lands" ? "its rows join the record" : "the failure is said, the record stays")"
                           : "FAIL verify \(name): record before verify=\(early), checks run=\(verifyCalls), settled=\(settled)")
            }
        }

        if demo {
            demoStates(status, reader, at, now, suite, appearance, tag, out, &log)
            waitStates(model, status, reader, indexFile, out, tag, appearance)
        }

        let text = log.joined(separator: "\n") + "\n"
        try? text.write(to: out.appendingPathComponent("drive-\(tag).txt"), atomically: true, encoding: .utf8)
        print(text, terminator: "")
        return Int32(log.filter { $0.hasPrefix("FAIL") }.count)
    }

    /// The panel as a window: where it hangs, that it grows downward, and what the keys do.
    /// It stays far off every screen and is sent its keys directly, so it never takes the keyboard.
    private static func panelChecks(_ m: AppModel, _ ap: NSAppearance, _ tag: String, _ out: URL, _ log: inout [String]) {
        var opened: [Dive] = []
        m.webOpen = { opened.append($0) }
        let host = NSHostingController(rootView: DropdownView(model: m, height: DropdownView.height, heightOverride: 900).background(P.bg))
        host.sizingOptions = [.preferredContentSize]
        let panel = AnchoredPanel(host)
        var closed = 0
        panel.onClose = { closed += 1 }
        panel.onKey = { m.cursor.take($0) }
        let win = panel.window
        win.appearance = ap
        win.alphaValue = 0
        func settle() { RunLoop.main.run(until: Date().addingTimeInterval(0.15)); win.contentView?.layoutSubtreeIfNeeded() }
        settle()
        let icon = NSRect(x: -20000, y: -3000, width: 30, height: 24), area = NSRect(x: -21000, y: -5000, width: 2000, height: 2000)
        win.hang(from: icon, in: area)
        win.orderFrontRegardless()
        settle()
        func check(_ ok: Bool, _ what: String, _ detail: String) { log.append("\(ok ? "PASS" : "FAIL") panel: \(what) (\(detail))") }
        func press(_ code: UInt16, _ chars: String = "") {
            if let e = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: win.windowNumber, context: nil,
                                        characters: chars, charactersIgnoringModifiers: chars, isARepeat: false, keyCode: code) { win.sendEvent(e) }
            settle()
        }
        let top = win.frame.maxY, before = win.frame.height
        check(top == icon.minY - 5 && abs(win.frame.midX - icon.midX) < 1, "hangs centred just under the icon", "top \(top), centre \(win.frame.midX)")
        m.openJobs = Set((m.record?.jobs ?? []).prefix(1).map(\.name))
        settle(); settle()
        check(win.frame.height > before && win.frame.maxY == top, "an opened row grows it downward", "\(before) to \(win.frame.height), top \(win.frame.maxY)")
        win.hang(from: NSRect(x: area.maxX - 30, y: -3000, width: 30, height: 24), in: area)
        check(win.frame.maxX <= area.maxX, "stays on the screen beside the edge", "right \(win.frame.maxX) of \(area.maxX)")

        let stops = m.cursor.stops
        press(125)
        let first = m.cursor.at
        press(125)
        let second = m.cursor.at
        press(126)
        check(stops.count > 5 && first == stops.first?.id && second == stops[1].id && m.cursor.at == first, "down, down, up moves through the rows in order", "\(stops.count) rows")
        press(36, "\r")
        check(opened.count == 1 && opened.first?.pane == m.record.map { m.headline($0).dive.pane }, "return opens the row the arrows are on", "\(opened.map(\.pane.rawValue))")
        for _ in 0..<(stops.count + 3) { press(125) }
        check(m.cursor.at == m.cursor.stops.last?.id, "down stops at the last row", "\(m.cursor.stops.count) rows")
        for _ in 0..<4 { press(126) }
        if let v = win.contentView, let rep = v.bitmapImageRepForCachingDisplay(in: v.bounds) {
            ap.performAsCurrentDrawingAppearance { v.cacheDisplay(in: v.bounds, to: rep) }
            try? rep.representation(using: .png, properties: [:])?.write(to: out.appendingPathComponent("panel-arrows-\(tag).png"))
        }
        // A row that answers and goes leaves its place to the next one, and a held return acts once.
        let c = MenuCursor()
        var hits: [String] = []
        let rows = ["a", "b", "c"].map { n in MenuCursor.Stop(id: UUID()) { hits.append(n) } }
        func send(_ code: UInt16, held: Bool = false) {
            if let e = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil,
                                        characters: "", charactersIgnoringModifiers: "", isARepeat: held, keyCode: code) { _ = c.take(e) }
        }
        c.stops = rows
        send(125); send(125); send(36); send(36, held: true)
        c.stops = [rows[0], rows[2]]
        send(125); let below = c.at == rows[2].id
        c.stops = rows; send(126); c.stops = [rows[0], rows[2]]; send(126)
        check(hits == ["b"] && below && c.at == rows[0].id, "a row that goes leaves the arrows in place, and a held return acts once", "\(hits), below \(below)")
        press(53, "\u{1b}")
        check(!win.isVisible && closed == 1, "one esc closes it, with a row open", "closed \(closed) time")
    }

    /// How long the menu takes, on a window far off every screen: the first build, a second
    /// opening, a hover, a row opened, and a refresh that brings the same data. Each figure is
    /// the main thread's own CPU time, so a busy machine does not inflate it.
    private static func menuPerf(_ m: AppModel, _ again: () -> Record?, _ ap: NSAppearance) {
        func cpu() -> Double { var t = timespec(); clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t); return Double(t.tv_sec) * 1000 + Double(t.tv_nsec) / 1e6 }
        let win = NSWindow(contentRect: NSRect(x: -20000, y: -20000, width: DropdownView.width, height: DropdownView.height),
                           styleMask: [.borderless], backing: .buffered, defer: false)
        win.appearance = ap
        win.ignoresMouseEvents = true
        func settle() {
            RunLoop.main.run(until: Date().addingTimeInterval(0.02))
            win.contentView?.layoutSubtreeIfNeeded(); win.contentView?.displayIfNeeded(); CATransaction.flush()
        }
        func measure(_ name: String, _ n: Int, _ step: (Int) -> Void) {
            var ms: [Double] = []
            for i in 0..<n { let t = cpu(); step(i); settle(); ms.append(cpu() - t) }
            ms.sort()
            print(String(format: "%@  median %.1f ms  worst %.1f ms  (%d)", name.padding(toLength: 22, withPad: " ", startingAt: 0), ms[n / 2], ms[n - 1], n))
        }
        measure("first build", 1) { _ in win.contentView = NSHostingView(rootView: DropdownView(model: m, height: DropdownView.height, heightOverride: DropdownView.height)) }
        for _ in 0..<10 { settle() }
        measure("built again", 9) { _ in win.contentView = NSHostingView(rootView: DropdownView(model: m, height: DropdownView.height, heightOverride: DropdownView.height)) }
        measure("nothing happening", 60) { _ in }
        measure("hover, new footer line", 60) { m.help.text = $0 % 2 == 0 ? "Open Ledger" : "Open Reader" }
        m.help.text = ""
        let job = m.record?.jobs.first?.name ?? ""
        measure("row opened or closed", 20) { if $0 % 2 == 0 { m.openJobs.insert(job) } else { m.openJobs.remove(job) } }
        let fresh = again()
        measure("refresh, same data", 20) { _ in m.record = fresh }
    }

    /// The four status-item states, from copies of the real documents with
    /// one fact changed each. File names carry `demo` so nobody mistakes
    /// them for the live state.
    private static func demoStates(_ s: StatusDoc, _ r: ReaderDoc, _ at: Date, _ now: Date, _ suite: UserDefaults,
                                   _ ap: NSAppearance, _ tag: String, _ out: URL, _ log: inout [String]) {
        var quiet = s; quiet.reader.awaiting = []
        var rq = r; rq.state.pending_pages = []
        var broken = s
        if let i = broken.lanes.lanes.firstIndex(where: { $0.lane == "atone" }) {
            broken.lanes.lanes[i].status = "red"; broken.lanes.lanes[i].reason = "unread (demo)"; broken.lanes.lanes[i].consumer_state = "stale"
        }
        // Nine days without a new entry: quiet, and nothing is wrong.
        var silent = quiet
        if let i = silent.lanes.lanes.firstIndex(where: { $0.lane == "atone" }) {
            silent.lanes.lanes[i].status = "red"; silent.lanes.lanes[i].reason = "signal missing (demo)"; silent.lanes.lanes[i].producer_age_s = 9 * 86400
        }
        let still = RecordBuilder.build(status: silent, reader: rq, now: now, fetchedAt: at, lastLook: nil)
        log.append((still.statusSev != .bad && still.quiet.contains { $0.id == "src-atone" } ? "PASS" : "FAIL") + " silent source: a note, no red")
        var retired = s
        if let i = retired.lanes.lanes.firstIndex(where: { $0.lane == "sessions-domain" }) {
            retired.lanes.lanes[i].consumer_state = "retired"
        }
        // Waiting: the latest run's page put back as unanswered.
        var waiting = s, rw = r
        if let run = r.runs.first, let slug = run.page_slug {
            waiting.reader.awaiting = [StatusDoc.Awaiting(slug: slug, url: run.page_url ?? "")]
            rw.state.pending_pages = [slug]
            rw.runs[0].landed = []
        }
        let cases: [(String, StatusDoc, ReaderDoc)] = [("quiet", quiet, rq), ("waiting", waiting, rw), ("broken", broken, r), ("retired", retired, r)]
        for (name, sd, rd) in cases {
            let m = AppModel(); m.defaults = suite; m.openLogEnabled = false
            m.record = RecordBuilder.build(status: sd, reader: rd, now: now, fetchedAt: at, lastLook: nil)
            m.reading = .fresh(at)
            renderStatusItem(m.record, m.reading, ap, out.appendingPathComponent("demo-status-\(name)-\(tag).png"))
            if name != "quiet" {
                render(DropdownView(model: m), ap, out.appendingPathComponent("demo-dropdown-\(name)-\(tag).png"))
            }
            if name == "retired" {
                let rec = m.record!
                let excluded = !rec.sources.contains { $0.id == "sessions-domain" } && rec.retired.contains { $0.id == "sessions-domain" }
                log.append("\(excluded ? "PASS" : "FAIL") retired: sessions-domain leaves the totals (\(rec.eventsTotal) events counted) and sits under retired; status dot \(rec.statusSev == .bad ? "red" : "not red")")
            }
            if name == "broken" {
                log.append("\(m.record!.statusSev == .bad ? "PASS" : "FAIL") broken: a source i-dream stopped reading turns the status dot red; title \(StatusFace.title(m.record, reading: m.reading).string.trimmingCharacters(in: .whitespaces))")
            }
        }
        let m = AppModel(); m.defaults = suite; m.openLogEnabled = false
        m.reading = .unavailable("the i-dream CLI is not installed (demo)")
        renderStatusItem(nil, m.reading, ap, out.appendingPathComponent("demo-status-unavailable-\(tag).png"))
        render(DropdownView(model: m), ap, out.appendingPathComponent("demo-dropdown-unavailable-\(tag).png"))
    }

    /// Every wait and hint state this app has, drawn one by one: the first load, a
    /// failed or absent CLI, the outcome check running or failed, a job or hint
    /// being changed, the index and settings reads, and the footer's hint lines.
    /// The scale is 0 so a wait that shows only after a second shows at once.
    private static func waitStates(_ model: (StatusDoc, ReaderDoc) -> AppModel, _ status: StatusDoc, _ reader: ReaderDoc,
                                   _ indexFile: URL?, _ out: URL, _ tag: String, _ ap: NSAppearance) {
        WaitDelay.scale = 0
        defer { WaitDelay.scale = 1 }
        func shot(_ name: String) -> URL { out.appendingPathComponent("wait-\(name)-\(tag).png") }
        let suite = UserDefaults(suiteName: "dev.i-dream.bar.probe")!

        let loading = AppModel(); loading.defaults = suite; loading.reading = .loading
        render(DropdownView(model: loading, height: DropdownView.height), ap, shot("dropdown-loading"))
        let failed = AppModel(); failed.defaults = suite; failed.reading = .failed("i-dream status --json did not finish in 25 s")
        render(DropdownView(model: failed, height: DropdownView.height), ap, shot("dropdown-failed"))
        let gone = AppModel(); gone.defaults = suite; gone.reading = .unavailable("the i-dream CLI is not installed (looked in ~/.local/bin, ~/.cargo/bin, /opt/homebrew/bin)")
        render(DropdownView(model: gone, height: DropdownView.height), ap, shot("dropdown-unavailable"))

        // The outcome check: running with no earlier answer, and failed.
        // Built with no outcome document, as the first read is before the check answers.
        func withoutVerify() -> AppModel {
            let m = model(status, reader)
            m.record = RecordBuilder.build(status: status, reader: reader, now: Date(), fetchedAt: Date(), lastLook: m.lastLook, verify: nil)
            return m
        }
        let checking = withoutVerify(); checking.verifying = true
        render(DropdownView(model: checking), ap, shot("dropdown-checking"))
        let broke = withoutVerify()
        broke.verifyError = "the outcome check did not finish in 25 s"
        render(DropdownView(model: broke), ap, shot("dropdown-verify-failed"))

        // A job being started, with the footer line on it.
        let jb = model(status, reader)
        if let j = jb.record?.jobs.first {
            jb.jobBusy[j.name] = "Starting \(j.title.lowercased())"
            jb.help.text = "Starting \(j.title.lowercased())"
            render(DropdownView(model: jb, height: DropdownView.height), ap, shot("dropdown-job-busy"))
        }

        // The footer line over the things it explains.
        let ago = absoluteTime(Date().addingTimeInterval(-11 * 3600))
        for (name, text) in [("hint-age", "Last ran \(ago)"), ("hint-disabled", "Answer the question below first"),
                             ("hint-strip", "Nudges that matched in 7 days (opens Landing)"), ("hint-read", "Read from the CLI at \(ago)")] {
            let h = model(status, reader); h.help.text = text
            render(DropdownView(model: h, height: DropdownView.height), ap, shot(name))
        }

    }

    static func describe(_ s: Scope) -> String {
        switch s {
        case .none: "unscoped"
        case .source(let n): "scoped to source \(n)"
        case .sourceState(let h): "filtered to \(h.word)"
        case .pattern(let id): "scoped to pattern \(id)"
        case .run(let w): "scoped to run \(w)"
        case .cluster(let c): "scoped to cluster \(c)"
        case .slug(let s): "scoped to slug \(s)"
        case .landingGroup(let g): "filtered to \(g)"
        case .item(let id): "opened at \(id)"
        }
    }

    static func scopeHolds(_ m: AppModel, _ d: Dive) -> Bool {
        switch d.scope {
        case .none: true
        case .source(let n): m.ledger.expanded == n
        case .sourceState(let h): m.ledger.states == [h]
        case .pattern(let id): m.patterns.focus == id
        case .run(let w): w.isEmpty || m.reader.run == w
        case .cluster(let c): m.reader.expanded == c
        case .slug(let s): m.landing.focus == s
        case .landingGroup(let g): m.landing.groups == [g] && !m.landingEffects().isEmpty
        case .item(let id): m.lists[d.pane]?.expanded == id && m.listRows(d.pane).contains { $0.id == id }
        }
    }


    // MARK: rendering

    static func render<V: View>(_ view: V, _ ap: NSAppearance, _ url: URL, width: CGFloat? = nil) {
        let scheme: ColorScheme = ap.name == .darkAqua ? .dark : .light
        let w0 = width ?? DropdownView.width
        // Lay the view out at its ideal height for this width: flexible lenses
        // would otherwise grow to fill whatever height the measurement offers.
        let inner = view.environment(\.colorScheme, scheme).frame(width: w0).fixedSize(horizontal: false, vertical: true)
        let sized = inner.frame(maxHeight: .infinity, alignment: .top).background(w0 > 500 ? P.win : P.bg)
        let host = NSHostingView(rootView: sized)
        host.sizingOptions = []
        host.appearance = ap
        let w = width ?? DropdownView.width
        host.frame = NSRect(x: 0, y: 0, width: w, height: 400)
        // Measure the height the content wants at this width, then lay out once.
        let fit = NSHostingController(rootView: inner)
        let h = min(8000, max(24, fit.sizeThatFits(in: CGSize(width: w, height: 100_000)).height))
        host.frame = NSRect(x: 0, y: 0, width: w, height: h)
        let win = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        win.appearance = ap
        win.contentView = host
        host.layoutSubtreeIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(0.3))
        ap.performAsCurrentDrawingAppearance {
            guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { return }
            host.cacheDisplay(in: host.bounds, to: rep)
            try? rep.representation(using: .png, properties: [:])?.write(to: url)
        }
        win.contentView = nil
    }

    /// The status item drawn the way the menu bar draws it: an NSButton with
    /// the template glyph and the same attributed title, on a bar-coloured strip.
    static func renderStatusItem(_ r: Record?, _ reading: ReadingState, _ ap: NSAppearance, _ url: URL) {
        let dark = ap.name == .darkAqua
        let strip = NSView(frame: NSRect(x: 0, y: 0, width: 220, height: 24))
        strip.wantsLayer = true
        strip.layer?.backgroundColor = (dark ? NSColor(white: 0.16, alpha: 1) : NSColor(white: 0.92, alpha: 1)).cgColor
        strip.appearance = ap
        let b = NSButton(frame: NSRect(x: 8, y: 0, width: 200, height: 24))
        b.isBordered = false
        b.image = StatusFace.glyph
        b.imagePosition = .imageLeading
        b.attributedTitle = StatusFace.title(r, reading: reading)
        b.contentTintColor = .labelColor
        b.alignment = .left
        b.sizeToFit()
        b.frame.origin = NSPoint(x: 8, y: (24 - b.frame.height) / 2)
        strip.addSubview(b)
        let win = NSWindow(contentRect: strip.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        win.appearance = ap
        win.contentView = strip
        strip.layoutSubtreeIfNeeded()
        ap.performAsCurrentDrawingAppearance {
            guard let rep = strip.bitmapImageRepForCachingDisplay(in: strip.bounds) else { return }
            strip.cacheDisplay(in: strip.bounds, to: rep)
            try? rep.representation(using: .png, properties: [:])?.write(to: url)
        }
    }
}
