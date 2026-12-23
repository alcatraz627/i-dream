import AppKit
import Darwin
import SwiftUI

/// What every Settings window has beyond its own switches: an About page, a
/// live header card, the theme and size choice at the foot of the sidebar, and
/// the coloured page rows. The guide is `~/.claude/features/mac-apps/settings.md`.
///
/// Everything sits inside this one name, because some apps compile the kit in
/// with their own sources and already have a `Card` or a `ReleaseNotes`.
public enum SettingsKit {

    // MARK: What an app says about itself

    public struct Place: Identifiable {
        public let name: String, symbol: String, url: URL
        public var id: String { name }
        public init(_ name: String, _ symbol: String, _ path: String) {
            (self.name, self.symbol, url) = (name, symbol, URL(fileURLWithPath: (path as NSString).expandingTildeInPath))
        }
        var exists: Bool { FileManager.default.fileExists(atPath: url.path) }
    }

    public struct Facts {
        public var name: String, line: String, version: String
        public var repo: URL
        public var places: [Place]
        /// Said about the Mac at the foot of About, beside its chip and memory.
        public var machine: [String]
        public init(name: String, line: String, version: String, repo: URL, places: [Place], machine: [String] = []) {
            (self.name, self.line, self.version, self.repo, self.places, self.machine) = (name, line, version, repo, places, machine)
        }
    }

    // MARK: Theme and size

    public enum Look: String, CaseIterable, Identifiable {
        case system, light, dark
        public var id: String { rawValue }
        public var title: String { rawValue.capitalized }
        var symbol: String { self == .system ? "circle.lefthalf.filled" : self == .light ? "sun.max.fill" : "moon.fill" }
        @MainActor public func apply() {
            NSApp?.appearance = self == .system ? nil : NSAppearance(named: self == .light ? .aqua : .darkAqua)
        }
    }

    public enum Size: String, CaseIterable, Identifiable {
        case smallest, small, medium, large, largest
        public var id: String { rawValue }
        public var title: String { rawValue.capitalized }
        var letter: CGFloat { switch self { case .smallest: 9; case .small: 11; case .medium: 13; case .large: 15.5; case .largest: 18 } }

        /// The size `by` steps away, or this one at either end.
        public func moved(_ by: Int) -> Size {
            let all = Self.allCases
            return all[min(max(all.firstIndex(of: self)! + by, 0), all.count - 1)]
        }
        /// How much text grows from the size the app was drawn at.
        public func text(drawnAt base: Size = .medium) -> CGFloat { share(1, base) }
        public func icon(drawnAt base: Size = .medium) -> CGFloat { share(0.8, base) }
        /// Headings and large figures, which shout when they take the whole step.
        public func display(drawnAt base: Size = .medium) -> CGFloat { share(0.75, base) }
        /// Padding, gaps, corners and charts.
        public func space(drawnAt base: Size = .medium) -> CGFloat { share(0.6, base) }
        private func share(_ part: CGFloat, _ base: Size) -> CGFloat {
            pow(1.125, CGFloat(Self.allCases.firstIndex(of: self)! - Self.allCases.firstIndex(of: base)!) * part)
        }
    }

    // MARK: Release notes, read from the changelog in the app

    public struct Notes: Identifiable, Equatable {
        public struct Group: Equatable { public var title: String; public var items: [String] }
        public var version: String, date: String
        public var groups: [Group] = []
        public var id: String { version }

        public static let bundled: [Notes] = Bundle.main.url(forResource: "CHANGELOG", withExtension: "md")
            .flatMap { try? String(contentsOf: $0, encoding: .utf8) }.map(parse) ?? []

        /// "## 1.2.1 (date)" or "## [1.2.1] - date", then "### Fixed", then
        /// "- a line" that may run on. "Unreleased" is left out.
        public static func parse(_ text: String) -> [Notes] {
            var out: [Notes] = [], reading = false
            for line in text.components(separatedBy: "\n") {
                if line.hasPrefix("## ") {
                    let trim = CharacterSet(charactersIn: "()[]-:v \u{2013}\u{2014}")
                    let head = line.dropFirst(3).split(separator: " ", maxSplits: 1).map { $0.trimmingCharacters(in: trim) }
                    reading = head.first?.first?.isNumber == true
                    if reading { out.append(.init(version: head[0], date: head.count > 1 ? head[1] : "")) }
                } else if !reading || out.isEmpty {
                    continue
                } else if line.hasPrefix("### ") {
                    out[out.count - 1].groups.append(.init(title: String(line.dropFirst(4)), items: []))
                } else if line.hasPrefix("- ") {
                    if out[out.count - 1].groups.isEmpty { out[out.count - 1].groups.append(.init(title: "", items: [])) }
                    out[out.count - 1].groups[out[out.count - 1].groups.count - 1].items.append(String(line.dropFirst(2)))
                } else if line.hasPrefix("  "), let g = out[out.count - 1].groups.indices.last,
                          let i = out[out.count - 1].groups[g].items.indices.last {
                    out[out.count - 1].groups[g].items[i] += " " + line.trimmingCharacters(in: .whitespaces)
                }
            }
            return out
        }
    }

    // MARK: Updates, asked for only by a press

    @MainActor public final class UpdateCheck: ObservableObject {
        public enum State: Equatable { case idle, checking, current, newer(String, URL), unreleased, failed }
        @Published public private(set) var state = State.idle
        public init() {}

        public func run(_ facts: Facts) {
            guard state != .checking else { return }
            state = .checking
            var ask = URLRequest(url: URL(string: "https://api.github.com/repos\(facts.repo.path)/releases/latest")!)
            ask.timeoutInterval = 10
            Task {
                let answer = try? await URLSession.shared.data(for: ask)
                if (answer?.1 as? HTTPURLResponse)?.statusCode == 404 { state = .unreleased; return }
                guard let (data, reply) = answer, (reply as? HTTPURLResponse)?.statusCode == 200,
                      let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                      let tag = json["tag_name"] as? String else { state = .failed; return }
                // A link in an answer from the network opens only on GitHub.
                let page = (json["html_url"] as? String).flatMap(URL.init(string:)).flatMap { $0.scheme == "https" && $0.host == "github.com" ? $0 : nil } ?? facts.repo
                state = SettingsKit.isNewer(tag, than: facts.version) ? .newer(tag, page) : .current
            }
        }
    }

    /// "v1.10.0" is newer than "1.9.2": compared by number, part by part.
    public static func isNewer(_ a: String, than b: String) -> Bool {
        func parts(_ s: String) -> [Int] {
            s.drop { !$0.isNumber }.split(separator: ".").map { Int($0.prefix { $0.isNumber }) ?? 0 }
        }
        var x = parts(a), y = parts(b)
        while x.count < y.count { x.append(0) }
        while y.count < x.count { y.append(0) }
        return y.lexicographicallyPrecedes(x)
    }

    // MARK: What the app itself costs

    public enum OwnCost {
        static var running: TimeInterval {
            var info = proc_bsdinfo()
            let size = Int32(MemoryLayout<proc_bsdinfo>.size)
            guard proc_pidinfo(getpid(), PROC_PIDTBSDINFO, 0, &info, size) == size else { return 0 }
            return Date().timeIntervalSince1970 - TimeInterval(info.pbi_start_tvsec)
        }
        /// Share of one core since the app started.
        static var cpu: Double {
            var u = rusage()
            getrusage(RUSAGE_SELF, &u)
            func s(_ t: timeval) -> Double { Double(t.tv_sec) + Double(t.tv_usec) / 1e6 }
            return (s(u.ru_utime) + s(u.ru_stime)) / max(running, 1)
        }
        static var memory: UInt64 {
            var info = task_vm_info_data_t()
            var n = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
            let ok = withUnsafeMutablePointer(to: &info) {
                $0.withMemoryRebound(to: integer_t.self, capacity: Int(n)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &n) }
            }
            return ok == KERN_SUCCESS ? info.phys_footprint : 0
        }
        static func span(_ s: TimeInterval) -> String {
            let m = Int(s / 60)
            return m < 60 ? "\(max(m, 1)) min" : m < 1440 ? "\(m / 60) h \(m % 60) min" : "\(m / 1440) d \(m % 1440 / 60) h"
        }
    }

    // MARK: Motion

    static var fast: Animation? { KitMotion.fast }
    static var slow: Animation? { KitMotion.slow }
    static var still: Bool { KitMotion.still }

    // MARK: The sidebar

    /// The card at the top: the live icon, the name and the version.
    public struct Header<Icon: View, Back: View>: View {
        let facts: Facts, under: String?, icon: Icon, back: Back
        @Environment(\.settingsKitScale) private var k
        /// `under` is the small line below the name, for a window that is not Settings.
        public init(_ facts: Facts, under: String? = nil, @ViewBuilder icon: () -> Icon, @ViewBuilder back: () -> Back) {
            (self.facts, self.under, self.icon, self.back) = (facts, under, icon(), back())
        }
        public var body: some View {
            HStack(spacing: 10 * k) {
                icon.frame(width: 38 * k, height: 38 * k)
                VStack(alignment: .leading, spacing: 1 * k) {
                    Text(facts.name).font(.system(size: 13 * k, weight: .semibold))
                    Text(under ?? "Settings \u{00B7} v\(facts.version)").font(.system(size: 10.5 * k)).foregroundStyle(.secondary)
                }
                .lineLimit(1)
                Spacer(minLength: 0)
            }
            .padding(10 * k)
            .background(back)
            .modifier(Surface())
        }
    }

    /// One page in the sidebar: a white symbol on its own colour, and the name.
    public struct PageRow: View {
        let title: String, symbol: String, tint: Color, on: Bool, pick: () -> Void
        @State private var over = false
        @Environment(\.settingsKitScale) private var k
        public init(_ title: String, _ symbol: String, _ tint: Color, on: Bool, pick: @escaping () -> Void) {
            (self.title, self.symbol, self.tint, self.on, self.pick) = (title, symbol, tint, on, pick)
        }
        public var body: some View {
            Button(action: pick) {
                HStack(spacing: 9 * k) {
                    Image(systemName: symbol).font(.system(size: 11 * k, weight: .semibold)).foregroundStyle(.white)
                        .frame(width: 22 * k, height: 22 * k)
                        .background(RoundedRectangle(cornerRadius: 6 * k, style: .continuous).fill(tint.gradient))
                    Text(title).font(.system(size: 13 * k)).foregroundStyle(on ? Color.white : Color.primary)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 8 * k).padding(.vertical, 5 * k)
                .background(RoundedRectangle(cornerRadius: 7 * k, style: .continuous)
                    .fill(on ? Color.accentColor : Color.primary.opacity(over ? 0.07 : 0)))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .onHover { over = $0 }
            .animation(SettingsKit.fast, value: over)
            .animation(SettingsKit.fast, value: on)
            .accessibilityLabel(title)
            .accessibilityAddTraits(on ? .isSelected : [])
        }
    }

    public struct Page: Identifiable, Equatable {
        public let id: String, title: String, symbol: String, tint: Color
        public init(_ id: String, _ title: String, _ symbol: String, _ tint: Color) {
            (self.id, self.title, self.symbol, self.tint) = (id, title, symbol, tint)
        }
    }

    /// The whole window: the header card, the pages and the foot on the
    /// system's sidebar material, and the chosen page beside them. Command and
    /// a digit picks a page. With a `search`, a box under the header finds a
    /// setting on any of them. The window needs a see-through title bar.
    public struct Shell<Icon: View, Back: View, Content: View>: View {
        let facts: Facts, pages: [Page], icon: Icon, back: Back, content: (String) -> Content
        @ObservedObject private var search: Search
        @Binding var chosen: String
        @Binding var look: Look
        @Binding var size: Size
        @FocusState private var focused: String?
        @Environment(\.settingsKitScale) private var k

        public init(_ facts: Facts, pages: [Page], chosen: Binding<String>, look: Binding<Look>, size: Binding<Size>, search: Search? = nil,
                    @ViewBuilder icon: () -> Icon, @ViewBuilder back: () -> Back, @ViewBuilder content: @escaping (String) -> Content) {
            (self.facts, self.pages, self.icon, self.back, self.content) = (facts, pages, icon(), back(), content)
            self.search = search ?? Search([], pages: [])
            (_chosen, _look, _size) = (chosen, look, size)
        }

        public var body: some View {
            HStack(spacing: 0) {
                VStack(alignment: .leading, spacing: 2 * k) {
                    Header(facts, icon: { icon }, back: { back }).padding(.bottom, 8 * k)
                    if !search.pages.isEmpty { SearchField(search: search).padding(.bottom, 6 * k) }
                    if search.isOn { MatchList(search: search) } else {
                        ForEach(pages) { p in
                            PageRow(p.title, p.symbol, p.tint, on: p.id == chosen) {
                                chosen = p.id
                                if focused != nil { focused = p.id }   // the keyboard ring goes with the page
                            }
                            .focused($focused, equals: p.id)
                        }
                    }
                    Spacer(minLength: 8)
                    Foot(look: $look, size: $size)
                }
                .background { keys }
                .padding(.horizontal, 10 * k)
                .padding(.top, 40)   // clears the window buttons, which do not scale
                .padding(.bottom, 12 * k)
                .frame(width: 210 * k)
                .frame(maxHeight: .infinity)
                .background(VisualEffect(material: .sidebar).ignoresSafeArea())
                Divider()
                VStack(alignment: .leading, spacing: 0) {
                    Text(pages.first { $0.id == chosen }?.title ?? "").font(.system(size: 18 * k, weight: .semibold))
                        .padding(.horizontal, 20 * k).padding(.top, 40)
                    content(chosen).id(chosen).transition(.opacity).finds(search)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .background(Color(nsColor: .windowBackgroundColor))
                .animation(SettingsKit.fast, value: chosen)
            }
            .ignoresSafeArea(.container, edges: .top)
            .task(id: search.mark) { if let p = search.current?.page { chosen = p } }
        }

        /// The page beside this one, round to the other end.
        private func turn(_ by: Int) {
            guard let at = pages.firstIndex(where: { $0.id == chosen }) else { return }
            search.clear()
            chosen = pages[(at + by + pages.count) % pages.count].id
        }

        /// They work while the matches are in the place of the pages too.
        private var keys: some View {
            ZStack {
                ForEach(Array(pages.prefix(9).enumerated()), id: \.element.id) { i, p in
                    Button("") { search.clear(); chosen = p.id }.keyboardShortcut(KeyEquivalent(Character("\(i + 1)")), modifiers: .command)
                }
                Button("") { turn(-1) }.keyboardShortcut("[", modifiers: .command)
                Button("") { turn(1) }.keyboardShortcut("]", modifiers: .command)
                SizeKeys(size: $size)
                if !search.pages.isEmpty { SearchKeys(search: search) {} }
            }
            .opacity(0).focusable(false).accessibilityHidden(true)
        }
    }

    /// Command plus and minus step through the sizes, and Command 0 goes back
    /// to medium.
    struct SizeKeys: View {
        @Binding var size: Size
        var body: some View {
            Group {
                Button("") { size = size.moved(1) }.keyboardShortcut("=", modifiers: .command)
                Button("") { size = size.moved(1) }.keyboardShortcut("+", modifiers: .command)
                Button("") { size = size.moved(-1) }.keyboardShortcut("-", modifiers: .command)
                Button("") { size = .medium }.keyboardShortcut("0", modifiers: .command)
            }
            .opacity(0).focusable(false).accessibilityHidden(true)
        }
    }

    /// Theme and text size, at the foot of the sidebar.
    public struct Foot: View {
        @Binding var look: Look
        @Binding var size: Size
        @Environment(\.settingsKitScale) private var k
        public init(look: Binding<Look>, size: Binding<Size>) { (_look, _size) = (look, size) }
        public var body: some View {
            VStack(spacing: 6 * k) {
                SizePicker($size, wide: true)
                LookPicker($look, wide: true)
            }
        }
    }

    public struct LookPicker: View {
        @Binding var look: Look
        let wide: Bool
        @Environment(\.settingsKitScale) private var k
        /// `wide` fills the space there is.
        public init(_ look: Binding<Look>, wide: Bool = false) { (_look, self.wide) = (look, wide) }
        public var body: some View {
            Strip(all: Look.allCases, chosen: $look, wide: wide, hint: { $0 == .system ? "Follow the Mac's theme" : "\($0.title) theme" }) {
                Image(systemName: $0.symbol).font(.system(size: 11 * k, weight: .semibold))
            }
        }
    }

    public struct SizePicker: View {
        @Binding var size: Size
        @Environment(\.settingsKitScale) private var k
        let wide: Bool
        public init(_ size: Binding<Size>, wide: Bool = false) { (_size, self.wide) = (size, wide) }
        public var body: some View {
            Strip(all: Size.allCases, chosen: $size, wide: wide, cell: 22, hint: { "\($0.title) text" }) {
                Text("A").font(.system(size: $0.letter * k, weight: .semibold))
            }
        }
    }

    /// A few choices with one lit surface that slides to the chosen one.
    struct Strip<ID: Hashable & Identifiable, Face: View>: View {
        let all: [ID]
        @Binding var chosen: ID
        var wide = false, cell: CGFloat = 26
        let hint: (ID) -> String
        @ViewBuilder let face: (ID) -> Face
        @State private var over: ID?
        @Namespace private var place
        @Environment(\.settingsKitScale) private var k
        var body: some View {
            HStack(spacing: 2 * k) {
                ForEach(all) { one in
                    let on = one == chosen
                    Button { chosen = one } label: {
                        face(one).foregroundStyle(on ? Color.accentColor : Color.secondary)
                            .frame(minWidth: cell * k, maxWidth: wide ? .infinity : cell * k).frame(height: 22 * k)
                            .background {
                                let r = RoundedRectangle(cornerRadius: 5 * k, style: .continuous)
                                if on { r.fill(Color.accentColor.opacity(0.22)).matchedGeometryEffect(id: "lit", in: place) }
                                else if over == one { r.fill(Color.primary.opacity(0.08)) }
                            }
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .onHover { hover(one, $0) }
                    .help(hint(one))
                    .accessibilityLabel(hint(one))
                    .accessibilityAddTraits(on ? .isSelected : [])
                }
            }
            .padding(2 * k)
            .background(RoundedRectangle(cornerRadius: 7 * k, style: .continuous).fill(Color.primary.opacity(0.06)))
            .fixedSize(horizontal: !wide, vertical: true)
            .animation(SettingsKit.slow, value: chosen)
        }
        private func hover(_ one: ID, _ inside: Bool) {
            if inside { over = one } else if over == one { over = nil }
        }
    }

    /// The surface the header, the About page and the previews sit on.
    public struct Surface: ViewModifier {
        @Environment(\.settingsKitScale) private var k
        public init() {}
        public func body(content: Content) -> some View {
            let r = RoundedRectangle(cornerRadius: 10 * k, style: .continuous)
            return content.background(Color.primary.opacity(0.05)).clipShape(r).overlay(r.strokeBorder(Color.primary.opacity(0.09)))
        }
    }

    // MARK: The About page

    /// The last page of the sidebar: the live icon, the version, what the app
    /// costs, links, what is new, and where its files are. The settings search
    /// can land on "updates", "notes" and "places" here.
    public struct About<Icon: View, Back: View, Checker: View>: View {
        let facts: Facts, icon: Icon, back: Back, checker: Checker, notes: [Notes]
        @State private var open: Set<String>
        @State private var copied: String?
        @Environment(\.settingsKitScale) private var k

        /// `checker` is the update button. An app with its own updater passes
        /// that; the others pass `UpdateButton`.
        public init(_ facts: Facts, notes: [Notes] = Notes.bundled, @ViewBuilder icon: () -> Icon,
                    @ViewBuilder back: () -> Back, @ViewBuilder checker: () -> Checker) {
            (self.facts, self.notes, self.icon, self.back, self.checker) = (facts, notes, icon(), back(), checker())
            _open = State(initialValue: Set(notes.prefix(1).map(\.version)))
        }

        public var body: some View {
            ScrollView {
                VStack(alignment: .leading, spacing: 18 * k) {
                    hero
                    figures
                    links
                    if !notes.isEmpty { news.setting("notes") }
                    if facts.places.contains(where: \.exists) { places.setting("places") }
                    machine
                }
                .padding(.horizontal, 20 * k).padding(.vertical, 12 * k)
            }
            .font(.system(size: 13 * k))
        }

        private var hero: some View {
            HStack(spacing: 18 * k) {
                icon.frame(width: 84 * k, height: 84 * k).shadow(color: .black.opacity(0.25), radius: 8 * k, y: 3)
                VStack(alignment: .leading, spacing: 4 * k) {
                    Text(facts.name).font(.system(size: 24 * k, weight: .bold))
                    Text(facts.line).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 8 * k) {
                        Text("Version \(facts.version)").font(.system(size: 12 * k, weight: .medium)).monospacedDigit()
                        checker.setting("updates")
                    }
                    .padding(.top, 4 * k)
                }
                Spacer(minLength: 0)
            }
            .padding(18 * k).background(back).modifier(Surface())
        }

        private var figures: some View {
            // sys-monitor's figure takes in the widget and the helpers. Without
            // it the app measures itself, since it started.
            WithCost { day in
                VStack(spacing: 10 * k) {
                    HStack(spacing: 10 * k) {
                        figure(AppCost.percent(day?.day ?? OwnCost.cpu), day == nil ? "of one core" : "of one core, past day", "cpu", .blue)
                        figure("\(day?.mem ?? Int(OwnCost.memory / 1_048_576)) MB", "of memory", "memorychip", .teal)
                        figure(OwnCost.span(OwnCost.running), "running", "clock", .indigo)
                    }
                    if let day { CostDay(cost: day) }
                }
            }
        }

        private func figure(_ value: String, _ what: String, _ symbol: String, _ tint: Color) -> some View {
            VStack(alignment: .leading, spacing: 3 * k) {
                Image(systemName: symbol).font(.system(size: 13 * k, weight: .semibold)).foregroundStyle(tint).frame(height: 17 * k)
                Text(value).font(.system(size: 18 * k, weight: .semibold)).monospacedDigit().lineLimit(1).minimumScaleFactor(0.7)
                Text(what).font(.system(size: 11 * k)).foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, alignment: .leading).padding(12 * k).modifier(Surface())
        }

        private var links: some View {
            HStack(spacing: 10 * k) {
                LinkTile("Source", "chevron.left.forwardslash.chevron.right", facts.repo, "")
                LinkTile("Releases", "shippingbox", facts.repo, "/releases")
                LinkTile("Report a problem", "exclamationmark.bubble", facts.repo, "/issues/new")
                LinkTile("Licence", "doc.text", facts.repo, "/blob/HEAD/LICENSE")
            }
        }

        private var news: some View {
            section("What's new") {
                ForEach(notes.prefix(5)) { r in
                    let shown = open.contains(r.version)
                    VStack(alignment: .leading, spacing: 8 * k) {
                        Button { if shown { open.remove(r.version) } else { open.insert(r.version) } } label: {
                            HStack(spacing: 8 * k) {
                                Text(r.version).font(.system(size: 13 * k, weight: .semibold)).monospacedDigit()
                                if r.version == facts.version {
                                    Text("Installed").font(.system(size: 10 * k, weight: .semibold))
                                        .padding(.horizontal, 6 * k).padding(.vertical, 1 * k)
                                        .background(Capsule().fill(Color.accentColor.opacity(0.18)))
                                }
                                Spacer()
                                Text(r.date).foregroundStyle(.secondary).monospacedDigit()
                                Image(systemName: "chevron.right").font(.system(size: 10 * k, weight: .semibold))
                                    .foregroundStyle(.secondary).rotationEffect(.degrees(shown ? 90 : 0))
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityValue(shown ? "Open" : "Closed")
                        if shown { ForEach(Array(r.groups.enumerated()), id: \.offset) { _, g in group(g) } }
                    }
                    .padding(.vertical, 9 * k)
                    if r.id != notes.prefix(5).last?.id { Divider() }
                }
            }
            .animation(SettingsKit.slow, value: open)
        }

        private func group(_ g: Notes.Group) -> some View {
            let tint: Color = g.title == "Added" ? .green : g.title == "Fixed" ? .orange : .blue
            return VStack(alignment: .leading, spacing: 5 * k) {
                if !g.title.isEmpty { Text(g.title).font(.system(size: 11 * k, weight: .semibold)).foregroundStyle(tint) }
                ForEach(Array(g.items.enumerated()), id: \.offset) { _, item in
                    HStack(alignment: .firstTextBaseline, spacing: 7 * k) {
                        Circle().fill(tint.opacity(0.7)).frame(width: 4 * k, height: 4 * k).offset(y: -3 * k)
                        Text(LocalizedStringKey(item)).font(.system(size: 12 * k)).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            .transition(.opacity)
        }

        private var places: some View {
            section("On this Mac") {
                ForEach(facts.places.filter(\.exists)) { p in
                    HStack(spacing: 10 * k) {
                        Image(systemName: p.symbol).foregroundStyle(.secondary).frame(width: 18 * k)
                        Text(p.name).frame(width: 72 * k, alignment: .leading).lineLimit(1)
                        Text((p.url.path as NSString).abbreviatingWithTildeInPath)
                            .font(.system(size: 11 * k, design: .monospaced)).foregroundStyle(.secondary)
                            .lineLimit(1).truncationMode(.middle).textSelection(.enabled).help(p.url.path)
                        Spacer(minLength: 4 * k)
                        small(copied == p.name ? "checkmark" : "doc.on.doc", "Copy the path") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(p.url.path, forType: .string)
                            copied = p.name
                            Task { try? await Task.sleep(nanoseconds: 1_500_000_000); if copied == p.name { copied = nil } }
                        }
                        small("magnifyingglass", "Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([p.url]) }
                    }
                    .padding(.vertical, 6 * k)
                }
            }
        }

        private func small(_ symbol: String, _ hint: String, _ act: @escaping () -> Void) -> some View {
            Button(action: act) {
                Image(systemName: symbol).font(.system(size: 11 * k, weight: .medium)).foregroundStyle(.secondary)
                    .frame(width: 22 * k, height: 22 * k).contentShape(Rectangle())
            }
            .buttonStyle(.plain).help(hint).accessibilityLabel(hint)
        }

        private var machine: some View {
            let v = ProcessInfo.processInfo.operatingSystemVersion
            var chip = [CChar](repeating: 0, count: 128), n = 128
            sysctlbyname("machdep.cpu.brand_string", &chip, &n, nil, 0)
            return Text(([String(cString: chip)] + facts.machine + ["\(ProcessInfo.processInfo.physicalMemory >> 30) GB", "macOS \(v.majorVersion).\(v.minorVersion)"])
                .filter { !$0.isEmpty }.joined(separator: "  \u{00B7}  "))
                .font(.system(size: 11 * k)).foregroundStyle(.secondary).textSelection(.enabled).frame(maxWidth: .infinity)
        }

        private func section<C: View>(_ title: String, @ViewBuilder _ content: () -> C) -> some View {
            VStack(alignment: .leading, spacing: 6 * k) {
                Text(title).font(.system(size: 13 * k, weight: .semibold))
                VStack(alignment: .leading, spacing: 0) { content() }
                    .padding(.horizontal, 14 * k).padding(.vertical, 5 * k)
                    .frame(maxWidth: .infinity, alignment: .leading).modifier(Surface())
            }
        }
    }

    struct LinkTile: View {
        let title: String, symbol: String, url: URL
        @State private var over = false
        @Environment(\.settingsKitScale) private var k
        init(_ title: String, _ symbol: String, _ repo: URL, _ end: String) {
            (self.title, self.symbol, url) = (title, symbol, URL(string: repo.absoluteString + end) ?? repo)
        }
        var body: some View {
            Link(destination: url) {
                VStack(spacing: 6 * k) {
                    Image(systemName: symbol).font(.system(size: 15 * k, weight: .medium)).foregroundStyle(Color.accentColor).frame(height: 20 * k)
                    Text(title).font(.system(size: 11 * k, weight: .medium)).foregroundStyle(Color.primary).lineLimit(1).minimumScaleFactor(0.8).padding(.horizontal, 6 * k)
                }
                .frame(maxWidth: .infinity).frame(height: 58 * k)
                .background(Color.accentColor.opacity(over ? 0.12 : 0)).modifier(Surface())
            }
            .buttonStyle(.plain)
            .onHover { over = $0 }
            .animation(SettingsKit.fast, value: over)
            .help(url.absoluteString)
        }
    }

    /// "Check for updates", and what came of it in the same place.
    public struct UpdateButton: View {
        let facts: Facts
        @StateObject private var check = UpdateCheck()
        public init(_ facts: Facts) { self.facts = facts }
        public var body: some View {
            switch check.state {
            case .idle: Button("Check for updates") { check.run(facts) }.controlSize(.small)
            case .checking: ProgressView().controlSize(.small)
            case .current: Label("Up to date", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
            case .newer(let v, let page): Link(destination: page) { Label("Get \(v)", systemImage: "arrow.down.circle.fill") }
            case .unreleased: Text("No release yet").foregroundStyle(.secondary)
            case .failed:
                Label("GitHub did not answer", systemImage: "wifi.exclamationmark").foregroundStyle(.orange)
                Button("Try again") { check.run(facts) }.controlSize(.small)
            }
        }
    }
}

private struct SettingsKitScaleKey: EnvironmentKey { static let defaultValue: CGFloat = 1 }

public extension EnvironmentValues {
    /// The app's text size, 1 at medium. Every measurement in `SettingsKit` follows it.
    var settingsKitScale: CGFloat {
        get { self[SettingsKitScaleKey.self] }
        set { self[SettingsKitScaleKey.self] = newValue }
    }
}
