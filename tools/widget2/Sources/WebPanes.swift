/// The panes the HTML dashboard draws. Every other pane still opens in the
/// native SwiftUI view, scoped as before. One journey joins this set per
/// slice, once its pane, dives, keys and detail pass (SPEC.md §2.1.1).
enum WebPanes {
    static let ported: Set<Pane> = Set([.flow, .patterns, .ledger, .reader, .landing, .changes] + Pane.lists)
}
