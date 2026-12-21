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
        let sorted = sortedLists[p] ?? doc.entries.filter { spec.kinds.contains($0.kind) }.sorted { ($0.at ?? "") > ($1.at ?? "") }
        sortedLists[p] = sorted
        if st.chip == nil && words.isEmpty { return sorted }
        return sorted
            .filter { e in st.chip.map { c in spec.chipColumn.map { e.fields?[$0] ?? "?" } == c } ?? true }
            .filter { e in let h = e.haystack; return words.allSatisfy { h.contains($0) } }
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

/// What every list home shares: the rows drawn before "N more", and each
/// column's tooltip. The page draws the lists (web/engine/list.js).
enum ListPane {
    static let cap = 200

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
}

/// How many of a run's log lines an opened row shows before "show all".
enum LogBlock { static let shown = 8 }
