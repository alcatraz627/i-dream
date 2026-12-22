import AppKit
import SwiftUI

/// The Settings window: a sidebar of pages, like the Mac's own System Settings, with the
/// chosen page beside it. Its rows come from the same list the dashboard's Settings page
/// draws (`SettingsExport`), so the two never disagree about what a control does.
final class SettingsWindow: NSObject, NSWindowDelegate {
    private let model: AppModel
    private let change: (String, String) -> Void
    private var window: NSWindow?
    /// Told when the window opens and closes.
    var onVisible: () -> Void = {}
    var isKey: Bool { window?.isKeyWindow ?? false }
    var isVisible: Bool { window?.isVisible ?? false }

    /// `change` applies one of the app's own settings: its key and its new value.
    init(model: AppModel, change: @escaping (String, String) -> Void) {
        self.model = model
        self.change = change
    }

    @MainActor func show() {
        if window == nil {
            let w = NSWindow(contentViewController: NSHostingController(rootView: SettingsView(model: model, change: change)))
            w.title = "i-dream Settings"
            w.styleMask = [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]
            w.titlebarAppearsTransparent = true
            DockPresence.decorate(w)
            w.setContentSize(NSSize(width: 800.sp, height: 640.sp))
            w.contentMinSize = NSSize(width: 720.sp, height: 480.sp)
            w.isReleasedWhenClosed = false
            w.delegate = self
            // On the screen under the pointer; the main one may be asleep.
            let under = NSScreen.screens.first { NSMouseInRect(NSEvent.mouseLocation, $0.frame, false) }
            if !w.setFrameUsingName("i-dream-settings"), let v = (under ?? NSScreen.main)?.visibleFrame {
                w.setFrameOrigin(NSPoint(x: v.midX - w.frame.width / 2, y: v.midY - w.frame.height / 2))
            }
            w.setFrameAutosaveName("i-dream-settings")
            window = w
        }
        // Read on every opening: the daily run and the command line change these too.
        model.settings.load()
        DockPresence.windowOpened()
        window?.makeKeyAndOrderFront(nil)
        onVisible()
        // Nothing starts with a focus ring; Tab still walks the controls.
        DispatchQueue.main.async { [weak self] in self?.window?.makeFirstResponder(nil) }
    }

    /// Lets go of the window, so a closed Settings holds no memory and moves nothing.
    func windowWillClose(_ note: Notification) {
        window?.contentViewController = nil
        window = nil
        onVisible()
        MainActor.assumeIsolated { DockPresence.windowClosed() }
    }
}

// MARK: - What the pages hold

enum SettingsPage: String, CaseIterable, Identifiable {
    case runs, usage, modules, look, general, keys, all, about
    var id: String { rawValue }
    private var spec: (String, String, Color) {
        switch self {
        case .runs: ("Schedule", "clock.fill", .blue)
        case .usage: ("Usage guard", "gauge.with.needle.fill", .orange)
        case .modules: ("Modules", "square.stack.3d.up.fill", .purple)
        case .look: ("Look", "paintpalette.fill", .pink)
        case .general: ("General", "gearshape.fill", .gray)
        case .keys: ("Keys", "keyboard.fill", .teal)
        case .all: ("Everything else", "list.bullet", .brown)
        case .about: ("About", "moon.stars.fill", .indigo)
        }
    }
    var title: String { spec.0 }
    var symbol: String { spec.1 }
    var tint: Color { spec.2 }
    /// The groups of `SettingsExport` drawn on this page.
    var groups: [String] { self == .runs ? ["when", "daily"] : self == .usage ? ["guard"] : self == .modules ? ["modules"] : [] }
}

/// One control as `SettingsExport` describes it.
struct SettingRow: Identifiable {
    var id: String, kind: String, title: String, detail: String?, applies: String?, reason: String?
    var enabled: Bool, on: Bool, value: String, unit: String?
    var choices: [(value: String, label: String)]
    init(_ d: [String: Any]) {
        id = d["key"] as? String ?? ""
        kind = d["kind"] as? String ?? ""
        title = d["title"] as? String ?? ""
        detail = d["detail"] as? String
        applies = ["restart": "after a daemon restart", "next-recon": "from the next daily read"][d["applies"] as? String ?? ""]
        reason = d["reason"] as? String
        enabled = d["enabled"] as? Bool ?? false
        on = d["value"] as? Bool ?? false
        value = d["value"] as? String ?? ""
        unit = d["unit"] as? String
        choices = (d["choices"] as? [[String: String]] ?? []).map { ($0["value"] ?? "", $0["label"] ?? "") }
    }
}

struct SettingGroup: Identifiable {
    var id: String, title: String, inactive: String?, rows: [SettingRow]
    init(_ d: [String: Any]) {
        id = d["id"] as? String ?? ""
        title = d["title"] as? String ?? ""
        inactive = d["inactive"] as? String
        rows = (d["rows"] as? [[String: Any]] ?? []).map(SettingRow.init)
    }

    /// The same rows, each showing what was asked of it while that saves.
    func asked(_ values: [String: String]) -> SettingGroup {
        var g = self
        for i in g.rows.indices { if let v = values[g.rows[i].id] { g.rows[i].value = v; g.rows[i].on = v == "true" } }
        return g
    }
}

/// One thing the search can find, and the page it is on.
struct SettingFound: Identifiable {
    var id: String, title: String, page: SettingsPage, words: String = ""
}

// MARK: - The view

struct SettingsView: View {
    @ObservedObject var model: AppModel
    @ObservedObject var settings: SettingsModel
    var change: (String, String) -> Void
    /// The probe draws one page whatever was last open.
    var only: SettingsPage?

    @AppStorage("ui.settingsPage") private var kept = SettingsPage.runs.rawValue
    @AppStorage("ui.scale") private var scale = UIScale.standard.rawValue
    @AppStorage("ui.appearance") private var appearance = "system"
    @AppStorage(Looks.themeKey) private var look = Looks.defaultTheme
    @AppStorage(Looks.shuffleKey) private var shuffle = false
    @AppStorage(DockPresence.switcherKey) private var dock = DockPresence.switcherDefault
    /// The page a search result is on, until the search is cleared or the result is opened.
    @State private var peek: SettingsPage?
    @State private var query = ""
    @State private var at = 0
    @State private var forgot = false
    @FocusState private var searching: Bool

    init(model: AppModel, only: SettingsPage? = nil, query: String = "", change: @escaping (String, String) -> Void) {
        self.model = model
        self.settings = model.settings
        self.only = only
        self.change = change
        _query = State(initialValue: query)
    }

    private var page: SettingsPage {
        if let only { return only }
        return peek ?? SettingsPage(rawValue: kept) ?? .runs
    }
    private func open(_ p: SettingsPage) { peek = nil; kept = p.rawValue }

    var body: some View {
        let doc = SettingsExport.build(settings, jobs: model.record?.jobs ?? [], dock: dock, cli: settings.binary())
        let groups = (doc["groups"] as? [[String: Any]] ?? []).map(SettingGroup.init).map { $0.asked(settings.asked) }
        let all = doc["all"] as? [String: Any]
        let found = matches(groups, all)
        let hit = found.isEmpty ? nil : found[min(at, found.count - 1)]
        HStack(spacing: 0) {
            sidebar(found)
            Rectangle().fill(P.hair).frame(width: 1)
            VStack(alignment: .leading, spacing: 0) {
                Text(page.title).font(F.page).foregroundStyle(P.fg)
                    .padding(.horizontal, 24.sp).padding(.top, 40.sp).padding(.bottom, 10.sp)
                preview(groups).padding(.horizontal, 24.sp).padding(.bottom, 12.sp)
                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(alignment: .leading, spacing: 16.sp) {
                            if !page.groups.isEmpty { state(groups) }
                            content(groups, all, hit?.id)
                        }
                        .padding(.horizontal, 24.sp).padding(.bottom, 24.sp)
                    }
                    .onChange(of: hit?.id) { _, id in if let id { withAnimation(Motion.slow) { proxy.scrollTo(id, anchor: .center) } } }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(P.win)
        }
        .ignoresSafeArea(.container, edges: .top)
        .background(shortcuts(found))
        // Every measurement follows the size, so the views are made again when it changes.
        .id(scale)
    }

    // MARK: the sidebar

    private func sidebar(_ found: [SettingFound]) -> some View {
        VStack(alignment: .leading, spacing: 2.sp) {
            DreamHeader(record: model.record).padding(.bottom, 8.sp)
            HStack(spacing: 6.sp) {
                Image(systemName: "magnifyingglass").font(F.meta).foregroundStyle(P.fg2)
                TextField("Search  ⌘F", text: $query).textFieldStyle(.plain).font(F.body).focused($searching)
                    // The first esc clears the search, the second leaves it.
                    .onExitCommand { if query.isEmpty { searching = false } else { query = "" } }
                    .onSubmit { if !found.isEmpty { open(found[min(at, found.count - 1)].page) } }
                    .onKeyPress(.downArrow) { step(1, found); return .handled }
                    .onKeyPress(.upArrow) { step(-1, found); return .handled }
                    // Clearing the search goes back to the page that was open.
                    .onChange(of: query) { _, _ in at = 0; peek = matchesNow().first?.page }
                if !query.isEmpty {
                    Button { query = "" } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(P.fg2) }
                        .buttonStyle(.plain).help("Clear the search").accessibilityLabel("Clear the search")
                }
            }
            .padding(.horizontal, 8.sp).padding(.vertical, 6.sp)
            .background(RoundedRectangle(cornerRadius: 7.sp, style: .continuous).fill(P.card2))
            .padding(.bottom, 6.sp)
            if query.isEmpty {
                ForEach(SettingsPage.allCases) { p in PageRow(page: p, on: p == page) { open(p) } }
            } else {
                Text(found.isEmpty ? "Nothing matches" : "\(min(at, found.count - 1) + 1) of \(found.count)").font(F.meta).foregroundStyle(P.fg2).padding(.horizontal, 6.sp)
                ScrollView {
                    VStack(alignment: .leading, spacing: 2.sp) {
                        ForEach(Array(found.enumerated()), id: \.element.id) { i, f in
                            FoundRow(found: f, on: i == at) { at = i; open(f.page) }
                        }
                    }
                }
            }
            Spacer(minLength: 0)
            // The same three rows, in the same order, as the foot of the dashboard's sidebar.
            VStack(spacing: 6.sp) {
                PickStrip(name: "Look", value: look, options: Looks.order.map { ($0, Looks.name($0)) }, height: 26) { id, over in LookArt(theme: id, dark: isDark, lift: over).padding(2.sp) } pick: { change(Looks.themeKey, $0) }
                PickStrip(name: "Text size", value: scale, options: UIScale.allCases.map { ($0.rawValue, $0.name) }) { id, _ in
                    Text("A").font(.system(size: UIScale(rawValue: id)!.letter, weight: id == scale ? .bold : .medium))
                } pick: { change("ui.scale", $0) }
                PickStrip(name: "Appearance", value: appearance, options: [("light", "Light"), ("dark", "Dark"), ("system", "Follow the system")]) { id, _ in
                    Image(systemName: ["light": "sun.max", "dark": "moon"][id] ?? "display").font(.system(size: 11.ic, weight: .semibold))
                } pick: { change("ui.appearance", $0) }
            }
            .padding(.bottom, 12.sp)
        }
        .padding(.horizontal, 10.sp).padding(.top, 40.sp)
        .frame(width: 208.sp)
        .frame(maxHeight: .infinity)
        .background(VisualEffect(material: .sidebar).ignoresSafeArea())
    }

    // MARK: the pages

    @ViewBuilder private func content(_ groups: [SettingGroup], _ all: [String: Any]?, _ hit: String?) -> some View {
        switch page {
        case .runs, .usage, .modules:
            ForEach(groups.filter { page.groups.contains($0.id) }) { g in
                SettingCard(title: page.groups.count > 1 ? g.title : nil) {
                    if let why = g.inactive { CardText(why); CardRule() }
                    ForEach(Array(g.rows.enumerated()), id: \.element.id) { i, r in
                        if i > 0 { CardRule() }
                        ControlRow(row: r, hit: hit == r.id, revision: settings.revision, quiet: g.inactive != nil) { send(r, $0) }.id(r.id)
                    }
                }
            }
        case .look:
            SettingCard(title: "Dashboard look") {
                LazyVGrid(columns: [GridItem(.flexible(), spacing: 12.sp), GridItem(.flexible())], spacing: 12.sp) {
                    ForEach(Looks.order, id: \.self) { t in
                        LookTile(theme: t, dark: isDark, on: look == t) { change(Looks.themeKey, t) }
                    }
                }
                .padding(12.sp)
            }
            .id("look")
            SettingCard {
                LineRow("New look each time", "Picks one at random when the dashboard opens", hit: hit == "shuffle") {
                    HStack(spacing: 12.sp) {
                        Button { change(Looks.themeKey, Looks.another(than: look)) } label: { Label("Roll now", systemImage: "dice") }
                        Toggle("New look each time", isOn: Binding(get: { shuffle }, set: { change(Looks.shuffleKey, $0 ? "true" : "false") })).toggleStyle(.switch).labelsHidden()
                    }
                }.id("shuffle")
                CardRule()
                LineRow("Appearance", hit: hit == "appearance") { appearancePicker }.id("appearance")
                CardRule()
                LineRow("Text size", hit: hit == "size") { sizePicker }.id("size")
            }
        case .general:
            SettingCard {
                LineRow("Show in Dock and app switcher", "While a window is open", hit: hit == "dock") {
                    Toggle("Show in Dock and app switcher", isOn: Binding(get: { dock }, set: { change(DockPresence.switcherKey, $0 ? "true" : "false") })).toggleStyle(.switch).labelsHidden()
                }.id("dock")
                CardRule()
                LineRow("What counts as new", "Changes since you last closed the menu", hit: hit == "forget") {
                    Button { change("lastLook.forget", ""); forgot = true } label: { Label(forgot ? "Forgotten" : "Forget my last look", systemImage: forgot ? "checkmark" : "clock.arrow.circlepath") }
                }.id("forget")
            }
            SettingCard(title: "Refresh") { CardText("Every 20 seconds while something is open, every 2 minutes otherwise, and not while the display sleeps") }
        case .keys:
            ForEach(KeyList.all, id: \.title) { group in
                SettingCard(title: group.title) {
                    ForEach(Array(group.rows.enumerated()), id: \.offset) { i, k in
                        if i > 0 { CardRule() }
                        LineRow(k.does, hit: hit == "key-\(group.title)-\(i)") {
                            HStack(spacing: 4.sp) { ForEach(k.keys, id: \.self) { KeyCap(text: $0) } }
                        }.id("key-\(group.title)-\(i)")
                    }
                }
            }
        case .all:
            if let all {
                ForEach(["left", "right"], id: \.self) { side in
                    ForEach(Array((all[side] as? [[String: Any]] ?? []).enumerated()), id: \.offset) { n, s in
                        SettingCard(title: s["title"] as? String, note: s["note"] as? String) {
                            ForEach(Array((s["rows"] as? [[String]] ?? []).enumerated()), id: \.offset) { i, r in
                                if i > 0 { CardRule() }
                                LineRow(r[0], hit: hit == "\(side)-\(n)-\(i)") {
                                    Text(r[1]).font(F.meta).foregroundStyle(P.fg2).multilineTextAlignment(.trailing).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                                }.id("\(side)-\(n)-\(i)")
                            }
                        }
                    }
                }
            } else { state(groups) }
        case .about: AboutPage(model: model)
        }
    }

    /// What failed, what is running, what just saved, and the restart a change waits for.
    @ViewBuilder private func state(_ groups: [SettingGroup]) -> some View {
        if let e = settings.error {
            HStack(alignment: .firstTextBaseline) {
                Label(e, systemImage: "exclamationmark.triangle.fill").font(F.body).foregroundStyle(P.red).fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                if settings.doc == nil { Button { settings.load() } label: { Label("Try again", systemImage: "arrow.clockwise") } }
            }
        } else if let b = settings.busy { Busy(text: b) }
        else if settings.doc == nil { Busy(text: "Reading the settings").afterDelay(1) }
        else if let n = settings.notice { Label(n.prefix(1).uppercased() + n.dropFirst(), systemImage: "checkmark").font(F.meta).foregroundStyle(P.green) }
        if !settings.pendingRestart.isEmpty {
            SettingCard {
                LineRow("\(plural(settings.pendingRestart.count, "change")) waiting for a daemon restart") {
                    Button { settings.restartDaemon() } label: { Label("Restart daemon", systemImage: "arrow.clockwise") }.disabled(settings.busy != nil)
                }
            }
        }
    }

    /// The thing a page changes, drawn from the app's own data, above its controls.
    @ViewBuilder private func preview(_ groups: [SettingGroup]) -> some View {
        if page == .runs, let run = settings.doc?.daily_run { DayLine(run: run.settings, jobs: model.record?.jobs ?? [], now: model.record?.now ?? Date()) }
        if page == .modules, let r = model.record { WeekLine(record: r) }
    }

    // MARK: changing things

    private func send(_ r: SettingRow, _ value: String) {
        guard settings.busy == nil, r.enabled else { return }
        switch r.kind {
        case "schedule": settings.setSchedule(r.id, on: value == "true")
        case "usageGuard": settings.setUsageGuard(value == "true")
        default:
            guard let d = settings.doc, SettingsExport.valid(r.id, value, in: d) else { return }
            settings.set(r.id, value)
        }
    }

    private var isDark: Bool {
        appearance == "dark" || appearance != "light" && NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
    }
    private var appearancePicker: some View {
        Picker("Appearance", selection: Binding(get: { appearance }, set: { change("ui.appearance", $0) })) {
            Text("Light").tag("light"); Text("Dark").tag("dark"); Text("System").tag("system")
        }.pickerStyle(.segmented).labelsHidden().fixedSize()
    }
    private var sizePicker: some View {
        Picker("Text size", selection: Binding(get: { scale }, set: { change("ui.scale", $0) })) {
            ForEach(UIScale.allCases) { Text($0.name).tag($0.rawValue) }
        }.pickerStyle(.segmented).labelsHidden().fixedSize()
    }

    // MARK: search and keys

    private func matchesNow() -> [SettingFound] {
        let doc = SettingsExport.build(settings, jobs: model.record?.jobs ?? [], dock: dock, cli: nil)
        return matches((doc["groups"] as? [[String: Any]] ?? []).map(SettingGroup.init), doc["all"] as? [String: Any])
    }

    /// Everything that holds every word typed, an exact name first.
    func matches(_ groups: [SettingGroup], _ all: [String: Any]?) -> [SettingFound] {
        let words = query.lowercased().split(separator: " ").map(String.init)
        guard !words.isEmpty else { return [] }
        var items = SettingsPage.allCases.map { SettingFound(id: "page-" + $0.id, title: $0.title, page: $0) }
        for p in SettingsPage.allCases { for g in groups where p.groups.contains(g.id) { items += g.rows.map { SettingFound(id: $0.id, title: $0.title, page: p, words: ($0.detail ?? "") + " " + g.title) } } }
        items += [
            .init(id: "look", title: "Dashboard look", page: .look, words: "theme librarium star atlas survey culture palette colour"),
            .init(id: "shuffle", title: "New look each time", page: .look, words: "random dice roll shuffle surprise theme"),
            .init(id: "appearance", title: "Appearance", page: .look, words: "theme dark light system night"),
            .init(id: "size", title: "Text size", page: .look, words: "scale bigger smaller zoom large small"),
            .init(id: "dock", title: "Show in Dock and app switcher", page: .general, words: "cmd tab icon"),
            .init(id: "forget", title: "What counts as new", page: .general, words: "forget my last look reset seen"),
            .init(id: "notes", title: "What's new", page: .about, words: "changelog release notes version update"),
            .init(id: "places", title: "On this Mac", page: .about, words: "path folder file config log where"),
        ]
        for g in KeyList.all { for (i, k) in g.rows.enumerated() { items.append(.init(id: "key-\(g.title)-\(i)", title: k.does, page: .keys, words: "key shortcut " + k.keys.joined(separator: " "))) } }
        for side in ["left", "right"] {
            for (n, s) in (all?[side] as? [[String: Any]] ?? []).enumerated() {
                for (i, r) in (s["rows"] as? [[String]] ?? []).enumerated() { items.append(.init(id: "\(side)-\(n)-\(i)", title: r[0], page: .all, words: r[1] + " " + (s["title"] as? String ?? ""))) }
            }
        }
        let whole = words.joined(separator: " ")
        let hits = items.filter { f in let hay = (f.title + " " + f.words).lowercased(); return words.allSatisfy { hay.contains($0) } }
        return hits.filter { $0.title.lowercased() == whole } + hits.filter { $0.title.lowercased() != whole }
    }

    private func step(_ d: Int, _ found: [SettingFound]) {
        guard !found.isEmpty else { return }
        at = (at + d + found.count) % found.count
        peek = found[at].page
    }

    private func turn(_ d: Int) {
        let all = SettingsPage.allCases, i = all.firstIndex(of: page) ?? 0
        query = ""
        open(all[(i + d + all.count) % all.count])
    }

    private func shortcuts(_ found: [SettingFound]) -> some View {
        Group {
            Button("") { searching = true }.keyboardShortcut("f")
            Button("") { searching = true }.keyboardShortcut("k")
            Button("") { step(1, found) }.keyboardShortcut("g")
            Button("") { step(-1, found) }.keyboardShortcut("g", modifiers: [.command, .shift])
            Button("") { query = ""; open(.keys) }.keyboardShortcut("/")
            Button("") { turn(-1) }.keyboardShortcut("[")
            Button("") { turn(1) }.keyboardShortcut("]")
            Button("") { size(1) }.keyboardShortcut("+")
            Button("") { size(1) }.keyboardShortcut("=")
            Button("") { size(-1) }.keyboardShortcut("-")
            Button("") { change("ui.scale", UIScale.standard.rawValue) }.keyboardShortcut("0")
            ForEach(Array(SettingsPage.allCases.enumerated()), id: \.element) { i, p in
                Button("") { query = ""; open(p) }.keyboardShortcut(KeyEquivalent(Character("\(i + 1)")))
            }
        }
        .opacity(0).allowsHitTesting(false).accessibilityHidden(true)
    }

    private func size(_ d: Int) {
        change("ui.scale", (UIScale(rawValue: scale) ?? .standard).moved(d).rawValue)
    }
}

/// Every key, by where it works.
enum KeyList {
    struct Group { var title: String; var rows: [(keys: [String], does: String)] }
    static let all: [Group] = [
        Group(title: "Menu", rows: [(["↑", "↓"], "Move, also j and k"), (["return"], "Open"), (["esc"], "Close"), (["⌘K"], "Search everything"), (["⌘1", "to", "⌘5"], "Open a dashboard page")]),
        Group(title: "Dashboard", rows: [
            (["↑", "↓"], "Move in a list, also j and k"), (["return"], "Open"), (["esc"], "Back out"), (["⌘K"], "Search everything"), (["⌘F"], "Search this page"),
            (["⌘G", "⇧⌘G"], "Next and previous result"), (["⌘1", "to", "⌘5"], "Change page"), (["⌥↑", "⌥↓"], "Previous and next page"), (["⌘[", "⌘]"], "Back and forward"), (["⌘+", "⌘−", "⌘0"], "Text size, or the map's zoom on Patterns"),
            (["⌘R"], "Refresh"), (["⌘/"], "Every key on this page"),
        ]),
        Group(title: "Settings", rows: [(["⌘,"], "Open Settings"), (["⌘F"], "Search"), (["⌘1", "to", "⌘8"], "Change page"), (["⌘[", "⌘]"], "Previous and next page"), (["⌘+", "⌘−", "⌘0"], "Text size"), (["⌘W"], "Close")]),
    ]
}

// MARK: - Rows and cards

struct SettingCard<C: View>: View {
    var title: String?
    var note: String?
    @ViewBuilder var content: C
    init(title: String? = nil, note: String? = nil, @ViewBuilder _ content: () -> C) { self.title = title; self.note = note; self.content = content() }
    var body: some View {
        VStack(alignment: .leading, spacing: 7.sp) {
            if let title {
                HStack(alignment: .firstTextBaseline, spacing: 8.sp) {
                    Text(title).font(F.title).foregroundStyle(P.fg)
                    if let note { Text(note).font(F.meta).foregroundStyle(P.fg2) }
                }
            }
            VStack(alignment: .leading, spacing: 0) { content }
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(P.card)
                // A highlighted first or last row keeps the card's round corners.
                .clipShape(RoundedRectangle(cornerRadius: 10.sp, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 10.sp, style: .continuous).strokeBorder(P.hair, lineWidth: 0.5))
        }
    }
}

/// A whole point tall: half a point falls between the pixels of an ordinary display.
struct CardRule: View { var body: some View { Rectangle().fill(P.hair).frame(height: 1).padding(.leading, 14.sp) } }

struct CardText: View {
    var text: String
    init(_ t: String) { text = t }
    var body: some View { Text(text).font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true).padding(14.sp) }
}

/// A name, what it means, and its control at the right.
struct LineRow<C: View>: View {
    var title: String, detail: String?, tag: String?, hit: Bool
    @ViewBuilder var control: C
    init(_ title: String, _ detail: String? = nil, tag: String? = nil, hit: Bool = false, @ViewBuilder _ control: () -> C) {
        self.title = title; self.detail = detail; self.tag = tag; self.hit = hit; self.control = control()
    }
    var body: some View {
        HStack(alignment: .center, spacing: 16.sp) {
            VStack(alignment: .leading, spacing: 2.sp) {
                HStack(alignment: .firstTextBaseline, spacing: 7.sp) {
                    Text(title).font(F.body).foregroundStyle(P.fg).fixedSize(horizontal: false, vertical: true)
                    if let tag { Text(tag).font(F.label).foregroundStyle(P.amber).padding(.horizontal, 6.sp).padding(.vertical, 1).background(Capsule().fill(P.amber.opacity(0.14))) }
                }
                if let detail { Text(detail).font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true) }
            }
            Spacer(minLength: 0)
            control
        }
        .padding(.horizontal, 14.sp).padding(.vertical, 10.sp)
        .background(hit ? P.sel : .clear)
    }
}

/// One of `SettingsExport`'s controls: a switch, a list of choices or a whole number.
private struct ControlRow: View {
    var row: SettingRow
    var hit: Bool
    var revision: Int
    /// The card has already said why nothing on it can be used.
    var quiet: Bool
    var send: (String) -> Void
    @State private var typed = ""
    @FocusState private var typing: Bool

    /// A whole number is saved; anything else goes back to the saved one.
    private func save() {
        let n = typed.replacingOccurrences(of: ",", with: "").trimmingCharacters(in: .whitespaces)
        if let v = Int(n), v >= 0 { if String(v) != row.value { send(String(v)) } } else { typed = row.value }
    }

    var body: some View {
        // A switched-off control says why under it, except for a wait of a moment.
        let why = row.enabled || quiet || row.reason?.hasPrefix("Waiting") == true ? nil : row.reason
        LineRow(row.title, [row.detail, why].compactMap { $0 }.joined(separator: "\n").nonEmpty, tag: row.applies, hit: hit) {
            Group {
                switch row.kind {
                case "choice":
                    Picker(row.title, selection: Binding(get: { row.value }, set: send)) { ForEach(row.choices, id: \.value) { Text($0.label).tag($0.value) } }
                        .labelsHidden().fixedSize()
                case "number":
                    HStack(spacing: 6.sp) {
                        TextField(row.title, text: $typed).multilineTextAlignment(.trailing).monospacedDigit().frame(width: 90.sp).labelsHidden()
                            .focused($typing).onSubmit(save)
                            .onChange(of: typing) { _, on in if !on { save() } }
                        Text(row.unit ?? "").font(F.meta).foregroundStyle(P.fg2)
                    }
                    .onAppear { typed = row.value }
                    .onChange(of: revision) { _, _ in if !typing { typed = row.value } }
                    .onChange(of: row.value) { _, v in if !typing { typed = v } }
                default:
                    Toggle(row.title, isOn: Binding(get: { row.on }, set: { send($0 ? "true" : "false") })).toggleStyle(.switch).labelsHidden()
                }
            }
            .disabled(!row.enabled)
            .help(row.reason ?? "")
        }
    }
}

private extension String { var nonEmpty: String? { isEmpty ? nil : self } }

private struct PageRow: View {
    var page: SettingsPage, on: Bool, act: () -> Void
    @State private var over = false
    var body: some View {
        Button(action: act) {
            HStack(spacing: 8.sp) {
                Image(systemName: page.symbol).font(.system(size: 11 * F.k, weight: .semibold)).foregroundStyle(.white)
                    .frame(width: 22 * F.k, height: 22 * F.k)
                    .background(RoundedRectangle(cornerRadius: 6.sp, style: .continuous).fill(page.tint.gradient))
                Text(page.title).font(F.body).foregroundStyle(on ? .white : P.fg)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 7.sp).padding(.vertical, 4.sp)
            .background(RoundedRectangle(cornerRadius: 7.sp, style: .continuous).fill(on ? Color.accentColor : over ? P.card2 : .clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).onHover { over = $0 }.animation(Motion.fast, value: over)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

private struct FoundRow: View {
    var found: SettingFound, on: Bool, act: () -> Void
    var body: some View {
        Button(action: act) {
            HStack(spacing: 8.sp) {
                Image(systemName: found.page.symbol).font(F.meta).foregroundStyle(found.page.tint).frame(width: 18.sp)
                VStack(alignment: .leading, spacing: 0) {
                    Text(found.title).font(F.body).foregroundStyle(P.fg).multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true)
                    Text(found.page.title).font(F.meta).foregroundStyle(P.fg2)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 6.sp).padding(.vertical, 4.sp)
            .background(RoundedRectangle(cornerRadius: 6.sp, style: .continuous).fill(on ? P.sel : .clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

/// A row of choices with one mark behind the picked one. The mark travels from the old
/// choice to the new, so a pick reads as one thing replacing another.
private struct PickStrip<Face: View>: View {
    var name: String, value: String
    var options: [(id: String, label: String)]
    var height: CGFloat = 22
    /// A choice's face, and whether the pointer is on it.
    @ViewBuilder var face: (String, Bool) -> Face
    var pick: (String) -> Void
    @State private var over: String?
    @Namespace private var marks
    var body: some View {
        HStack(alignment: .center, spacing: 1) {
            ForEach(options, id: \.id) { o in
                choice(o.id, o.label)
            }
        }
        .padding(2.sp)
        .background(RoundedRectangle(cornerRadius: 7.sp, style: .continuous).fill(P.card2.opacity(0.7)))
        .animation(Motion.slow, value: value).animation(Motion.fast, value: over)
    }

    private func choice(_ id: String, _ label: String) -> some View {
        let on = id == value, lit = over == id
        let ink: Color = on ? Color.accentColor : lit ? P.fg : P.fg2
        return Button { pick(id) } label: {
            face(id, lit).foregroundStyle(ink)
                .frame(maxWidth: .infinity).frame(height: height * UIScale.current.space)
                .background { if on { mark } }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain).help("\(name): \(label)").accessibilityLabel("\(name) \(label)").accessibilityAddTraits(on ? .isSelected : [])
        .onHover { inside in if inside { over = id } else if over == id { over = nil } }
    }

    private var mark: some View {
        let shape = RoundedRectangle(cornerRadius: 5.sp, style: .continuous)
        return shape.fill(Color.accentColor.opacity(0.18)).overlay(shape.strokeBorder(Color.accentColor.opacity(0.7), lineWidth: 1))
            .matchedGeometryEffect(id: "mark", in: marks)
    }
}

/// A look's small scene, the same drawing the dashboard shows. Still at rest; it rises a little under the pointer.
private struct LookArt: View {
    var theme: String, dark: Bool, lift = false
    private static var read: [String: NSImage] = [:]
    private var image: NSImage? {
        let file = "web/themes/\(theme)/thumb-\(dark ? "dark" : "light").svg"
        if let i = Self.read[file] { return i }
        let i = Bundle.main.resourceURL.flatMap { NSImage(contentsOf: $0.appendingPathComponent(file)) }
        Self.read[file] = i
        return i
    }
    var body: some View {
        Group { if let image { Image(nsImage: image).resizable().interpolation(.high) } else { P.card2 } }
            .scaledToFit()
            .clipShape(RoundedRectangle(cornerRadius: 4.sp, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 4.sp, style: .continuous).strokeBorder(P.hair, lineWidth: 0.5))
            .scaleEffect(lift && !Motion.reduced ? 1.05 : 1)
            .accessibilityHidden(true)
    }
}

struct KeyCap: View {
    var text: String
    var body: some View {
        if text == "to" { Text(text).font(F.meta).foregroundStyle(P.fg2) }
        else {
            Text(text).font(.system(size: 11 * F.k, weight: .medium)).foregroundStyle(P.fg).padding(.horizontal, 6.sp).padding(.vertical, 2.sp)
                .background(RoundedRectangle(cornerRadius: 5.sp, style: .continuous).fill(P.card2))
                .overlay(RoundedRectangle(cornerRadius: 5.sp, style: .continuous).strokeBorder(P.hair, lineWidth: 0.5))
        }
    }
}

// MARK: - Previews

/// The next day on a line: when the daily run starts, its second try, and now.
private struct DayLine: View {
    var run: ConfigDoc.DailyRun.Settings
    var jobs: [JobRow]
    var now: Date

    var body: some View {
        let cal = Calendar.current
        let share = Double(cal.component(.hour, from: now) * 60 + cal.component(.minute, from: now)) / 1440
        let tuesday = cal.component(.weekday, from: now) == 3
        let marks = [(run.first_at, "First run", P.blue), (run.second_at, "Second try", P.violet)] + (tuesday ? [(run.tuesday_at, "Tuesday run", P.teal)] : [])
        VStack(alignment: .leading, spacing: 0) {
            GeometryReader { g in
                ZStack(alignment: .topLeading) {
                    Capsule().fill(LinearGradient(colors: [P.violet.opacity(0.35), P.blue.opacity(0.25), P.amber.opacity(0.35), P.blue.opacity(0.25), P.violet.opacity(0.35)], startPoint: .leading, endPoint: .trailing))
                        .frame(height: 6.sp).offset(y: 27.sp)
                    ForEach([0, 6, 12, 18, 24], id: \.self) { h in
                        Text(String(format: "%02d", h % 24)).font(F.label).foregroundStyle(P.fg2).monospacedDigit().fixedSize()
                            .frame(width: 24.sp).position(x: min(max(g.size.width * Double(h) / 24, 10), g.size.width - 10), y: 50)
                    }
                    ForEach(marks, id: \.1) { at, name, tint in
                        let x = g.size.width * minutes(at) / 1440
                        VStack(spacing: 3.sp) {
                            Text("\(name) \(at)").font(F.meta).foregroundStyle(P.fg).monospacedDigit().fixedSize()
                            Circle().fill(tint).frame(width: 13.sp, height: 13.sp).overlay(Circle().strokeBorder(P.win, lineWidth: 2))
                        }
                        .position(x: min(max(x, 48), g.size.width - 48), y: 19)
                    }
                    Rectangle().fill(P.red).frame(width: 1.5, height: 20.sp).offset(x: g.size.width * share, y: 20)
                }
            }
            .frame(height: 60.sp)
        }
        .padding(.horizontal, 14.sp).padding(.vertical, 10.sp)
        .background(RoundedRectangle(cornerRadius: 10.sp, style: .continuous).fill(P.card2.opacity(0.5)))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(marks.map { "\($0.1) at \($0.0)" }.joined(separator: ", "))
    }

    private func minutes(_ s: String) -> Double {
        let p = s.split(separator: ":").compactMap { Double($0) }
        return p.count == 2 ? p[0] * 60 + p[1] : 0
    }
}

/// What the modules made this week, so a switch has something to point at.
private struct WeekLine: View {
    var record: Record
    var body: some View {
        HStack(spacing: 16.sp) {
            WeekOfDreams(cycles: record.cycles, now: record.now)
            VStack(alignment: .leading, spacing: 2.sp) {
                Text(plural(record.weekCycles.filter(\.produced).count, "useful cycle")).font(F.head).foregroundStyle(P.fg)
                Text("In the last 7 days").font(F.meta).foregroundStyle(P.fg2)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 14.sp).padding(.vertical, 10.sp)
        .background(RoundedRectangle(cornerRadius: 10.sp, style: .continuous).fill(P.card2.opacity(0.5)))
    }
}

/// A look as a small dashboard, in the colours its own stylesheet holds.
private struct LookTile: View {
    var theme: String, dark: Bool, on: Bool, act: () -> Void
    @State private var over = false
    var body: some View {
        let c = LookColors.of(theme, dark: dark)
        Button(action: act) {
            VStack(alignment: .leading, spacing: 6.sp) {
                HStack(spacing: 0) {
                    VStack(alignment: .leading, spacing: 5.sp) {
                        RoundedRectangle(cornerRadius: 2.sp).fill(c.surface).frame(height: 10.sp)
                        ForEach(0..<4, id: \.self) { i in Capsule().fill(i == 0 ? c.accent : c.faint.opacity(0.6)).frame(width: [34, 26, 30, 22][i], height: 3.sp) }
                        Spacer(minLength: 0)
                    }
                    .padding(7.sp).frame(width: 54.sp).background(c.side)
                    VStack(alignment: .leading, spacing: 6.sp) {
                        Capsule().fill(c.text).frame(width: 46.sp, height: 5.sp)
                        LookArt(theme: theme, dark: dark, lift: over).frame(maxWidth: .infinity)
                        Spacer(minLength: 0)
                    }
                    .padding(8.sp).frame(maxWidth: .infinity, alignment: .leading).background(c.bg)
                }
                .frame(height: 84.sp)
                .clipShape(RoundedRectangle(cornerRadius: 7.sp, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 7.sp, style: .continuous).strokeBorder(on ? Color.accentColor : P.hair, lineWidth: on ? 2.5 : 1))
                HStack(spacing: 5.sp) {
                    Text(Looks.name(theme)).font(F.body.weight(on ? .semibold : .regular)).foregroundStyle(P.fg)
                    if on { Image(systemName: "checkmark.circle.fill").font(F.meta).foregroundStyle(Color.accentColor) }
                }
            }
            .opacity(over && !on ? 0.85 : 1)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).onHover { over = $0 }.animation(Motion.fast, value: over)
        .accessibilityLabel("\(Looks.name(theme)) look").accessibilityAddTraits(on ? .isSelected : [])
    }
}

extension Looks {
    static let order = ["librarium", "star-atlas", "survey", "culture"]
    static func name(_ id: String) -> String { let s = id.replacingOccurrences(of: "-", with: " "); return s.prefix(1).uppercased() + s.dropFirst() }
}

/// The few colours a look's picture needs, read once from the stylesheet the dashboard uses.
private struct LookColors {
    var bg = P.win, side = P.side, surface = P.card, text = P.fg, faint = P.fg3, accent = P.blue
    private static var read: [String: LookColors] = [:]

    static func of(_ theme: String, dark: Bool) -> LookColors {
        let scheme = dark ? "dark" : "light", key = theme + scheme
        if let c = read[key] { return c }
        var c = LookColors()
        if let id = Looks.built[theme]?[scheme]?.first,
           let css = Bundle.main.resourceURL.flatMap({ try? String(contentsOf: $0.appendingPathComponent("web/themes/\(theme)/palettes/\(id).css"), encoding: .utf8) }) {
            func color(_ name: String, _ other: Color) -> Color {
                guard let r = css.range(of: "--\(name): *#[0-9a-fA-F]{6}", options: .regularExpression), let v = UInt32(css[r].suffix(6), radix: 16) else { return other }
                return Color(red: Double(v >> 16 & 255) / 255, green: Double(v >> 8 & 255) / 255, blue: Double(v & 255) / 255)
            }
            c = LookColors(bg: color("bg", c.bg), side: color("side", c.side), surface: color("surface", c.surface),
                           text: color("text", c.text), faint: color("text-3", c.faint), accent: color("accent", c.accent))
        }
        read[key] = c
        return c
    }
}

// MARK: - The live moon

/// The app's own icon with the week in it: a star for each useful cycle of the last 7 days,
/// and the three dots of a dream lit when the last cycle found something.
struct LiveMoon: View {
    var record: Record?
    var side: CGFloat

    var body: some View {
        let u = side / 824
        let stars = min(record?.weekCycles.filter(\.produced).count ?? 4, 16)
        let lit = record?.cycles.last { $0.kind == "cycle" }?.produced ?? true
        ZStack(alignment: .topLeading) {
            RoundedRectangle(cornerRadius: 185 * u, style: .continuous)
                .fill(LinearGradient(colors: [Color(red: 0.23, green: 0.16, blue: 0.42), Color(red: 0.08, green: 0.06, blue: 0.16)], startPoint: .top, endPoint: .bottom))
                .overlay(RoundedRectangle(cornerRadius: 185 * u, style: .continuous).strokeBorder(.white.opacity(0.14), lineWidth: 0.75))
            ForEach(0..<stars, id: \.self) { i in
                let r = CGFloat(9 + (i * 5) % 9)
                Circle().fill(.white.opacity(0.55 + Double(i % 3) * 0.2)).frame(width: 2 * r * u, height: 2 * r * u)
                    .offset(x: Self.sky[i].0 * u, y: Self.sky[i].1 * u)
            }
            Crescent().fill(LinearGradient(colors: [Color(red: 0.96, green: 0.93, blue: 1), Color(red: 0.73, green: 0.65, blue: 0.93)], startPoint: .topLeading, endPoint: .bottomTrailing))
                .frame(width: 460 * u, height: 460 * u).offset(x: 170 * u, y: 120 * u)
                .shadow(color: Color(red: 0.73, green: 0.65, blue: 0.93).opacity(0.5), radius: 30 * u)
            ForEach(0..<3, id: \.self) { i in
                Circle().fill([Color(red: 0.29, green: 0.56, blue: 0.91), Color(red: 0.61, green: 0.42, blue: 0.91), Color(red: 0.30, green: 0.76, blue: 0.54)][i].opacity(lit ? 1 : 0.35))
                    .frame(width: 68 * u, height: 68 * u).offset(x: (258 + CGFloat(i) * 120) * u, y: 656 * u)
            }
        }
        .frame(width: side, height: side)
        .accessibilityHidden(true)
    }

    /// Fixed places clear of the moon and the dots, so a new star appears beside the old ones.
    private static let sky: [(CGFloat, CGFloat)] = [
        (612, 150), (690, 300), (160, 160), (560, 460), (700, 520), (110, 420), (640, 80), (130, 560),
        (730, 180), (600, 330), (250, 90), (90, 280), (680, 620), (160, 680), (740, 400), (420, 80),
    ]

    private struct Crescent: Shape {
        func path(in r: CGRect) -> Path {
            let full = Path(ellipseIn: r)
            let cut = Path(ellipseIn: CGRect(x: r.minX + r.width * 0.283, y: r.minY - r.height * 0.087, width: r.width * 0.87, height: r.height * 0.87))
            return full.subtracting(cut)
        }
    }
}

/// The night behind the moon: two sheets of stars sliding at different speeds. The window
/// server moves them, and they stand still when covered or with Reduce Motion on.
struct NightSky: NSViewRepresentable {
    func makeNSView(context: Context) -> NightSkyView { NightSkyView() }
    func updateNSView(_ v: NightSkyView, context: Context) {}
}

final class NightSkyView: NSView {
    private let sheets = [CAShapeLayer(), CAShapeLayer()]
    private let night = CAGradientLayer()
    private var watch: NSObjectProtocol?
    private static let top = NSColor(srgbRed: 0.25, green: 0.18, blue: 0.45, alpha: 1), low = NSColor(srgbRed: 0.10, green: 0.08, blue: 0.20, alpha: 1)

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.masksToBounds = true
        night.colors = [Self.low.cgColor, Self.top.cgColor]
        layer?.addSublayer(night)
        sheets.forEach { layer?.addSublayer($0) }
    }
    required init?(coder: NSCoder) { fatalError("not used") }
    deinit { if let watch { NotificationCenter.default.removeObserver(watch) } }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    /// Two widths of the same stars, so a slide of one width ends where it began.
    private func stars(_ sheet: Int) -> CGPath {
        let path = CGMutablePath(), w = max(bounds.width, 1), h = bounds.height
        var seed = UInt64(sheet + 1) &* 2654435761
        func next() -> CGFloat { seed = seed &* 6364136223846793005 &+ 1442695040888963407; return CGFloat(seed >> 33) / CGFloat(UInt32.max >> 1) }
        for _ in 0..<Int(max(w * h / (sheet == 0 ? 900 : 1500), 6)) {
            let x = next() * w, y = next() * h, r = 0.4 + next() * (sheet == 0 ? 0.6 : 1.0)
            for copy in [0, w] { path.addEllipse(in: CGRect(x: x + copy, y: y, width: 2 * r, height: 2 * r)) }
        }
        return path
    }

    override func layout() {
        super.layout()
        CATransaction.begin(); CATransaction.setDisableActions(true)
        night.frame = bounds
        for (i, s) in sheets.enumerated() { s.path = stars(i); s.fillColor = NSColor.white.withAlphaComponent(i == 0 ? 0.35 : 0.6).cgColor }
        CATransaction.commit()
        drift()
    }

    private func drift() {
        for (i, s) in sheets.enumerated() {
            s.removeAnimation(forKey: "drift")
            guard !Motion.reduced else { continue }
            let a = CABasicAnimation(keyPath: "transform.translation.x")
            a.fromValue = 0; a.toValue = -bounds.width
            a.duration = i == 0 ? 90 : 50
            a.repeatCount = .infinity
            a.isRemovedOnCompletion = false
            s.add(a, forKey: "drift")
        }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if let watch { NotificationCenter.default.removeObserver(watch) }
        watch = window.map { w in
            NotificationCenter.default.addObserver(forName: NSWindow.didChangeOcclusionStateNotification, object: w, queue: .main) { [weak self] _ in
                guard let self else { return }
                if self.window?.occlusionState.contains(.visible) == true { self.drift() } else { self.sheets.forEach { $0.removeAnimation(forKey: "drift") } }
            }
        }
    }

    /// Layers are missing from a picture made without a screen, so one draws them.
    override func draw(_ dirty: NSRect) {
        guard let ctx = NSGraphicsContext.current, !ctx.isDrawingToScreen else { return }
        NSGradient(starting: Self.low, ending: Self.top)?.draw(in: bounds, angle: 90)
        for i in 0..<2 { ctx.cgContext.addPath(stars(i)); ctx.cgContext.setFillColor(NSColor.white.withAlphaComponent(i == 0 ? 0.35 : 0.6).cgColor); ctx.cgContext.fillPath() }
    }
}

/// The card at the top of the sidebar.
private struct DreamHeader: View {
    var record: Record?
    var body: some View {
        HStack(spacing: 10.sp) {
            LiveMoon(record: record, side: 38)
            VStack(alignment: .leading, spacing: 1) {
                Text("i-dream").font(F.title).foregroundStyle(.white)
                Text("Version \(AppFacts.version(record))").font(F.meta).foregroundStyle(.white.opacity(0.75))
            }
            Spacer(minLength: 0)
        }
        .padding(10.sp)
        .background(NightSky())
        .clipShape(RoundedRectangle(cornerRadius: 10.sp, style: .continuous))
    }
}

// MARK: - About

enum AppFacts {
    static let repo = "https://github.com/alcatraz627/i-dream"
    static func version(_ r: Record?) -> String { r?.version ?? Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "" }

    /// The app's own CPU since it started, as a share of one core.
    static var cpu: Double {
        var u = rusage()
        getrusage(RUSAGE_SELF, &u)
        let used = Double(u.ru_utime.tv_sec + u.ru_stime.tv_sec) + Double(u.ru_utime.tv_usec + u.ru_stime.tv_usec) / 1e6
        return used / max(upFor, 1)
    }
    static var upFor: TimeInterval { NSRunningApplication.current.launchDate.map { Date().timeIntervalSince($0) } ?? ProcessInfo.processInfo.systemUptime }
    static var memoryMB: Int {
        var info = task_vm_info_data_t()
        var n = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let ok = withUnsafeMutablePointer(to: &info) { $0.withMemoryRebound(to: integer_t.self, capacity: Int(n)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &n) } }
        return ok == KERN_SUCCESS ? Int(info.phys_footprint / 1_048_576) : 0
    }

    /// Where things are kept, for the ones that exist.
    static func places(_ cfg: ConfigDoc?) -> [(name: String, symbol: String, path: String)] {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        return [
            ("App", "app", Bundle.main.bundlePath),
            ("CLI", "terminal", Runner.idreamBinary() ?? ""),
            ("Config", "slider.horizontal.3", cfg?.config_path ?? ""),
            ("What it learned", "brain", home + "/.claude/subconscious"),
            ("Weekly reviews", "book", home + "/.claude/i-dream/reader"),
            ("Logs", "text.alignleft", home + "/.claude/subconscious/logs"),
        ].filter { !$0.2.isEmpty && FileManager.default.fileExists(atPath: $0.2) }
    }
}

/// The changelog that ships in the app, read back into versions.
struct ReleaseNotes: Identifiable, Equatable {
    struct Part: Equatable { var title: String; var items: [String] }
    var version: String, date: String, parts: [Part] = []
    var id: String { version }

    static let bundled: [ReleaseNotes] = Bundle.main.url(forResource: "CHANGELOG", withExtension: "md")
        .flatMap { try? String(contentsOf: $0, encoding: .utf8) }.map(parse) ?? []

    /// "## [0.5.4] — 2026-10-03 Title", then "### Fixed", then "- a line" that may run on. What is not released yet is "This build".
    static func parse(_ text: String) -> [ReleaseNotes] {
        var out: [ReleaseNotes] = []
        for line in text.components(separatedBy: "\n") {
            if line.hasPrefix("## ["), let end = line.firstIndex(of: "]") {
                let name = String(line[line.index(line.startIndex, offsetBy: 4)..<end])
                let date = line.range(of: "[0-9]{4}-[0-9]{2}-[0-9]{2}", options: .regularExpression).map { String(line[$0]) } ?? ""
                out.append(.init(version: name == "Unreleased" ? "This build" : name, date: date))
            } else if out.isEmpty { continue }
            else if line.hasPrefix("### ") { out[out.count - 1].parts.append(.init(title: String(line.dropFirst(4)), items: [])) }
            else if line.hasPrefix("- "), !out[out.count - 1].parts.isEmpty {
                out[out.count - 1].parts[out[out.count - 1].parts.count - 1].items.append(String(line.dropFirst(2)))
            } else if line.hasPrefix("  "), let p = out[out.count - 1].parts.indices.last, let i = out[out.count - 1].parts[p].items.indices.last {
                out[out.count - 1].parts[p].items[i] += " " + line.trimmingCharacters(in: .whitespaces)
            }
        }
        return out.filter { $0.parts.contains { !$0.items.isEmpty } }
    }
}

private struct AboutPage: View {
    @ObservedObject var model: AppModel
    @State private var open: Set<String> = ["This build"]

    var body: some View {
        VStack(alignment: .leading, spacing: 16.sp) {
            HStack(spacing: 18.sp) {
                LiveMoon(record: model.record, side: 84).shadow(color: .black.opacity(0.35), radius: 8, y: 3)
                VStack(alignment: .leading, spacing: 4.sp) {
                    Text("i-dream").font(.system(size: 24 * F.k, weight: .bold)).foregroundStyle(.white)
                    Text("Learns how you work while you are away").font(F.body).foregroundStyle(.white.opacity(0.85)).fixedSize(horizontal: false, vertical: true)
                    Text("Version \(AppFacts.version(model.record))").font(F.meta).foregroundStyle(.white.opacity(0.75)).padding(.top, 3.sp)
                }
                Spacer(minLength: 0)
            }
            .padding(18.sp).background(NightSky()).clipShape(RoundedRectangle(cornerRadius: 12.sp, style: .continuous))

            HStack(spacing: 10.sp) {
                figure(String(format: "%.2f%%", AppFacts.cpu * 100), "of one core", "cpu", P.blue)
                figure("\(AppFacts.memoryMB) MB", "of memory", "memorychip", P.violet)
                figure(ageText(AppFacts.upFor), "running", "clock", P.teal)
            }
            HStack(spacing: 10.sp) {
                link("Source", "chevron.left.forwardslash.chevron.right", "")
                link("Guide", "book", "/blob/master/docs/36-reading-the-widget.md")
                link("Report a problem", "exclamationmark.bubble", "/issues/new")
                link("Licence", "doc.text", "/blob/master/LICENSE.md")
            }
            if !ReleaseNotes.bundled.isEmpty {
                SettingCard(title: "What's new") {
                    ForEach(Array(ReleaseNotes.bundled.prefix(4).enumerated()), id: \.element.id) { i, r in
                        if i > 0 { CardRule() }
                        release(r)
                    }
                }.id("notes")
            }
            SettingCard(title: "On this Mac") {
                ForEach(Array(AppFacts.places(model.settings.doc).enumerated()), id: \.element.name) { i, p in
                    if i > 0 { CardRule() }
                    HStack(spacing: 10.sp) {
                        Image(systemName: p.symbol).font(F.meta).foregroundStyle(P.fg2).frame(width: 18.sp)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(p.name).font(F.body).foregroundStyle(P.fg)
                            Text((p.path as NSString).abbreviatingWithTildeInPath).font(F.mono).foregroundStyle(P.fg2).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer(minLength: 8)
                        CopyButton(value: p.path, what: "Copy the path")
                        Button { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: p.path)]) } label: { Label("show", systemImage: "folder").font(F.meta).foregroundStyle(P.blue) }
                            .buttonStyle(.plain).help("Show in Finder")
                    }
                    .padding(.horizontal, 14.sp).padding(.vertical, 8.sp)
                }
            }.id("places")
        }
    }

    private func release(_ r: ReleaseNotes) -> some View {
        let shown = open.contains(r.version)
        return VStack(alignment: .leading, spacing: 10.sp) {
            Button { withAnimation(Motion.slow) { if shown { open.remove(r.version) } else { open.insert(r.version) } } } label: {
                HStack { Text(r.version).font(F.title).foregroundStyle(P.fg); Spacer(); Text(r.date).font(F.meta).foregroundStyle(P.fg2); Chevron(open: shown) }.contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if shown {
                ForEach(Array(r.parts.filter { !$0.items.isEmpty }.enumerated()), id: \.offset) { _, part in
                    let tint = part.title == "Added" ? P.green : part.title == "Fixed" ? P.amber : P.blue
                    VStack(alignment: .leading, spacing: 5.sp) {
                        Text(part.title).font(F.meta.weight(.semibold)).foregroundStyle(tint)
                        ForEach(Array(part.items.enumerated()), id: \.offset) { _, item in
                            HStack(alignment: .firstTextBaseline, spacing: 7.sp) {
                                Dot(color: tint.opacity(0.7), size: 4).offset(y: -3)
                                Text(LocalizedStringKey(item)).font(F.meta).foregroundStyle(P.fg).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                }
            }
        }
        .padding(.horizontal, 14.sp).padding(.vertical, 10.sp)
    }

    private func figure(_ value: String, _ what: String, _ symbol: String, _ tint: Color) -> some View {
        SettingCard {
            VStack(alignment: .leading, spacing: 3.sp) {
                Image(systemName: symbol).font(F.title).foregroundStyle(tint)
                Text(value).font(F.big).foregroundStyle(P.fg)
                Text(what).font(F.meta).foregroundStyle(P.fg2)
            }.padding(12.sp)
        }
    }

    private func link(_ title: String, _ symbol: String, _ end: String) -> some View {
        Link(destination: URL(string: AppFacts.repo + end)!) {
            VStack(spacing: 6.sp) {
                Image(systemName: symbol).font(F.head).foregroundStyle(P.blue).frame(height: 20.sp)
                Text(title).font(F.meta).foregroundStyle(P.fg).multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, minHeight: 58.sp)
            .background(RoundedRectangle(cornerRadius: 10.sp, style: .continuous).fill(P.card))
            .overlay(RoundedRectangle(cornerRadius: 10.sp, style: .continuous).strokeBorder(P.hair, lineWidth: 0.5))
        }
        .buttonStyle(LitButton(pad: 0, radius: 10))
        .help(AppFacts.repo + end)
    }
}
