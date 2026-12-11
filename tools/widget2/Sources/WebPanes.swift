/// The panes the HTML dashboard draws: every pane the window has.
enum WebPanes {
    static let ported: Set<Pane> = Set([.flow, .patterns, .ledger, .reader, .landing, .changes, .settings] + Pane.lists)
}
