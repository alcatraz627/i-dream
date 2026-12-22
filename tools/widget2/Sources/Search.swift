import SwiftUI

/// The `i-dream index --json` document: every item i-dream knows about, in
/// one shape, for searching.
struct IndexDoc: Decodable {
    var generated: String
    var counts: [String: Int]
    var entries: [IndexEntry]
    /// Row numbers by id, built once, so following a link is a lookup.
    private(set) var byId: [String: [Int]] = [:]

    private enum CodingKeys: String, CodingKey { case generated, counts, entries }

    /// One row per item: a finding named in several weekly runs, or an
    /// evidence row read on several days, keeps its newest copy.
    init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        generated = try c.decode(String.self, forKey: .generated)
        counts = try c.decode([String: Int].self, forKey: .counts)
        let all = try c.decode([IndexEntry].self, forKey: .entries)
        var newest: [String: Int] = [:]
        for (i, e) in all.enumerated() where (newest[e.uid].map { (all[$0].at ?? "") < (e.at ?? "") } ?? true) { newest[e.uid] = i }
        entries = all.enumerated().filter { newest[$0.element.uid] == $0.offset }.map(\.element)
        for (i, e) in entries.enumerated() { byId[e.id, default: []].append(i) }
    }
}

struct IndexEntry: Decodable, Equatable {
    var kind: String
    var id: String
    var title: String
    var detail: String
    var at: String?
    var related: [String]?
    var fields: [String: String]?
    /// Unique across kinds: a slug and a hint can share an id.
    var uid: String { kind + ":" + id }
    /// Lowercased once at load, since every keystroke searches every row.
    private(set) var haystack = ""
    private(set) var titleLow = ""

    /// Where an item was read from. Every item of a kind shares most of it, so a search leaves it out.
    private static let unsearched: Set<String> = ["source", "transcript", "log"]

    private enum CodingKeys: String, CodingKey { case kind, id, title, detail, at, related, fields }

    init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        kind = try c.decode(String.self, forKey: .kind)
        id = try c.decode(String.self, forKey: .id)
        title = try c.decode(String.self, forKey: .title)
        detail = try c.decode(String.self, forKey: .detail)
        at = try c.decodeIfPresent(String.self, forKey: .at)
        related = try c.decodeIfPresent([String].self, forKey: .related)
        fields = try c.decodeIfPresent([String: String].self, forKey: .fields)
        titleLow = title.lowercased()
        let shown = (fields ?? [:]).filter { !Self.unsearched.contains($0.key) }.values
        haystack = ([id, title, detail] + shown + (related ?? [])).joined(separator: " ").lowercased()
    }
}

/// The ⌘K search: what is typed, which result is selected, and the item
/// opened in the detail card when it has no home pane yet.
struct GlobalSearch {
    var open = false
    var query = ""
    var selected = 0
    var detail: IndexEntry?
    /// Items opened through related ids, so Esc steps back through them.
    var trail: [IndexEntry] = []
}

enum SearchIndex {
    /// The order groups appear in, most-asked first.
    static let kinds = ["pattern", "finding", "slug", "proposal", "hint", "nudge", "evidence", "association",
                        "intention", "source", "job", "session"]
    static let perKind = 6

    /// Every word typed must appear somewhere in the item, case ignored.
    /// An item whose id or whole title is what was typed comes first, and its kind with it;
    /// then title matches, then matches found only in the detail.
    static func results(_ doc: IndexDoc?, _ query: String) -> [(kind: String, shown: [IndexEntry], total: Int)] {
        let words = query.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
        guard let doc, !words.isEmpty else { return [] }
        let hits = doc.entries.filter { e in words.allSatisfy { e.haystack.contains($0) } }
        let byKind = Dictionary(grouping: hits, by: \.kind)
        let whole = words.joined(separator: " ")
        func exact(_ e: IndexEntry) -> Bool { e.id.lowercased() == whole || e.titleLow == whole }
        let named = kinds.filter { byKind[$0]?.contains(where: exact) ?? false }
        return (named + kinds.filter { !named.contains($0) }).compactMap { k in
            guard let all = byKind[k], !all.isEmpty else { return nil }
            let keyed = all.map { e in (e, exact(e) ? 2 : words.allSatisfy { e.titleLow.contains($0) } ? 1 : 0) }
            let sorted = keyed.sorted { a, b in
                if a.1 != b.1 { return a.1 > b.1 }
                return (a.0.at ?? "") > (b.0.at ?? "")
            }.map(\.0)
            return (k, Array(sorted.prefix(perKind)), all.count)
        }
    }

    static func flat(_ groups: [(kind: String, shown: [IndexEntry], total: Int)]) -> [IndexEntry] {
        groups.flatMap(\.shown)
    }
}

extension AppModel {
    /// Where an item lives in the dashboard, or nil when no pane can show it
    /// (a pattern past the drawn ones, an association, a job) and it opens in
    /// the search's detail card instead.
    func home(_ e: IndexEntry) -> Dive? {
        guard let r = record else { return nil }
        switch e.kind {
        case "pattern" where r.patterns.contains { $0.id == e.id }: return Dive(pane: .patterns, scope: .pattern(e.id))
        case "finding" where r.findings.contains { $0.cluster == e.id }: return Dive(pane: .reader, scope: .cluster(e.id))
        case "slug" where r.effects.contains { $0.slug == e.id }: return Dive(pane: .landing, scope: .slug(e.id))
        case "source" where r.sources.contains { $0.id == e.id }: return Dive(pane: .ledger, scope: .source(e.id))
        default: return ListSpec.pane(for: e.kind).map { Dive(pane: $0, scope: .item(e.id)) }
        }
    }

    /// The last search stays until it is cleared, across closing the window
    /// and relaunching.
    static let savedQueryKey = "ui.search"

    /// ⌘F and ⌘K: open the search on the last query and the result last picked,
    /// so a search can be stepped through one result at a time.
    func openSearch() {
        if globalSearch.query.isEmpty { globalSearch.query = defaults.string(forKey: Self.savedQueryKey) ?? "" }
        globalSearch.open = true
        globalSearch.detail = nil
        globalSearch.trail = []
        loadIndex()
    }

    /// ⌘G and Shift-⌘G: go straight to the next or previous result of the last
    /// search without opening the panel.
    func stepResult(_ delta: Int) {
        if globalSearch.query.isEmpty { globalSearch.query = defaults.string(forKey: Self.savedQueryKey) ?? "" }
        loadIndex()
        let flat = SearchIndex.flat(SearchIndex.results(index, globalSearch.query))
        guard !flat.isEmpty else { openSearch(); return }
        globalSearch.selected = (globalSearch.selected + delta + flat.count) % flat.count
        let e = flat[globalSearch.selected]
        // A result with no pane of its own is read in the panel's detail card.
        if home(e) == nil { globalSearch.open = true; globalSearch.detail = nil; globalSearch.trail = [] }
        openResult(e)
    }

    func setSearchQuery(_ q: String) {
        // Kept even when the in-memory query already matches: after a relaunch it starts empty
        // while the saved one is still stored, and clearing must reach the stored one.
        if q.isEmpty { defaults.removeObject(forKey: Self.savedQueryKey) } else { defaults.set(q, forKey: Self.savedQueryKey) }
        guard q != globalSearch.query else { return }
        globalSearch.query = q
        globalSearch.selected = 0
        globalSearch.detail = nil
        globalSearch.trail = []
    }

    /// Return on a result: its home pane when it has one, the detail card otherwise.
    func openResult(_ e: IndexEntry) {
        if let d = home(e) {
            globalSearch.open = false
            open(d)
        } else {
            if let cur = globalSearch.detail { globalSearch.trail.append(cur) }
            globalSearch.detail = e
        }
    }
}
