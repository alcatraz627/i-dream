import SwiftUI

// The Lists group: one home for every kind of item the panes only mention,
// each a searchable list whose rows open to show everything the item points at.

/// What each list shows: the index kinds it holds, its columns, and the
/// column its filter chips are made from.
struct ListSpec {
    var kinds: [String]
    var columns: [String]
    var chipColumn: String?

    static func of(_ p: Pane) -> ListSpec? {
        switch p {
        case .proposals: ListSpec(kinds: ["proposal"], columns: ["status", "category", "finding"], chipColumn: "status")
        case .hints: ListSpec(kinds: ["hint", "nudge"], columns: ["state", "sessions", "cited", "promoted by"], chipColumn: "state")
        case .intentions: ListSpec(kinds: ["intention"], columns: ["shown to", "votes", "cited", "fires"], chipColumn: nil)
        case .insights: ListSpec(kinds: ["insight"], columns: ["confidence", "cited", "intention"], chipColumn: nil)
        case .sessions: ListSpec(kinds: ["session"], columns: ["shown", "cited", "corrections", "votes"], chipColumn: nil)
        case .evidence: ListSpec(kinds: ["evidence"], columns: ["domain", "by"], chipColumn: "domain")
        case .runs: ListSpec(kinds: ["run", "cycle"], columns: ["job", "outcome", "exit"], chipColumn: "outcome")
        case .gates: ListSpec(kinds: ["gate"], columns: ["week"], chipColumn: nil)
        default: nil
        }
    }

    /// The list that is the home of an index kind, if any.
    static func pane(for kind: String) -> Pane? {
        Pane.lists.first { of($0)?.kinds.contains(kind) == true }
    }
}

/// One list's search, chip, selection and open row.
struct ListState: Equatable {
    var search = ""
    var chip: String?
    var selected = 0
    var expanded: String?
}

extension Pane {
    static let lists: [Pane] = [.proposals, .hints, .intentions, .insights, .sessions, .evidence, .gates, .runs]
    /// The five work panes, in sidebar order; ⌘1 to ⌘5 open them.
    static let work: [Pane] = [.flow, .ledger, .patterns, .reader, .landing]
}

extension AppModel {
    /// The rows a list shows: its kinds, filtered by search and chip, newest first.
    func listRows(_ p: Pane) -> [IndexEntry] {
        guard let spec = ListSpec.of(p), let doc = index else { return [] }
        let st = lists[p] ?? ListState()
        let words = st.search.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
        return doc.entries
            .filter { spec.kinds.contains($0.kind) }
            .filter { e in st.chip.map { c in spec.chipColumn.map { e.fields?[$0] ?? "?" } == c } ?? true }
            .filter { e in let h = e.haystack; return words.allSatisfy { h.contains($0) } }
            .sorted { ($0.at ?? "") > ($1.at ?? "") }
    }

    func list(_ p: Pane) -> Binding<ListState> {
        Binding(get: { self.lists[p] ?? ListState() }, set: { self.lists[p] = $0 })
    }

    /// Open whatever an id names: its home pane, its list row, or the search's
    /// detail card for a kind with no home yet. An id the index does not know
    /// becomes a search for it.
    @discardableResult
    func openId(_ raw: String) -> Bool {
        guard let doc = index, let e = Self.resolve(raw, in: doc) else {
            globalSearch = GlobalSearch(open: true, query: raw)
            loadIndex()
            return false
        }
        if let d = home(e) {
            globalSearch.open = false
            open(d)
        } else {
            globalSearch = GlobalSearch(open: true, query: "", detail: e)
        }
        return true
    }

    /// The entry an id names. Ids are unique within a kind, not across kinds,
    /// so the kinds with a home win over those without.
    static func resolve(_ id: String, in doc: IndexDoc) -> IndexEntry? {
        let hits = (doc.byId[id] ?? []).map { doc.entries[$0] }
        let order = ["finding", "pattern", "slug", "source", "proposal", "hint", "nudge", "insight", "intention", "gate",
                     "session", "evidence", "association", "run", "cycle", "job"]
        return hits.min { (order.firstIndex(of: $0.kind) ?? 99) < (order.firstIndex(of: $1.kind) ?? 99) }
    }

    /// Flip a hint or nudge, then re-read the index so the row shows its new state.
    func flipIntervention(_ id: String, promote: Bool) {
        guard !flipBusy.contains(id) else { return }
        flipBusy.insert(id)
        flipNote = nil
        let args = ["promotions", promote ? "--promote" : "--demote", id]
        let run = runCLI
        DispatchQueue.global(qos: .userInitiated).async {
            let (ok, out) = run(args)
            DispatchQueue.main.async {
                self.flipBusy.remove(id)
                self.flipNote = (id, ok ? out.trimmingCharacters(in: .whitespacesAndNewlines) : "could not flip: \(out)", !ok || out.contains("✗"))
                self.loadIndex(force: true)
            }
        }
    }

    /// Back: the place before the last jump, ⌘[.
    func goBack() {
        // An open search or card is the most recent place: step out of it first.
        if globalSearch.open {
            if globalSearch.detail != nil, let prev = globalSearch.trail.popLast() { globalSearch.detail = prev }
            // A card opened from a chip has no search behind it: close the panel.
            else if globalSearch.detail != nil, !globalSearch.query.isEmpty { globalSearch.detail = nil }
            else { globalSearch = GlobalSearch() }
            return
        }
        guard let prev = history.popLast() else { return }
        restoring = true
        pane = prev.pane
        if let st = prev.list { lists[prev.pane] = st }
        restoring = false
    }

    /// The rows a list draws: the opened row first when the cap would hide it,
    /// then the first rows up to the cap.
    func visibleRows(_ p: Pane) -> [IndexEntry] {
        let rows = listRows(p)
        let head = Array(rows.prefix(ListPane.cap))
        guard let id = lists[p]?.expanded, !head.contains(where: { $0.id == id }),
              let opened = rows.first(where: { $0.id == id }) else { return head }
        return [opened] + head
    }
}

/// A shell line that starts a named Claude session (`clo`, the owner's alias
/// for claude with their defaults) in the i-dream repo about one item.
enum OpenInClaude {
    static func command(kind: String, id: String, title: String) -> String {
        let source: String = switch kind {
        case "proposal": " It is in ~/.claude/proposals.jsonl; say whether it should be built and how."
        case "hint", "nudge": " Its text and state are in ~/.claude/i-dream/interventions.json; say whether it should stay as it is."
        case "finding": " It is a weekly reader finding; read its evidence and say what would fix it for good."
        case "intention": " It is in ~/.claude/subconscious/intentions/registry.jsonl; say whether it still earns its place."
        case "run", "cycle": " Read the log of that job and say what happened and whether anything needs doing."
        default: ""
        }
        let find = "It is in the output of i-dream index --json under that id."
        // One line, so a paste is one command.
        var flat = title.prefix(200).split(whereSeparator: \.isNewline).joined(separator: " ")
        while flat.hasSuffix(".") { flat.removeLast() }
        let prompt = "Look into this i-dream \(kind) (\(id)): \(flat). \(find) Read it and the items it points at, then tell me what it means and what I should do about it.\(source)"
        return "cd ~/Code/Claude/i-dream && clo -n i-dream-\(sessionSlug(title: title, id: id)) '" + prompt.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }

    /// A short name for the session, from the item's title: lowercase words
    /// joined by hyphens, at most 30 characters. An item with no usable
    /// letters in its title is named by its id instead.
    static func sessionSlug(title: String, id: String) -> String {
        func slug(_ text: String) -> String {
            var out = ""
            for ch in text.lowercased() {
                if ch.isASCII, ch.isLetter || ch.isNumber { out.append(ch) }
                else if !out.isEmpty, out.last != "-" { out.append("-") }
            }
            var cut = String(out.prefix(30))
            while cut.hasSuffix("-") { cut.removeLast() }
            return cut
        }
        let fromTitle = slug(title)
        return fromTitle.isEmpty ? (slug(id).isEmpty ? "item" : slug(id)) : fromTitle
    }
}

/// The copyable command, shown in full so the owner sees what will run.
struct OpenInClaudeRow: View {
    var kind: String
    var id: String
    var title: String
    @State private var showing = false
    var body: some View {
        let cmd = OpenInClaude.command(kind: kind, id: id, title: title)
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 8) {
                SectionLabel(text: "open in claude")
                CopyButton(value: cmd)
                Button(showing ? "hide command" : "show command") { showing.toggle() }
                    .buttonStyle(.plain).font(F.meta).foregroundStyle(P.blue).focusEffectDisabled()
            }
            if showing {
                Text(cmd).font(F.mono).foregroundStyle(P.fg3).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
            }
        }
    }
}

/// An opened item's facts, one per line: the detail sentence split at its
/// " · " joins, then every field as a label beside its value.
struct FieldLines: View {
    var detail: String
    var fields: [String: String]
    /// Fields the row already shows as columns: not repeated in the grid.
    var hide: [String] = []
    /// Fields drawn elsewhere in the opened item, or too long for one line.
    static let elsewhere: Set<String> = ["source", "log", "transcript"]

    /// A piece of the detail sentence that only restates a field, such as
    /// "exit 0" beside an exit field of 0, or "by human" beside by = human.
    static func restates(_ part: String, _ fields: [String: String]) -> Bool {
        fields.contains { k, v in
            !v.isEmpty && (part == v || part == "\(k) \(v)" || (v.count >= 3 && part.hasSuffix(" " + v)))
        }
    }

    var body: some View {
        let parts = detail.components(separatedBy: " · ").map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && !Self.restates($0, fields) }
        let rows = fields.filter { !Self.elsewhere.contains($0.key) && !hide.contains($0.key) && !$0.value.isEmpty }.sorted { $0.key < $1.key }
        VStack(alignment: .leading, spacing: 3) {
            ForEach(Array(parts.enumerated()), id: \.offset) { _, p in
                Text(p).font(F.meta).foregroundStyle(P.fg).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            }
            if !rows.isEmpty {
                Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 12, verticalSpacing: 2) {
                    ForEach(rows, id: \.key) { k, v in
                        GridRow {
                            Text(k).font(F.meta).foregroundStyle(P.fg3)
                            Text(v).font(F.meta).foregroundStyle(P.fg2).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .padding(.top, parts.isEmpty ? 0 : 4)
            }
        }
    }
}

/// A run's own log lines: the first few, with the rest one click away.
struct LogBlock: View {
    var log: String
    static let shown = 8
    @State private var all = false

    var body: some View {
        let lines = log.components(separatedBy: "\n")
        let more = lines.count - Self.shown
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                SectionLabel(text: "this run's log lines")
                CopyButton(value: log)
                if more > 0 {
                    Button(all ? "show fewer" : "show all \(lines.count)") { all.toggle() }
                        .buttonStyle(.plain).font(F.meta).foregroundStyle(P.blue).focusEffectDisabled()
                }
            }
            Text(all || more <= 0 ? log : lines.prefix(Self.shown).joined(separator: "\n")).font(F.mono).foregroundStyle(P.fg2).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                .padding(6).background(RoundedRectangle(cornerRadius: 4).fill(P.card2))
        }
    }
}

/// An id that is a link: click opens its home, the button copies it.
struct IdChip: View {
    @ObservedObject var model: AppModel
    var id: String
    var label: String?
    /// The item's whole title when the label is cut short.
    var title: String? = nil

    var body: some View {
        HStack(spacing: 3) {
            Button { model.openId(id) } label: {
                Text(label ?? id).font(.system(size: 9.5 * F.k, design: label == nil ? .monospaced : .default)).foregroundStyle(P.blue).lineLimit(1)
            }
            .buttonStyle(.plain)
            .help("Open \(title ?? id)")
            Button {
                NSPasteboard.general.clearContents(); NSPasteboard.general.setString(id, forType: .string)
            } label: { Image(systemName: "doc.on.doc").font(.system(size: 8)).foregroundStyle(P.fg3) }
            .buttonStyle(.plain)
            .help("Copy the id")
            .accessibilityLabel("Copy the id")
        }
        .padding(.horizontal, 5).padding(.vertical, 2)
        .background(RoundedRectangle(cornerRadius: 4).fill(P.card2))
    }
}

/// A list home: header, search, filter chips, and rows that open.
struct ListPane: View {
    @ObservedObject var model: AppModel
    var pane: Pane
    var r: Record
    static let cap = 200

    var body: some View {
        let spec = ListSpec.of(pane)!
        let rows = model.listRows(pane)
        let st = model.list(pane)
        VStack(alignment: .leading, spacing: 10) {
            PaneHeader(pane: pane)
            if model.index == nil { IndexWait(model: model) }
            SearchField(text: st.search, prompt: "search \(pane.title.lowercased())", token: model.searchFocusToken)
            if let col = spec.chipColumn { chips(col, spec) }
            VStack(alignment: .leading, spacing: 0) {
                header(spec)
                ForEach(Array(model.visibleRows(pane).enumerated()), id: \.element.uid) { _, e in
                    row(e, spec, current: e.id == rows[safe: st.wrappedValue.selected]?.id)
                }
                if rows.count > Self.cap {
                    Text("\(rows.count - Self.cap) more; narrow the search to see them").font(F.meta).foregroundStyle(P.fg3).padding(8)
                }
                if rows.isEmpty, model.index != nil {
                    Text(st.wrappedValue.search.isEmpty && st.wrappedValue.chip == nil ? "none yet" : "nothing matches").font(F.meta).foregroundStyle(P.fg3).padding(8)
                }
            }
            .card()
        }
        .onAppear { model.loadIndex() }
    }

    private func chips(_ col: String, _ spec: ListSpec) -> some View {
        let all = (model.index?.entries ?? []).filter { spec.kinds.contains($0.kind) }
        let counts = Dictionary(grouping: all, by: { $0.fields?[col] ?? "?" }).mapValues(\.count)
        return WrapLayout(spacing: 6) {
            ForEach(counts.sorted { $0.value > $1.value }.prefix(10), id: \.key) { v, n in
                Chip(text: v, count: n, on: model.lists[pane]?.chip == v) {
                    let cur = model.lists[pane]?.chip
                    model.lists[pane, default: ListState()].chip = cur == v ? nil : v
                    model.lists[pane, default: ListState()].selected = 0
                }
            }
        }
    }

    private func header(_ spec: ListSpec) -> some View {
        HStack(spacing: 8) {
            Text("ITEM").frame(maxWidth: .infinity, alignment: .leading)
            ForEach(spec.columns, id: \.self) { c in Text(c.uppercased()).frame(width: width(c), alignment: .leading).help(Self.columnHelp(c)) }
            Text("WHEN").frame(width: 60, alignment: .trailing).help("How long ago it happened")
        }
        .font(F.label).tracking(0.6).foregroundStyle(P.fg3)
        .padding(.horizontal, 8).padding(.vertical, 5)
        .overlay(alignment: .bottom) { Rectangle().fill(P.hair).frame(height: 0.5) }
    }

    /// One phrase per column, from the glossary's longer definitions.
    static func columnHelp(_ c: String) -> String {
        switch c {
        case "cited": "Sessions that echoed its tag, of those checked"
        case "shown to": "Sessions that saw it at their start"
        case "votes": "Down for a correction, up for praise"
        case "fires": "Times it was shown, of the most it may be"
        case "promoted by": "You, or its own evidence"
        case "corrections": "Prompts that corrected or praised Claude"
        case "exit": "The exit code of the run"
        case "by": "Who made it"
        case "confidence": "How sure the insight is"
        case "intention": "The intention it supports"
        case "sessions": "Sessions that saw it"
        case "shown": "Items shown to the session"
        case "state": "Live, candidate or shadow"
        case "status": "Where it stands"
        case "category": "What kind it is"
        case "finding": "The finding it answers"
        case "domain": "The signal area it came from"
        case "job": "The job that ran"
        case "outcome": "How the run ended"
        case "week": "The week of the reader run"
        default: c
        }
    }

    private func width(_ c: String) -> CGFloat {
        switch c {
        case "cited": 190
        case "keywords": 180
        case "promoted by", "intention", "confidence": 110
        case "job": 170
        case "corrections": 160
        case "votes", "shown to": 100
        case "category", "domain", "status", "state": 90
        default: 70
        }
    }

    private func row(_ e: IndexEntry, _ spec: ListSpec, current: Bool) -> some View {
        let open = model.lists[pane]?.expanded == e.id
        return VStack(alignment: .leading, spacing: 6) {
            Button {
                let rows = model.listRows(pane)
                model.lists[pane, default: ListState()].selected = rows.firstIndex(of: e) ?? 0
                model.lists[pane, default: ListState()].expanded = open ? nil : e.id
            } label: {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(e.title.isEmpty ? e.id : e.title).font(F.meta).foregroundStyle(P.fg).lineLimit(open ? nil : 1)
                    }
                    .help(e.title.isEmpty ? e.id : e.title)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    ForEach(spec.columns, id: \.self) { c in
                        Text(e.fields?[c] ?? "").font(F.meta).foregroundStyle(P.fg2).lineLimit(1).frame(width: width(c), alignment: .leading)
                            .help(e.fields?[c] ?? "")
                    }
                    AgeText(age: e.at.flatMap(parseDate).map { r.now.timeIntervalSince($0) }, now: r.now).frame(width: 60, alignment: .trailing)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if open { detail(e) }
        }
        .padding(.horizontal, 8).padding(.vertical, 6)
        .background(current ? P.sel : Color.clear)
        .overlay(alignment: .bottom) { Rectangle().fill(P.hair).frame(height: 0.5) }
    }

    private func detail(_ e: IndexEntry) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            FieldLines(detail: e.detail, fields: e.fields ?? [:], hide: ListSpec.of(pane)!.columns)
            if let src = e.fields?["source"], !src.isEmpty {
                HStack(spacing: 6) { Text("read from").font(F.meta).foregroundStyle(P.fg3); Text(src).font(F.mono).foregroundStyle(P.fg3).textSelection(.enabled); CopyButton(value: src) }
            }
            if let log = e.fields?["log"], !log.isEmpty {
                LogBlock(log: log)
            }
            if let t = e.fields?["transcript"] {
                HStack(spacing: 6) { Text(t).font(F.mono).foregroundStyle(P.fg3).textSelection(.enabled); CopyButton(value: t) }
            }
            HStack(spacing: 6) { Text("id").font(F.label).foregroundStyle(P.fg3); IdChip(model: model, id: e.id) }
            if e.kind == "hint" || e.kind == "nudge" { flipControls(e) }
            OpenInClaudeRow(kind: e.kind, id: e.id, title: e.title)
            if let rel = e.related, !rel.isEmpty {
                SectionLabel(text: "points at")
                WrapLayout(spacing: 4) {
                    ForEach(rel.prefix(40), id: \.self) { id in
                        IdChip(model: model, id: id, label: model.index.flatMap { AppModel.resolve(id, in: $0) }.map { "\($0.kind): \($0.title.prefix(48))" },
                               title: model.index.flatMap { AppModel.resolve(id, in: $0) }.map(\.title))
                    }
                }
                if rel.count > 40 { Text("and \(rel.count - 40) more").font(F.meta).foregroundStyle(P.fg3) }
            }
            let back = backlinks(e)
            if !back.isEmpty {
                SectionLabel(text: "pointed at by")
                WrapLayout(spacing: 4) {
                    ForEach(back.prefix(40), id: \.uid) { b in IdChip(model: model, id: b.id, label: "\(b.kind): \(b.title.prefix(48))", title: b.title) }
                }
            }
        }
        .padding(.leading, 4)
    }

    /// Promote to live or demote to shadow, through `i-dream promotions`.
    private func flipControls(_ e: IndexEntry) -> some View {
        let state = e.fields?["state"] ?? ""
        let busy = model.flipBusy.contains(e.id)
        return HStack(spacing: 10) {
            if busy {
                Busy(text: "Changing the hint")
            } else {
                if state != "live" {
                    Button { model.flipIntervention(e.id, promote: true) } label: { Label("Promote to live", systemImage: "arrow.up.circle").font(F.meta) }
                        .buttonStyle(.plain).foregroundStyle(P.blue)
                        .help("Show it to sessions from now on")
                }
                if state != "shadow" {
                    Button { model.flipIntervention(e.id, promote: false) } label: { Label("Demote to shadow", systemImage: "arrow.down.circle").font(F.meta) }
                        .buttonStyle(.plain).foregroundStyle(P.blue)
                        .help("Stop showing it and only count it")
                }
            }
            if let n = model.flipNote, n.id == e.id, !busy {
                Text(n.text).font(F.meta).foregroundStyle(n.failed ? P.red : P.fg2)
            }
        }
    }

    /// Items whose related ids name this one: the way back along a link.
    private func backlinks(_ e: IndexEntry) -> [IndexEntry] {
        (model.index?.entries ?? []).filter { $0.related?.contains(e.id) == true && $0.uid != e.uid }
    }
}

/// The index is not here yet. Under a second it shows nothing; after that, a
/// spinner; when the read failed, the reason and a way to try again.
struct IndexWait: View {
    @ObservedObject var model: AppModel
    var body: some View {
        if let why = model.indexError {
            HStack(spacing: 8) {
                Label("Could not read the index: \(why)", systemImage: "xmark.octagon").font(F.meta).foregroundStyle(P.red)
                Button("Try again") { model.loadIndex(force: true) }.buttonStyle(.plain).font(F.meta).foregroundStyle(P.blue)
            }
        } else {
            Busy(text: "Reading the index", color: P.fg3).afterDelay(1)
        }
    }
}

extension View {
    /// Shows nothing for the first `seconds`, so a wait that ends sooner never flashes.
    func afterDelay(_ seconds: Double) -> some View { modifier(AfterDelay(seconds: seconds)) }
}

/// The headless probe sets the scale to 0 so a picture can show a wait that a person would see after the delay.
enum WaitDelay { static var scale = 1.0 }

private struct AfterDelay: ViewModifier {
    var seconds: Double
    @State private var shown = false
    func body(content: Content) -> some View {
        content.opacity(shown ? 1 : 0)
            .task { try? await Task.sleep(nanoseconds: UInt64(seconds * WaitDelay.scale * 1_000_000_000)); shown = true }
    }
}
