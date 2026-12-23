import AppKit
import SwiftUI

/// Finding a setting by typing part of its name, in either shape of Settings.
///
/// The app lists its settings once and marks the row each one lives on with
/// `.setting("id")`. The kit has the box, the matches and the keys: Command F
/// goes to the box, the arrows, Return and Command G walk the matches, and Esc
/// clears. The setting found is lit and scrolled to for as long as the search is
/// on it.
extension SettingsKit {
    /// One setting the search can find. `words` are what else a person might
    /// type for it.
    public struct Setting: Identifiable, Equatable {
        public let id: String, title: String, page: String, words: String
        public init(_ id: String, _ title: String, page: String, words: String = "") {
            (self.id, self.title, self.page, self.words) = (id, title, page, words)
        }
    }

    /// The pages and settings that have every word typed, in any order. Pages
    /// come first, then names that match, then the ones found by another word.
    public static func find(_ query: String, in settings: [Setting], pages: [Page]) -> [Setting] {
        let typed = query.lowercased().split(whereSeparator: \.isWhitespace)
        guard !typed.isEmpty else { return [] }
        func has(_ text: String) -> Bool { let t = text.lowercased(); return typed.allSatisfy { t.contains($0) } }
        let named = Dictionary(pages.map { ($0.id, $0.title) }, uniquingKeysWith: { a, _ in a })
        let whole = pages.filter { has($0.title) }.map { Setting(pageMark + $0.id, $0.title, page: $0.id) }
        let found = settings.filter { s in named[s.page].map { has("\(s.title) \(s.words) \($0)") } ?? false }
        return whole + found.filter { has($0.title) } + found.filter { !has($0.title) }
    }
    static let pageMark = "page-"

    /// What is typed and which match it is on. One for each window, or one shared
    /// by an app that draws its tabs and its pages apart.
    @MainActor public final class Search: ObservableObject {
        public let settings: [Setting], pages: [Page]
        private let kept: String?
        @Published public var query: String {
            didSet {
                guard query != oldValue else { return }
                at = 0
                matches = SettingsKit.find(query, in: settings, pages: pages)
                if let kept { UserDefaults.standard.set(query, forKey: kept) }
            }
        }
        @Published public private(set) var at = 0
        @Published public private(set) var matches: [Setting] = []
        /// The box takes the cursor when this is set, and unsets it.
        @Published var wantsCursor = false

        /// `kept` is the defaults key that holds the last search across closing
        /// the window. Without it a search ends with the window.
        public init(_ settings: [Setting], pages: [Page], kept: String? = nil) {
            (self.settings, self.pages, self.kept) = (settings, pages, kept)
            query = kept.flatMap { UserDefaults.standard.string(forKey: $0) } ?? ""
            matches = SettingsKit.find(query, in: settings, pages: pages)
        }

        public var isOn: Bool { !query.allSatisfy(\.isWhitespace) }
        public var current: Setting? { matches.indices.contains(at) ? matches[at] : nil }
        /// The setting to light. A page that matched has none.
        public var lit: String? { current.flatMap { $0.id.hasPrefix(SettingsKit.pageMark) ? nil : $0.id } }
        /// Changes whenever the search lands somewhere else.
        var mark: String { "\(at) \(current?.id ?? "")" }

        public func step(_ by: Int) {
            guard !matches.isEmpty else { return }
            at = (at + by + matches.count) % matches.count
        }
        public func go(_ to: Int) { if matches.indices.contains(to) { at = to } }
        public func clear() { query = "" }
        public func ask() { wantsCursor = true }
    }

    // MARK: The box

    /// The search box. It is AppKit's own field, because SwiftUI's does not say
    /// when an arrow is pressed.
    struct SearchField: View {
        @ObservedObject var search: Search
        @Environment(\.settingsKitScale) private var k
        var body: some View {
            HStack(spacing: 6 * k) {
                Image(systemName: "magnifyingglass").font(.system(size: 11 * k)).foregroundStyle(.secondary)
                SearchBox(search: search, points: 12 * k)
                if !search.query.isEmpty {
                    Button { search.clear() } label: {
                        Image(systemName: "xmark.circle.fill").font(.system(size: 11 * k)).foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain).help("Clear the search").accessibilityLabel("Clear the search")
                }
            }
            .padding(.horizontal, 8 * k).frame(height: 26 * k)
            .background(RoundedRectangle(cornerRadius: 7 * k, style: .continuous).fill(Color.primary.opacity(0.07)))
        }
    }

    struct SearchBox: NSViewRepresentable {
        @ObservedObject var search: Search
        let points: CGFloat

        final class Field: NSTextField {
            weak var search: Search?
            override func viewDidMoveToWindow() { super.viewDidMoveToWindow(); takeCursor() }
            func takeCursor() {
                guard let search, search.wantsCursor, window != nil else { return }
                DispatchQueue.main.async { [weak self] in
                    guard let self, search.wantsCursor, let window = self.window else { return }
                    search.wantsCursor = false
                    window.makeFirstResponder(self)
                }
            }
        }
        final class Keys: NSObject, NSTextFieldDelegate {
            let search: Search
            init(_ search: Search) { self.search = search }
            func controlTextDidChange(_ note: Notification) {
                guard let f = note.object as? NSTextField else { return }
                MainActor.assumeIsolated { search.query = f.stringValue }
            }
            func control(_ control: NSControl, textView: NSTextView, doCommandBy key: Selector) -> Bool {
                MainActor.assumeIsolated {
                    switch key {
                    case #selector(NSResponder.moveDown(_:)): search.step(1)
                    case #selector(NSResponder.moveUp(_:)): search.step(-1)
                    case #selector(NSResponder.insertNewline(_:)):
                        search.step(NSApp.currentEvent?.modifierFlags.contains(.shift) == true ? -1 : 1)
                    case #selector(NSResponder.cancelOperation(_:)):
                        if search.query.isEmpty { control.window?.makeFirstResponder(nil) } else { search.clear() }
                    default: return false
                    }
                    return true
                }
            }
        }

        func makeCoordinator() -> Keys { Keys(search) }
        func makeNSView(context: Context) -> Field {
            let f = Field()
            f.search = search
            f.delegate = context.coordinator
            (f.isBordered, f.drawsBackground, f.focusRingType) = (false, false, .none)
            f.placeholderString = "Search  \u{2318}F"
            f.lineBreakMode = .byTruncatingTail
            f.cell?.isScrollable = true
            f.setAccessibilityLabel("Search the settings")
            f.setContentHuggingPriority(.defaultLow, for: .horizontal)
            f.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            return f
        }
        func updateNSView(_ f: Field, context: Context) {
            if f.stringValue != search.query { f.stringValue = search.query }
            if f.font?.pointSize != points { f.font = .systemFont(ofSize: points) }
            f.takeCursor()
        }
    }

    // MARK: The matches

    /// Which match it is on, and a step each way.
    struct Steps: View {
        @ObservedObject var search: Search
        @Environment(\.settingsKitScale) private var k
        var body: some View {
            HStack(spacing: 6 * k) {
                Text(search.matches.isEmpty ? "No match" : "\(search.at + 1) of \(search.matches.count)").monospacedDigit()
                    .foregroundStyle(.secondary).fixedSize()
                if search.matches.count > 1 {
                    button("chevron.up", "Previous match", "\u{21E7}\u{2318}G", -1)
                    button("chevron.down", "Next match", "\u{2318}G", 1)
                }
            }
            .font(.system(size: 10.5 * k))
        }
        private func button(_ symbol: String, _ name: String, _ key: String, _ by: Int) -> some View {
            Button { search.step(by) } label: {
                Image(systemName: symbol).font(.system(size: 9 * k, weight: .semibold)).frame(width: 16 * k, height: 16 * k).contentShape(Rectangle())
            }
            .buttonStyle(.plain).foregroundStyle(.secondary).help("\(name)  \(key)").accessibilityLabel(name)
        }
    }

    /// The matches under the box, in the place of the pages in the sidebar.
    struct MatchList: View {
        @ObservedObject var search: Search
        @State private var over: Int?
        @Environment(\.settingsKitScale) private var k
        var body: some View {
            VStack(alignment: .leading, spacing: 4 * k) {
                Steps(search: search).padding(.horizontal, 8 * k)
                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(spacing: 2 * k) { ForEach(Array(search.matches.enumerated()), id: \.offset) { i, m in row(i, m).id(i) } }
                    }
                    .task(id: search.mark) { proxy.scrollTo(search.at) }
                }
            }
        }
        @ViewBuilder private func row(_ i: Int, _ m: Setting) -> some View {
            if let p = search.pages.first(where: { $0.id == m.page }) {
                let on = i == search.at
                Button { search.go(i) } label: {
                    HStack(spacing: 9 * k) {
                        Image(systemName: p.symbol).font(.system(size: 11 * k, weight: .semibold)).foregroundStyle(.white)
                            .frame(width: 22 * k, height: 22 * k)
                            .background(RoundedRectangle(cornerRadius: 6 * k, style: .continuous).fill(p.tint.gradient))
                        VStack(alignment: .leading, spacing: 0) {
                            Text(marked(m.title, search.query)).font(.system(size: 12 * k)).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                            Text(m.id.hasPrefix(pageMark) ? "Page" : p.title).font(.system(size: 10 * k)).foregroundStyle(.secondary)
                        }
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, 8 * k).padding(.vertical, 4 * k)
                    .background(RoundedRectangle(cornerRadius: 7 * k, style: .continuous)
                        .fill(on ? Color.accentColor.opacity(0.25) : Color.primary.opacity(over == i ? 0.07 : 0)))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .onHover { if $0 { over = i } else if over == i { over = nil } }
                .accessibilityLabel("\(m.title), \(p.title)").accessibilityAddTraits(on ? .isSelected : [])
            }
        }
    }

    /// The second line of `TopBar`: the pages of Settings, or the matches in
    /// their place while something is typed, and the box at the end.
    struct FindRow: View {
        let pages: [Page]
        @Binding var chosen: String
        @ObservedObject var search: Search
        @State private var over: Int?
        @Environment(\.settingsKitScale) private var k
        var body: some View {
            HStack(spacing: 10 * k) {
                if search.isOn {
                    Steps(search: search)
                    ScrollViewReader { proxy in
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: 6 * k) { ForEach(Array(search.matches.enumerated()), id: \.offset) { i, m in chip(i, m).id(i) } }
                        }
                        .task(id: search.mark) { withAnimation(fast) { proxy.scrollTo(search.at) } }
                    }
                } else {
                    Chips(all: pages, chosen: $chosen)
                }
                SearchField(search: search).frame(width: 150 * k)
            }
            .frame(height: 26 * k)
            .task(id: search.mark) { if let p = search.current?.page { chosen = p } }
        }
        @ViewBuilder private func chip(_ i: Int, _ m: Setting) -> some View {
            if let p = pages.first(where: { $0.id == m.page }) {
                let on = i == search.at
                Button { search.go(i) } label: {
                    HStack(spacing: 5 * k) {
                        Image(systemName: p.symbol).font(.system(size: 10 * k, weight: .semibold)).foregroundStyle(on ? Color.white : p.tint)
                        Text(marked(m.title, search.query)).font(.system(size: 12 * k)).foregroundStyle(on ? Color.white : Color.primary)
                    }
                    .lineLimit(1).fixedSize()
                    .padding(.horizontal, 10 * k).padding(.vertical, 4.5 * k)
                    .background(Capsule().fill(on ? Color.accentColor : Color.primary.opacity(over == i ? 0.12 : 0.06)))
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .onHover { if $0 { over = i } else if over == i { over = nil } }
                .help("On \(p.title)")
                .accessibilityLabel("\(m.title), \(p.title)").accessibilityAddTraits(on ? .isSelected : [])
            }
        }
    }

    /// The title with the typed words in bold.
    static func marked(_ title: String, _ query: String) -> AttributedString {
        var out = AttributedString(title)
        for w in query.split(whereSeparator: \.isWhitespace) {
            if let r = out.range(of: w, options: .caseInsensitive) { out[r].inlinePresentationIntent = .stronglyEmphasized }
        }
        return out
    }

    /// Command F or K, and Command G both ways.
    struct SearchKeys: View {
        let search: Search, open: () -> Void
        var body: some View {
            Group {
                Button("") { open(); search.ask() }.keyboardShortcut("f", modifiers: .command)
                Button("") { open(); search.ask() }.keyboardShortcut("k", modifiers: .command)
                Button("") { search.step(1) }.keyboardShortcut("g", modifiers: .command)
                Button("") { search.step(-1) }.keyboardShortcut("g", modifiers: [.command, .shift])
            }
            .opacity(0).focusable(false).accessibilityHidden(true)
        }
    }

    // MARK: The setting found

    struct Found: ViewModifier {
        @ObservedObject var search: Search
        func body(content: Content) -> some View {
            ScrollViewReader { proxy in
                content.environment(\.settingsKitLit, search.lit)
                    .task(id: search.mark) {
                        guard let id = search.lit else { return }
                        // The page it is on may still be on its way in.
                        try? await Task.sleep(nanoseconds: 80_000_000)
                        guard !Task.isCancelled else { return }
                        withAnimation(slow) { proxy.scrollTo(id, anchor: .center) }
                    }
            }
        }
    }

    struct Lit: ViewModifier {
        let id: String
        @Environment(\.settingsKitLit) private var lit
        @Environment(\.settingsKitScale) private var k
        func body(content: Content) -> some View {
            content.id(id).background(
                RoundedRectangle(cornerRadius: 6 * k, style: .continuous).fill(Color.accentColor.opacity(lit == id ? 0.22 : 0))
                    .padding(-5 * k).animation(SettingsKit.fast, value: lit))
        }
    }
}

private struct SettingsKitLitKey: EnvironmentKey { static let defaultValue: String? = nil }
extension EnvironmentValues {
    var settingsKitLit: String? { get { self[SettingsKitLitKey.self] } set { self[SettingsKitLitKey.self] = newValue } }
}

extension View {
    /// Marks the row of one setting, by the id the search has for it.
    public func setting(_ id: String) -> some View { modifier(SettingsKit.Lit(id: id)) }
    /// Goes round the pages of Settings in an app that uses `TopBar`. `Shell`
    /// does it by itself.
    public func finds(_ search: SettingsKit.Search) -> some View { modifier(SettingsKit.Found(search: search)) }
}
