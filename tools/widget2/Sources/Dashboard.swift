import SwiftUI

/// The dashboard window: a sidebar of five places plus Settings, and the
/// selected place. Flow is where the owner situates; Ledger, Patterns,
/// Reader and Landing are where they work, each in the same five slots:
/// highlights, search, filters, table, detail.
struct DashboardView: View {
    @ObservedObject var model: AppModel
    @ObservedObject var help: HoverHelp
    /// The probe lays the pane out at its full height instead of scrolling,
    /// so one PNG shows the whole pane.
    var fullHeight = false

    init(model: AppModel, fullHeight: Bool = false) { self.model = model; self.help = model.help; self.fullHeight = fullHeight }

    var body: some View {
        HStack(spacing: 0) {
            sidebar
            VStack(spacing: 0) {
                if fullHeight { content } else { ScrollView { content } }
                statusLine
            }
            // Live, the window's backdrop is the system's translucent material;
            // the probe renders offscreen, where that draws nothing, so it keeps P.win.
            .background(fullHeight ? AnyView(P.win) : AnyView(VisualEffect(material: .underWindowBackground).ignoresSafeArea()))
        }
        .fixedSize(horizontal: false, vertical: fullHeight)
        .background(fullHeight ? AnyView(P.win) : AnyView(Color.clear))
        .overlay(alignment: .top) {
            if model.globalSearch.open {
                ZStack(alignment: .top) {
                    Color.black.opacity(0.25).onTapGesture { model.globalSearch.open = false }
                    SearchPanel(model: model).padding(.top, 48)
                }
            }
        }
        .id(model.scaleToken)
    }

    private var content: some View {
                    Group {
                        if let r = model.record {
                            switch model.pane {
                            case .flow: FlowPane(model: model, r: r)
                            case .ledger: LedgerPane(model: model, r: r)
                            case .patterns: PatternsPane(model: model, r: r)
                            case .reader: ReaderPane(model: model, r: r)
                            case .landing: LandingPane(model: model, r: r)
                            case .changes: ChangesPane(model: model, r: r)
                            case .proposals, .hints, .intentions, .insights, .sessions, .evidence, .gates, .runs: ListPane(model: model, pane: model.pane, r: r)
                            case .settings: SettingsPane(model: model)
                            }
                        } else {
                            DashboardEmpty(model: model)
                        }
                    }
                    .padding(.horizontal, 18).padding(.vertical, 14)
                    .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 2) {
            header
            searchButton.padding(.bottom, 6)
            ForEach([Pane.flow, .ledger, .patterns, .reader, .landing]) { p in navItem(p) }
            SectionLabel(text: "lists").padding(.horizontal, 6).padding(.top, 10)
            navItem(.changes)
            ForEach(Pane.lists) { p in navItem(p) }
            Spacer()
            if let r = model.record {
                SectionLabel(text: "last 7 days").padding(.horizontal, 6)
                Hypnogram(marks: r.cycles, now: r.now, compact: true, onSelect: { _ in model.pane = .flow }, help: help)
                    .frame(height: 44)
                    .background(RoundedRectangle(cornerRadius: 6).fill(P.card))
                    .padding(.horizontal, 4).padding(.bottom, 6)
                    .onHover { help.text = $0 ? "Cycles of the last 7 days (opens Flow)" : "" }
            }
            SidebarPrefs(model: model, help: help).padding(.bottom, 6)
            navItem(.settings)
        }
        .padding(.horizontal, 8).padding(.vertical, 12)
        .frame(width: 184)
        .background(fullHeight ? AnyView(P.side) : AnyView(VisualEffect(material: .sidebar).ignoresSafeArea()))
    }

    /// Whose window this is: the app icon, name and version, so the sidebar
    /// does not open on a bare list. Not a button.
    private var header: some View {
        HStack(spacing: 9) {
            Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 30, height: 30)
            VStack(alignment: .leading, spacing: 1) {
                Text("i-dream").font(F.body.weight(.semibold)).foregroundStyle(P.fg)
                Text("v\(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "")")
                    .font(F.meta).foregroundStyle(P.fg3).lineLimit(1)
            }
            Spacer(minLength: 0)
        }
        .padding(8)
        .background(RoundedRectangle(cornerRadius: 9).fill(P.fg.opacity(0.06)))
        .overlay(RoundedRectangle(cornerRadius: 9).stroke(P.fg.opacity(0.08)))
        .padding(.top, fullHeight ? 0 : 26)   // clears the window buttons in the see-through title bar
        .padding(.bottom, 8)
    }

    /// The search, findable without knowing its keys; shows the last query.
    private var searchButton: some View {
        Button { model.openSearch() } label: {
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass").font(.system(size: 11)).foregroundStyle(P.fg3)
                Text(lastSearch.isEmpty ? "Search  ⌘F" : lastSearch).font(F.meta)
                    .foregroundStyle(lastSearch.isEmpty ? P.fg3 : P.fg2).lineLimit(1)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 8).padding(.vertical, 5)
            .background(RoundedRectangle(cornerRadius: 6).fill(P.fg.opacity(0.06)))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focusEffectDisabled()
        .help(lastSearch.isEmpty ? "Search everything (⌘F)" : "Search everything, last: \(lastSearch) (⌘F)")
    }

    private var lastSearch: String {
        model.globalSearch.query.isEmpty ? (model.defaults.string(forKey: AppModel.savedQueryKey) ?? "") : model.globalSearch.query
    }

    private func navItem(_ p: Pane) -> some View {
        Button { model.pane = p } label: {
            HStack(spacing: 8) {
                Image(systemName: p.icon).font(.system(size: 12)).frame(width: 16)
                Text(p.title).font(F.body.weight(model.pane == p ? .semibold : .regular))
                Spacer()
                if let s = attention(p) { Dot(color: P.sev(s), size: 6).help(attentionPhrase(p)).accessibilityLabel(attentionPhrase(p)) }
            }
            .foregroundStyle(model.pane == p ? P.fg : P.fg2)
            .padding(.horizontal, 10).padding(.vertical, 6)
            .background(RoundedRectangle(cornerRadius: 6).fill(model.pane == p ? P.sel : Color.clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        // The selected place is already highlighted; a focus ring here reads as a second selection.
        .focusEffectDisabled()
        .help(Pane.work.firstIndex(of: p).map { "\(p.title) (⌘\($0 + 1))" } ?? p.title)
    }

    /// What a sidebar dot counts, in words.
    private func attentionPhrase(_ p: Pane) -> String {
        guard let r = model.record else { return "" }
        switch p {
        case .ledger: return !r.dead.isEmpty ? plural(r.dead.count, "dead source") : "\(plural(r.count(.stale), "stale source"))"
        case .reader: return "\(plural(r.awaitingItems, "item")) waiting on you"
        case .landing: return plural(r.effects.filter(\.gateCandidate).count, "gate candidate")
        case .changes: return plural(r.since.unseen.count, "unseen change")
        default: return ""
        }
    }

    /// A dot beside a place only when something there is not green.
    private func attention(_ p: Pane) -> Sev? {
        guard let r = model.record else { return nil }
        switch p {
        case .ledger: return !r.dead.isEmpty ? .bad : r.count(.stale) > 0 ? .warn : nil
        case .reader: return r.awaitingItems > 0 ? .wait : nil
        case .landing: return r.effects.contains { $0.gateCandidate } ? .wait : nil
        case .changes: return r.since.unseen.isEmpty ? nil : .wait
        default: return nil
        }
    }

    private var statusLine: some View {
        HStack(spacing: 10) {
            Text(help.text.isEmpty ? keyHint : help.text).font(F.meta).foregroundStyle(P.fg3)
                .fixedSize(horizontal: false, vertical: true)
            Spacer()
            if model.verifying {
                Busy(text: "Checking outcomes", color: P.fg3)
            } else if let why = model.verifyError {
                Button { model.refreshVerifyIfDue(force: true) } label: {
                    Text("Outcome checks did not run, try again").font(F.meta).foregroundStyle(P.amber)
                }
                .buttonStyle(.plain).help(why)
            }
            switch model.reading {
            case .fresh(let at): Text("read \(ageText(Date().timeIntervalSince(at))) ago").font(F.meta).foregroundStyle(P.fg3)
                .help("Read from the CLI at \(absoluteTime(at))")
            case .stale(let at, let why): Text("as of \(ageText(Date().timeIntervalSince(at))): \(why)").font(F.meta).foregroundStyle(P.amber)
                .help("Last good read at \(absoluteTime(at))")
            default: EmptyView()
            }
        }
        .padding(.horizontal, 14).padding(.vertical, 6)
        .overlay(alignment: .top) { Rectangle().fill(P.hair).frame(height: 0.5) }
    }

    private var keyHint: String {
        switch model.pane {
        case .ledger, .patterns, .reader, .landing: "j k move · return opens · esc backs out · / search this pane · ⌘F search everything · f first filter · ⌘1–5 panes"
        case .flow: "j k move between cycles · return loads one · esc clears the range · ⌘F search everything · ⌘1–5 panes"
        case .changes: "click a change to open where it happened · ⌘F search everything"
        case .proposals, .hints, .intentions, .insights, .sessions, .evidence, .gates, .runs: "j k move · return opens · esc backs out · / search this list · f first chip · ⌘[ back · ⌘F search everything"
        case .settings: ""
        }
    }
}

// MARK: - Sidebar size and appearance

/// Size and appearance as two rows of icons in the sidebar: an icon names the
/// row, icon buttons pick the value. Writes the same keys as Settings.
struct SidebarPrefs: View {
    @ObservedObject var model: AppModel
    @ObservedObject var help: HoverHelp
    @AppStorage("ui.scale") private var scale = "S"
    @AppStorage("ui.appearance") private var appearance = "system"

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            // One "A" glyph drawn at three sizes, so the buttons read as small, medium, large.
            row("textformat.size", "Size", [
                ("textformat.alt", "S", "Small", 9),
                ("textformat.alt", "M", "Medium", 12),
                ("textformat.alt", "L", "Large", 15),
            ], selection: scale) { scale = $0; model.scaleToken += 1 }
            row("circle.lefthalf.filled", "Appearance", [
                ("desktopcomputer", "system", "Follow the system", 12),
                ("moon.fill", "dark", "Dark", 12),
                ("sun.max.fill", "light", "Light", 12),
            ], selection: appearance) { appearance = $0; applyAppearance($0) }
        }
        .padding(.horizontal, 6)
    }

    private func row(_ icon: String, _ name: String, _ options: [(String, String, String, CGFloat)],
                     selection: String, _ pick: @escaping (String) -> Void) -> some View {
        HStack(spacing: 6) {
            Image(systemName: icon).font(.system(size: 12)).foregroundStyle(P.fg3).frame(width: 18)
                .help(name)
            HStack(spacing: 2) {
                ForEach(options, id: \.1) { glyph, value, label, pt in
                    let on = selection == value
                    Button { pick(value) } label: {
                        Image(systemName: glyph).font(.system(size: pt))
                            .foregroundStyle(on ? P.fg : P.fg2)
                            .frame(maxWidth: .infinity).frame(height: 24)
                            .background(RoundedRectangle(cornerRadius: 5).fill(on ? P.sel : Color.clear))
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .focusEffectDisabled()
                    .help("\(name): \(label)")
                    .accessibilityLabel("\(name) \(label)")
                }
            }
            .padding(2)
            .background(RoundedRectangle(cornerRadius: 7).fill(P.card))
        }
    }
}

// MARK: - Pane header

struct PaneHeader: View {
    var pane: Pane
    /// A live line (counts, what changed) shown in place of the pane's fixed one.
    var status: String? = nil
    /// Live detail added after the pane's longer explanation.
    var note: String? = nil
    @State private var open = false
    @Environment(\.termsOpen) private var forced
    var body: some View {
        let showing = open || forced
        let about = Copy.about(pane)
        let more = [about.more, note].compactMap { $0 }.joined(separator: " ")
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 8) {
                Image(systemName: pane.icon).font(.system(size: 14)).foregroundStyle(P.fg2)
                Text(pane.title).font(F.head).foregroundStyle(P.fg)
                Button { open.toggle() } label: {
                    Label(showing ? "hide" : "about this view", systemImage: "questionmark.circle")
                        .font(F.meta).foregroundStyle(P.blue)
                }
                .buttonStyle(.plain).focusEffectDisabled()
            }
            let line = status ?? about.line
            if !line.isEmpty {
                Text(line).font(F.meta).foregroundStyle(P.fg2).lineLimit(status == nil ? 1 : 2).truncationMode(.tail).help(line)
            }
            if showing {
                VStack(alignment: .leading, spacing: 3) {
                    if !more.isEmpty {
                        Text(more).font(F.meta).foregroundStyle(P.fg).fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: 640, alignment: .leading).padding(.bottom, 6)
                    }
                    ForEach(Glossary.terms(pane), id: \.0) { term, meaning in
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Text(term).font(F.meta.weight(.semibold)).foregroundStyle(P.fg).frame(width: 150, alignment: .leading)
                            Text(meaning).font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .padding(10).background(RoundedRectangle(cornerRadius: 7).fill(P.card)).padding(.top, 6)
            }
        }
        .padding(.bottom, 10)
    }
}

/// The search slot every Work pane carries; `/` focuses it.
struct SearchField: View {
    @Binding var text: String
    var prompt: String
    var token: Int
    @FocusState private var focused: Bool
    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass").font(.system(size: 11)).foregroundStyle(P.fg3)
            TextField(prompt, text: $text).textFieldStyle(.plain).font(F.body).focused($focused)
                .onExitCommand { focused = false }
            Text("/").font(F.mono).foregroundStyle(P.fg3)
                .padding(.horizontal, 4).overlay(RoundedRectangle(cornerRadius: 3).stroke(P.hair, lineWidth: 0.5))
                .help("Focus search (/)")
        }
        .padding(.horizontal, 9).padding(.vertical, 5)
        .frame(width: 300)
        .background(RoundedRectangle(cornerRadius: 7).fill(P.card))
        .overlay(RoundedRectangle(cornerRadius: 7).stroke(focused ? P.blue : P.hair, lineWidth: 0.5))
        .onChange(of: token) { _, _ in focused = true }
    }
}

// MARK: - Flow

struct FlowPane: View {
    @ObservedObject var model: AppModel
    var r: Record

    private var inRange: (Date) -> Bool {
        let range = model.flow.range
        return { d in range.map { $0.contains(d) } ?? (d >= r.now.addingTimeInterval(-7 * 86400)) }
    }

    var body: some View {
        let cycles = r.cycles.filter { $0.kind == "cycle" && inRange($0.at) }
        let journal = r.cycles.filter { $0.kind == "cycle" }
        VStack(alignment: .leading, spacing: 12) {
            PaneHeader(pane: .flow, status: sinceSentence + (model.flow.range == nil ? "" : " Showing \(rangeText). Esc clears the range."))
            VStack(alignment: .leading, spacing: 4) {
                Hypnogram(marks: r.cycles, now: r.now, selected: model.flow.cycle, range: model.flow.range,
                          onSelect: { m in model.flow.cycle = m.id; model.flow.selected = r.cycles.firstIndex { $0.id == m.id } ?? 0 },
                          onRange: { model.flow.range = $0 }, help: model.help)
                    .frame(height: 150)
                    .background(RoundedRectangle(cornerRadius: 10).fill(P.card))
                    .overlay(RoundedRectangle(cornerRadius: 10).stroke(P.hair, lineWidth: 0.5))
                Text(lensCaption(journal)).font(F.meta).foregroundStyle(P.fg3)
            }
            stages(cycles)
            HStack(alignment: .top, spacing: 12) {
                cycleLog.frame(maxWidth: .infinity, alignment: .leading)
                chain.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private var rangeText: String {
        guard let rg = model.flow.range else { return "" }
        let f = DateFormatter(); f.dateFormat = "EEE HH:mm"
        return "\(f.string(from: rg.lowerBound)) to \(f.string(from: rg.upperBound))"
    }

    private var sinceSentence: String {
        let s = r.since
        if s.first { return "First look: nothing to compare yet." }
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

    private func lensCaption(_ cycles: [CycleMark]) -> String {
        let week = cycles.filter { $0.at >= r.now.addingTimeInterval(-7 * 86400) }
        let prod = week.filter(\.produced).count
        let idle = r.idleNow ? " · the latest cycle, \(ageText(r.lastCycle.map { r.now.timeIntervalSince($0) })) ago, was idle" : ""
        return "\(plural(week.count, "full cycle")) in 7 days, \(prod) productive\(idle) · teal marks are reader runs · grey marks ran and produced nothing"
    }

    private func stages(_ cycles: [CycleMark]) -> some View {
        let journal = cycles
        let extracted = r.flowSum(\.patterns, in: inRange)
        let linked = r.flowSum(\.associations, in: inRange)
        let runsIn = r.runs.filter { parseDate($0.at).map(inRange) ?? false }
        let findingsIn = r.findings.filter { f in runsIn.contains { $0.week == f.week } }
        let filedIn = runsIn.flatMap(\.items).count
        let landedIn = r.armed.filter { parseDate($0.ts).map(inRange) ?? false }
        return LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: 7), alignment: .leading, spacing: 8) {
            stage("antenna.radiowaves.left.and.right", "Signals", r.sources.count, "sources",
                  age: r.sources.compactMap(\.writtenAge).min(), tip: "newest write",
                  ["\(r.eventsTotal.formatted()) events, 28-day window", "\(r.count(.fresh)) fresh · \(r.count(.stale)) stale · \(r.dead.count) dead", "not ranged: a window, not a time series"],
                  Dive(pane: .ledger))
            stage("sparkles", "Patterns", extracted, "extracted",
                  age: r.lastProductive.map { r.now.timeIntervalSince($0) }, tip: "last productive cycle",
                  ["\(r.patternTotal) in the store", "\(r.patterns.filter { $0.trend == "worsening" }.count) worsening this week", "from \(plural(journal.count, "cycle")) in range"],
                  Dive(pane: .patterns))
            stage("point.3.connected.trianglepath.dotted", "Associations", linked, "found",
                  age: r.lastProductive.map { r.now.timeIntervalSince($0) }, tip: "last productive cycle",
                  ["\(r.associations.count) live links", "\(r.patterns.filter { $0.links.isEmpty }.count) drawn patterns unlinked"],
                  Dive(pane: .patterns))
            stage("text.magnifyingglass", "Findings", findingsIn.count, "named",
                  age: r.reconAt.map { r.now.timeIntervalSince($0) }, tip: "latest daily recon",
                  ["\(r.reconClusters.count) clusters in the latest recon", "\(r.noiseNamed) named as noise", "\(plural(runsIn.count, "weekly run")) in range"],
                  Dive(pane: .reader))
            stage("tray.and.arrow.down", "Filed", filedIn, "on a page",
                  age: parseDate(r.runs.first?.at).map { r.now.timeIntervalSince($0) }, tip: "latest weekly run",
                  ["items the weekly run put on a page for you", "\(r.filed.count) filed as proposals from your answers" + (r.filed.isEmpty ? "" : ": " + r.filedStatusLine), "\(r.awaitingItems) still waiting on you"],
                  Dive(pane: .reader))
            stage("lock.shield", "Landed", landedIn.count, "armed",
                  age: r.armed.compactMap { parseDate($0.ts) }.max().map { r.now.timeIntervalSince($0) }, tip: "latest gate armed",
                  ["gates armed from your answers", "\(r.interventions.live) live nudges overall"],
                  Dive(pane: .landing))
            stage("ruler", "Effect", r.effects.filter { $0.delta != 0 }.count, "moved, not measured",
                  age: nil, tip: nil, [r.recordingShort, "a real measure waits on the before/after design"],
                  Dive(pane: .landing))
        }
    }

    private func stage(_ icon: String, _ name: String, _ n: Int, _ noun: String, age: TimeInterval?, tip: String?, _ lines: [String], _ d: Dive) -> some View {
        Button { model.open(d) } label: {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 4) {
                    Image(systemName: icon).font(.system(size: 10)).foregroundStyle(P.fg3)
                    SectionLabel(text: name).fixedSize()
                }
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text("\(n)").font(F.big).foregroundStyle(P.fg)
                    Text(noun).font(F.meta).foregroundStyle(P.fg2)
                    Spacer(minLength: 0)
                    if age != nil { AgeText(age: age, now: r.now, tip: tip) }
                }
                ForEach(lines, id: \.self) { l in
                    Text(l).font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true)
                }
            }
            .frame(maxWidth: .infinity, minHeight: 112, alignment: .topLeading)
            .card()
        }
        .buttonStyle(.plain)
        .help("Open \(d.pane.title)")
    }

    private var cycleLog: some View {
        let sel = r.cycles.first { $0.id == model.flow.cycle } ?? r.cycles.last
        let f = DateFormatter(); f.dateFormat = "EEE d MMM HH:mm"
        return VStack(alignment: .leading, spacing: 4) {
            SectionLabel(text: model.flow.cycle == nil ? "the latest cycle, in words" : "the cycle you picked")
            if let c = sel {
                HStack(spacing: 6) {
                    Image(systemName: c.kind == "reader" ? "text.magnifyingglass" : "moon.zzz").font(.system(size: 11)).foregroundStyle(P.fg2)
                    Text("\(c.kind == "reader" ? "reader run" : c.kind == "consolidation" ? "idle consolidation" : "cycle \(c.id.prefix(8))") · \(f.string(from: c.at))")
                        .font(F.body.weight(.semibold))
                    Spacer()
                    Dot(color: c.produced ? P.green : P.fg3)
                    Text(c.produced ? "produced" : "idle").font(F.meta).foregroundStyle(P.fg2)
                }
                // Each line is "label   value"; the gap marks where the label ends.
                Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 12, verticalSpacing: 2) {
                    ForEach(c.lines, id: \.self) { l in
                        let cut = l.range(of: "  ")
                        GridRow {
                            Text(cut.map { String(l[..<$0.lowerBound]) } ?? "").font(F.meta).foregroundStyle(P.fg3)
                            Text(cut.map { String(l[$0.upperBound...]).trimmingCharacters(in: .whitespaces) } ?? l)
                                .font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                if let d = c.dive {
                    Button("Open this run in Reader") { model.open(d) }.buttonStyle(.plain).font(F.meta).foregroundStyle(P.blue)
                }
            } else {
                Text("no cycle in the journal's window").font(F.meta).foregroundStyle(P.fg3)
            }
        }
        .card()
    }

    private var chain: some View {
        VStack(alignment: .leading, spacing: 4) {
            SectionLabel(text: "the landing chain: finding, where it went, what moved")
            ForEach(r.findings.prefix(6)) { f in ChainRow(model: model, r: r, f: f, compact: true) }
            if r.findings.isEmpty { Text("no named findings yet").font(F.meta).foregroundStyle(P.fg3) }
            if r.findings.count > 6 {
                Button("All \(r.findings.count) in Landing") { model.open(Dive(pane: .landing)) }.buttonStyle(.plain).font(F.meta).foregroundStyle(P.blue)
            }
        }
        .card()
    }
}

extension Record {
    /// Sum a journal field over the cycles a range admits.
    func flowSum(_ field: KeyPath<StatusCycleFields, Int>, in admit: (Date) -> Bool) -> Int {
        cycleFields.filter { admit($0.at) }.map { $0[keyPath: field] }.reduce(0, +)
    }
}

/// One chain row: a finding, where it landed, and the effect on its slug.
/// Each node opens its own entity.
struct ChainRow: View {
    @ObservedObject var model: AppModel
    var r: Record
    var f: Finding
    var compact = false

    var body: some View {
        let effect = r.effects.first { $0.slug == f.key }
        HStack(alignment: .top, spacing: 6) {
            node(findingIcon(f.kind), f.title, "\(f.kind) · \(f.week)", color: P.fg) { model.open(Dive(pane: .reader, scope: .cluster(f.cluster))) }
            Image(systemName: "arrow.right").font(.system(size: 9)).foregroundStyle(P.fg3).padding(.top, 4)
            landingNode
            Image(systemName: "arrow.right").font(.system(size: 9)).foregroundStyle(P.fg3).padding(.top, 4)
            if let e = effect {
                node(e.delta > 0 ? "arrow.up.right" : e.delta < 0 ? "arrow.down.right" : "arrow.right",
                     "\(e.delta > 0 ? "+" : "")\(e.delta) this week",
                     "\(e.last7) vs \(e.prior7), " + (e.landing != nil ? "credited" : e.recentLanding != nil ? "too soon to credit" : "unattributed"),
                     color: e.landing == nil ? P.fg3 : (e.delta < 0 ? P.green : P.amber)) {
                    model.open(Dive(pane: .landing, scope: .slug(e.slug)))
                }
            } else {
                VStack(alignment: .leading, spacing: 1) {
                    Text("no slug to measure").font(F.meta).foregroundStyle(P.fg3)
                    Text(f.key.map { "joined on \($0)" } ?? "").font(F.meta).foregroundStyle(P.fg3).fixedSize(horizontal: false, vertical: true)
                }.frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, 2)
            }
        }
        .padding(.vertical, 3)
        .overlay(alignment: .bottom) { Rectangle().fill(P.hair).frame(height: 0.5) }
    }

    @ViewBuilder private var landingNode: some View {
        if let o = f.outcome {
            node(landingIcon(o), landingWord(o, status: f.proposalStatus), "answered on \(f.pageSlug ?? "the page")",
                 color: P.sev(landingSev(o, status: f.proposalStatus))) { model.open(Dive(pane: .landing)) }
        } else if f.awaiting, let url = f.pageURL {
            node("person.crop.circle.badge.exclamationmark", "awaiting you", "on \(f.pageSlug ?? "the page"), opens it", color: P.amber) { model.openURL(url) }
        } else {
            node("circle.dashed", "not landed", f.pageSlug == nil ? "not put on a page" : "page closed", color: P.fg3) { model.open(Dive(pane: .reader, scope: .cluster(f.cluster))) }
        }
    }

    private func node(_ icon: String, _ title: String, _ sub: String, color: Color, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 5) {
                Image(systemName: icon).font(.system(size: 10)).foregroundStyle(color).padding(.top, 2)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title).font(F.meta).foregroundStyle(P.fg).fixedSize(horizontal: false, vertical: true)
                    Text(sub).font(F.meta).foregroundStyle(P.fg3).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            .padding(4)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

// MARK: - Before there is a record

/// What the dashboard shows until the first read lands: nothing for the first
/// second (the read takes about 0.15 s), then the pane's own header over grey
/// bars where the numbers will be. A read that failed or found no CLI says what
/// to do next.
struct DashboardEmpty: View {
    @ObservedObject var model: AppModel
    var body: some View {
        switch model.reading {
        case .loading, .fresh, .stale: loading
        case .failed(let why):
            VStack(alignment: .leading, spacing: 8) {
                Label(why, systemImage: "xmark.octagon").font(F.body).foregroundStyle(P.red).fixedSize(horizontal: false, vertical: true)
                Button("Try again") { model.refresh() }.font(F.meta)
            }.padding(30)
        case .unavailable(let why):
            VStack(alignment: .leading, spacing: 6) {
                Label(why, systemImage: "minus.circle").font(F.body).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true)
                Text("Install i-dream, then reopen this window").font(F.meta).foregroundStyle(P.fg3)
            }.padding(30)
        }
    }

    private var loading: some View {
        VStack(alignment: .leading, spacing: 12) {
            PaneHeader(pane: model.pane)
            SkeletonBar(width: nil, height: 120).frame(maxWidth: .infinity)
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: 4), alignment: .leading, spacing: 8) {
                ForEach(0..<8, id: \.self) { _ in
                    VStack(alignment: .leading, spacing: 8) {
                        SkeletonBar(width: 70, height: 8)
                        SkeletonBar(width: 40, height: 18)
                        SkeletonBar(width: nil, height: 8)
                        SkeletonBar(width: 110, height: 8)
                    }
                    .frame(maxWidth: .infinity, minHeight: 100, alignment: .topLeading).card()
                }
            }
            Busy(text: "Reading status", color: P.fg3)
        }
        .afterDelay(1)
    }
}
