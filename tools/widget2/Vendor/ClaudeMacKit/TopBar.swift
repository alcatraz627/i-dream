import AppKit
import SwiftUI

/// The top of an app that has one window, with its tabs along the top and its
/// settings among them: the app's banner with the live icon and its state, the
/// theme, the text size and what the app costs, then the tabs.
///
/// It is the other shape of `SettingsKit.Shell`. An app whose only window is
/// Settings uses the sidebar; an app that has a window of its own puts Settings
/// in it as a tab, and never opens a second window for it.
///
/// `place` is one word for where the window is: a tab, or a page of Settings.
/// The bar is a view apart from the content, so an app that draws its tabs with
/// AppKit can use it too.
extension SettingsKit {
    /// The page the Settings tab opens on: the one that was open last.
    public static func settingsPage(in pages: [Page]) -> String {
        let last = UserDefaults.standard.string(forKey: "settings.last")
        return pages.first { $0.id == last }?.id ?? pages.first?.id ?? ""
    }

    public struct TopBar<Icon: View, Back: View>: View {
        let facts: Facts, state: String, tone: Color?, tabs: [Page], settings: [Page], search: Search?, icon: Icon, back: Back
        @Binding var place: String
        @Binding var look: Look
        @Binding var size: Size
        @Environment(\.settingsKitScale) private var k

        /// `tabs` are the app's own, and may end with an "about". `settings` are
        /// the pages of its Settings tab, which goes before About. `tone` colours
        /// a dot before the state, which says the same in words. A `search` puts
        /// its box beside the pages; the app marks its pages with `finds`.
        public init(_ facts: Facts, state: String, tone: Color? = nil, tabs: [Page], settings: [Page], place: Binding<String>,
                    look: Binding<Look>, size: Binding<Size>, search: Search? = nil, @ViewBuilder icon: () -> Icon, @ViewBuilder back: () -> Back) {
            (self.facts, self.state, self.tone, self.tabs, self.settings, self.search, self.icon, self.back) = (facts, state, tone, tabs, settings, search, icon(), back())
            (_place, _look, _size) = (place, look, size)
        }

        private var inSettings: Bool { settings.contains { $0.id == place } }
        private var all: [Page] {
            let gear = Page("settings", "Settings", "gearshape", .gray)
            guard !settings.isEmpty else { return tabs }
            return tabs.last?.id == "about" ? tabs.dropLast() + [gear, tabs[tabs.count - 1]] : tabs + [gear]
        }

        public var body: some View {
            VStack(spacing: 8 * k) {
                banner
                Tabs(all: all, chosen: Binding(get: { inSettings ? "settings" : place }, set: pick))
                if inSettings, let search {
                    FindRow(pages: settings, chosen: $place, search: search).transition(.opacity)
                } else if inSettings, settings.count > 1 {
                    Chips(all: settings, chosen: $place).transition(.opacity)
                }
            }
            .padding(.horizontal, 20 * k).padding(.top, 34).padding(.bottom, 8 * k)   // clears the window buttons
            .animation(SettingsKit.slow, value: inSettings)
            .task(id: place) {
                if settings.contains(where: { $0.id == place }) { UserDefaults.standard.set(place, forKey: "settings.last") } else { search?.clear() }
            }
            .background {
                // The usual keys, for when the menu bar is not this app's.
                Group {
                    Button("") { pick("settings") }.keyboardShortcut(",", modifiers: .command)
                    Button("") { step(1) }.keyboardShortcut(.tab, modifiers: .control)
                    Button("") { step(-1) }.keyboardShortcut(.tab, modifiers: [.control, .shift])
                }
                .opacity(0).focusable(false).accessibilityHidden(true)
                SizeKeys(size: $size)
                if let search { SearchKeys(search: search) { if !inSettings { pick("settings") } } }
                FirstFocus().frame(width: 0, height: 0).accessibilityHidden(true)
            }
        }

        /// The tab beside this one, round to the other end.
        private func step(_ by: Int) {
            let now = all.firstIndex { $0.id == (inSettings ? "settings" : place) } ?? 0
            pick(all[(now + by + all.count) % all.count].id)
        }

        private func pick(_ id: String) {
            place = id == "settings" ? SettingsKit.settingsPage(in: settings) : id
        }

        private var banner: some View {
            HStack(spacing: 11 * k) {
                icon.frame(width: 42 * k, height: 42 * k)
                VStack(alignment: .leading, spacing: 1 * k) {
                    Text(facts.name).font(.system(size: 15 * k, weight: .semibold))
                    HStack(spacing: 5 * k) {
                        if let tone { Circle().fill(tone).frame(width: 7 * k, height: 7 * k) }
                        Text(state).font(.system(size: 11.5 * k)).foregroundStyle(.secondary)
                    }
                }
                .lineLimit(1)
                Spacer(minLength: 8 * k)
                CostChip { place = "about" }
                HStack(spacing: 6 * k) { LookPicker($look); SizePicker($size) }
            }
            .padding(.horizontal, 12 * k).padding(.vertical, 10 * k)
            // The picture steps back where there are words or controls on it.
            .background(back.mask(LinearGradient(stops: [.init(color: .black.opacity(0.3), location: 0), .init(color: .black.opacity(0.3), location: 0.26),
                                                         .init(color: .black, location: 0.42), .init(color: .black, location: 0.56),
                                                         .init(color: .black.opacity(0.22), location: 0.7)], startPoint: .leading, endPoint: .trailing)))
            .modifier(Surface())
        }
    }

    /// Takes the keyboard when a window or a panel opens, and shows nothing. Without it a
    /// Mac set to move the keyboard between controls draws a thick ring round the
    /// first one, which looks chosen. Tab goes on from here as usual.
    public struct FirstFocus: NSViewRepresentable {
        public init() {}
        public final class Quiet: NSView {
            public override var acceptsFirstResponder: Bool { true }
            public override func viewDidMoveToWindow() {
                super.viewDidMoveToWindow()
                focusRingType = .none
                window?.initialFirstResponder = self
                DispatchQueue.main.async { [weak self] in if let self { self.window?.makeFirstResponder(self) } }
            }
        }
        public func makeNSView(context: Context) -> Quiet { Quiet() }
        public func updateNSView(_ view: Quiet, context: Context) {}
    }

    /// Tabs with an icon over each name, and one lit surface that slides to the
    /// chosen one. Command and a digit picks one.
    struct Tabs: View {
        let all: [Page]
        @Binding var chosen: String
        @State private var over: String?
        @Namespace private var spot
        @Environment(\.settingsKitScale) private var k

        var body: some View {
            HStack(spacing: 2 * k) {
                ForEach(Array(all.enumerated()), id: \.element.id) { i, t in
                    let on = t.id == chosen
                    Button { chosen = t.id } label: {
                        VStack(spacing: 3 * k) {
                            Image(systemName: t.symbol).font(.system(size: 14 * k, weight: .medium)).frame(height: 17 * k)
                                .foregroundStyle(on ? t.tint : Color.secondary)
                            Text(t.title).font(.system(size: 11 * k, weight: on ? .semibold : .medium)).lineLimit(1).minimumScaleFactor(0.8)
                                .foregroundStyle(on ? Color.primary : Color.secondary)
                        }
                        .frame(maxWidth: .infinity).frame(height: 42 * k)
                        .background {
                            let r = RoundedRectangle(cornerRadius: 7 * k, style: .continuous)
                            if on { r.fill(t.tint.opacity(0.18)).overlay(r.strokeBorder(t.tint.opacity(0.45))).matchedGeometryEffect(id: "lit", in: spot) }
                            else if over == t.id { r.fill(Color.primary.opacity(0.07)) }
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .keyboardShortcut(KeyEquivalent(Character("\(min(i + 1, 9))")), modifiers: .command)
                    .onHover { if $0 { over = t.id } else if over == t.id { over = nil } }
                    .help("\(t.title)  \u{2318}\(i + 1)")
                    .accessibilityLabel(t.title)
                    .accessibilityAddTraits(on ? .isSelected : [])
                }
            }
            .padding(3 * k)
            .background(RoundedRectangle(cornerRadius: 10 * k, style: .continuous).fill(Color.primary.opacity(0.05)))
            .animation(SettingsKit.slow, value: chosen)
            .animation(SettingsKit.fast, value: over)
        }
    }

    /// The pages of the Settings tab, as a row of small choices.
    struct Chips: View {
        let all: [Page]
        @Binding var chosen: String
        @State private var over: String?
        @Environment(\.settingsKitScale) private var k

        /// Whole names matter more than their pictures, so in a tight row the pictures go first.
        var body: some View {
            ViewThatFits(in: .horizontal) {
                row(pictures: true).fixedSize(horizontal: true, vertical: false)
                row(pictures: false)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .animation(SettingsKit.fast, value: chosen)
            .animation(SettingsKit.fast, value: over)
        }

        private func row(pictures: Bool) -> some View {
            HStack(spacing: (pictures ? 6 : 4) * k) {
                ForEach(all) { p in
                    let on = p.id == chosen
                    Button { chosen = p.id } label: {
                        HStack(spacing: 5 * k) {
                            if pictures { Image(systemName: p.symbol).font(.system(size: 10 * k, weight: .semibold)).foregroundStyle(on ? Color.white : p.tint) }
                            Text(p.title).font(.system(size: 12 * k, weight: .medium)).foregroundStyle(on ? Color.white : Color.primary).lineLimit(1)
                        }
                        .padding(.horizontal, (pictures ? 10 : 8) * k).padding(.vertical, 4.5 * k)
                        .background(Capsule().fill(on ? Color.accentColor : Color.primary.opacity(over == p.id ? 0.12 : 0.06)))
                        .contentShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .onHover { if $0 { over = p.id } else if over == p.id { over = nil } }
                    .accessibilityLabel(p.title)
                    .accessibilityAddTraits(on ? .isSelected : [])
                }
            }
        }
    }

    /// What this app costs the Mac, small, wherever its window has room. Absent
    /// without sys-monitor, which measures it.
    public struct CostChip: View {
        let open: () -> Void
        @State private var over = false
        @Environment(\.settingsKitScale) private var k
        public init(open: @escaping () -> Void) { self.open = open }

        /// Where the figure comes from; a test gives its own.
        nonisolated(unsafe) static var source: @Sendable () -> AppCost? = { read() }
        /// The last answer. Used on the main thread only.
        nonisolated(unsafe) static var known: AppCost?
        public nonisolated static func read() -> AppCost? { Bundle.main.bundleIdentifier.flatMap { AppCost.Sheet.read()?[$0] } }

        public var body: some View {
            WithCost { cost in
                if let c = cost {
                    Button(action: open) {
                        HStack(spacing: 5 * k) {
                            Image(systemName: c.isHeavy ? "exclamationmark.triangle.fill" : "gauge.with.dots.needle.0percent")
                                .foregroundStyle(c.isHeavy ? Color.orange : Color.secondary)
                            Text("\(AppCost.percent(c.day)) \u{00B7} \(c.mem) MB").monospacedDigit()
                        }
                        .font(.system(size: 10.5 * k, weight: .medium)).foregroundStyle(.secondary)
                        .padding(.horizontal, 8 * k).padding(.vertical, 5 * k)
                        .background(Capsule().fill(Color.primary.opacity(over ? 0.12 : 0.06)))
                        .contentShape(Capsule())
                    }
                    .buttonStyle(.plain).onHover { over = $0 }
                    .help("Average of one core over the past day, and memory now")
                    .accessibilityLabel("This app costs \(AppCost.percent(c.day)) of one core and \(c.mem) megabytes")
                    .fixedSize()
                }
            }
        }
    }

    /// Gives its content what this app costs, and asks again each minute while it is
    /// on screen. The file is read away from the main thread, so a slow disk holds
    /// up no window; until it answers, the content has the last figure known.
    struct WithCost<Content: View>: View {
        let content: (AppCost?) -> Content
        @State private var cost = CostChip.known
        init(@ViewBuilder content: @escaping (AppCost?) -> Content) { self.content = content }

        var body: some View {
            // A stack is there even when its content is not, so it still asks.
            ZStack { content(cost) }.task {
                while !Task.isCancelled {
                    let ask = CostChip.source
                    cost = await Task.detached { ask() }.value
                    CostChip.known = cost
                    try? await Task.sleep(nanoseconds: 60_000_000_000)
                }
            }
        }
    }

    /// The day by hour, for the About page: how much of a core the app took.
    /// An app with its own cards passes `card: false` and puts it in one of them.
    struct CostDay: View {
        let cost: AppCost
        var card = true
        @State private var over: Int?
        @Environment(\.settingsKitScale) private var k

        var body: some View {
            let bars = cost.bars(), top = max(bars.compactMap { $0 }.max() ?? 0, 0.001)
            VStack(alignment: .leading, spacing: 8 * k) {
                HStack {
                    Text(over.map(line) ?? "The past day").font(.system(size: 11.5 * k, weight: .medium))
                    Spacer()
                    if cost.widget > 0 { Text("Its widget \(AppCost.percent(cost.widget))").font(.system(size: 11 * k)).foregroundStyle(.secondary) }
                    if cost.isHeavy { Label("Heavy", systemImage: "exclamationmark.triangle.fill").font(.system(size: 11 * k)).foregroundStyle(.orange) }
                }
                .monospacedDigit()
                HStack(alignment: .bottom, spacing: 0) {
                    ForEach(Array(bars.enumerated()), id: \.offset) { i, v in
                        RoundedRectangle(cornerRadius: 1.5 * k)
                            .fill(v == nil ? Color.primary.opacity(0.12) : (cost.isHeavy ? Color.orange : .blue).opacity(over == i ? 1 : 0.6))
                            .frame(height: v.map { max(2, 38 * k * $0 / top) } ?? 1)
                            .padding(.horizontal, 1)
                            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
                            .contentShape(Rectangle())
                            .onHover { if $0 { over = i } else if over == i { over = nil } }
                    }
                }
                .frame(height: 40 * k)
            }
            .padding(12 * k)
            .modifier(Card(on: card))
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Processor use over the past day, \(AppCost.percent(cost.day)) of one core on average")
        }

        private struct Card: ViewModifier {
            let on: Bool
            func body(content: Content) -> some View { if on { content.modifier(Surface()) } else { content } }
        }

        private func line(_ i: Int) -> String {
            let at = Date().addingTimeInterval(Double(i - 23) * 3600)
            let hour = at.formatted(.dateTime.hour())
            return cost.bars()[i].map { "\(hour): \(AppCost.percent($0))" } ?? "\(hour): not running"
        }
    }
}
