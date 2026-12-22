import AppKit
import Combine
import SwiftUI

/// The menu bar app: a status item that opens the dropdown in a popover on a
/// left click and a short escape-hatch menu on a right click, plus the
/// dashboard window the dropdown's rows dive into.
final class AppDelegate: NSObject, NSApplicationDelegate, NSPopoverDelegate, NSMenuItemValidation {
    let model = AppModel()
    private var item: NSStatusItem!
    private let popover = NSPopover()
    private lazy var dashboard: WebDashboard = MainActor.assumeIsolated {
        let web = Bundle.main.resourceURL?.appendingPathComponent("web") ?? URL(fileURLWithPath: "/nonexistent")
        let d = WebDashboard(model: model, root: web)
        d.onShow = { [weak self] in
            guard let self else { return }
            if self.popover.isShown { self.popover.performClose(nil) }
            self.model.visible = true
            self.model.logOpen("dashboard")
        }
        d.onClose = { [weak self] in
            guard let self else { return }
            self.model.visible = self.popover.isShown
        }
        return d
    }
    private var window: NSWindow? { MainActor.assumeIsolated { dashboard.window } }
    private var bag = Set<AnyCancellable>()
    private var dashboardSignal: DispatchSourceSignal?
    /// The status item's summary, held back while the menu is open: it would cover the menu's header.
    private var tooltip: String? { didSet { showTooltip() } }
    private func showTooltip() { item.button?.toolTip = popover.isShown ? nil : tooltip }

    func applicationDidFinishLaunching(_ note: Notification) {
        if let mine = Bundle.main.bundleIdentifier,
           NSRunningApplication.runningApplications(withBundleIdentifier: mine).count > 1 {
            NSApp.terminate(nil)
            return
        }
        applyAppearanceSetting()
        item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let b = item.button {
            b.image = StatusFace.glyph
            b.imagePosition = .imageLeading
            b.target = self
            b.action = #selector(clicked(_:))
            b.sendAction(on: [.leftMouseUp, .rightMouseUp])
        }
        popover.behavior = .transient
        popover.animates = false
        popover.delegate = self
        // The view pins its own height (default 540, draggable, remembered),
        // so the popover follows that and never grows to the screen's height.
        let host = NSHostingController(rootView: DropdownView(model: model, height: DropdownView.height, openLogs: { [weak self] in self?.openLogs() }))
        host.sizingOptions = [.preferredContentSize]
        popover.contentViewController = host
        let refresh = NSMenuItem(title: "Refresh", action: #selector(menuRefresh), keyEquivalent: "r")
        refresh.target = self
        AppMenu.install(appName: "i-dream", menus: [("File", [refresh]), ("Go", goItems()), ("View", viewItems())])

        // Every dive goes to the page, which draws every pane.
        model.webOpen = { [weak self] d in MainActor.assumeIsolated { self?.dashboard.open(d) } }
        model.openDashboard = { [weak self] in MainActor.assumeIsolated { self?.dashboard.show() } }

        // `i-dream dashboard` asks for the dashboard with SIGUSR1. Left to its
        // default, that signal ends the process, so the bar would vanish.
        signal(SIGUSR1, SIG_IGN)
        let usr1 = DispatchSource.makeSignalSource(signal: SIGUSR1, queue: .main)
        usr1.setEventHandler { [weak self] in self?.menuDashboard() }
        usr1.resume()
        dashboardSignal = usr1
        model.$record.combineLatest(model.$reading)
            .receive(on: RunLoop.main)
            .sink { [weak self] r, reading in
                self?.item.button?.attributedTitle = StatusFace.title(r, reading: reading)
                self?.tooltip = StatusFace.tooltip(r)
            }
            .store(in: &bag)

        model.start()
    }

    private func applyAppearanceSetting() {
        applyAppearance(UserDefaults.standard.string(forKey: "ui.appearance"))
    }

    @objc private func clicked(_ sender: NSStatusBarButton) {
        if NSApp.currentEvent?.type == .rightMouseUp {
            item.menu = escapeMenu()
            item.button?.performClick(nil)
            item.menu = nil
            return
        }
        if popover.isShown { popover.performClose(sender); return }
        model.visible = true
        model.refresh()
        model.logOpen("dropdown")
        // Left alone, a popover takes the menu bar's look, not the one the owner chose.
        popover.appearance = NSApp.effectiveAppearance
        popover.show(relativeTo: sender.bounds, of: sender, preferredEdge: .minY)
        popover.contentViewController?.view.window?.makeKey()
        // Tab still walks the rows; opening the menu alone puts a ring on none of them.
        DispatchQueue.main.async { [popover] in popover.contentViewController?.view.window?.makeFirstResponder(nil) }
        showTooltip()
    }

    /// The right-click menu: the few things worth reaching without the
    /// dropdown. Every item does what it says.
    private func escapeMenu() -> NSMenu {
        let m = NSMenu()
        m.addItem(withTitle: "Open Dashboard", action: #selector(menuDashboard), keyEquivalent: "").target = self
        m.addItem(withTitle: "Refresh Now", action: #selector(menuRefresh), keyEquivalent: "").target = self
        m.addItem(withTitle: "Open Today's Log", action: #selector(menuLogs), keyEquivalent: "").target = self
        if let p = model.record?.awaitingPages.first, p.url != nil {
            m.addItem(.separator())
            let it = m.addItem(withTitle: "Open Reader Page \(p.week ?? p.slug) (\(plural(p.items, "item")))", action: #selector(menuPage), keyEquivalent: "")
            it.target = self
        }
        m.addItem(.separator())
        let about = m.addItem(withTitle: "i-dream \(model.record?.version ?? "") · bar \(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "")", action: nil, keyEquivalent: "")
        about.isEnabled = false
        m.addItem(withTitle: "Quit i-dream bar", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        return m
    }

    /// Open Dashboard and SIGUSR1: the owner's place, then Flow, unscoped.
    @objc private func menuDashboard() { MainActor.assumeIsolated { dashboard.open(Dive(pane: .flow)) } }
    @objc private func menuRefresh() { model.refresh() }
    @objc private func menuLogs() { openLogs() }
    @objc private func menuPage() { if let u = model.record?.awaitingPages.first?.url { model.openURL(u) } }

    /// Today's daemon log in the system log viewer. The widget does not read
    /// it; the file name comes from the status contract.
    private func openLogs() {
        let dir = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".claude/subconscious/logs")
        let url = model.record?.logFile.map { dir.appendingPathComponent($0) } ?? dir
        NSWorkspace.shared.open(FileManager.default.fileExists(atPath: url.path) ? url : dir)
    }

    func popoverDidClose(_ note: Notification) {
        showTooltip()
        model.markLooked()
        model.visible = window?.isVisible ?? false
    }

    /// Clicking the Dock icon with the window closed reopens it where the owner left it.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        if !hasVisibleWindows { MainActor.assumeIsolated { dashboard.show() } }
        return true
    }

    // MARK: Go and View menus

    /// Each item names a page command. With the window closed, a pane item opens it on that pane.
    private func goItems() -> [NSMenuItem] {
        let rows: [(String, String, String, NSEvent.ModifierFlags)] = [
            ("Flow", "pane:flow", "1", .command), ("Ledger", "pane:ledger", "2", .command),
            ("Patterns", "pane:patterns", "3", .command), ("Reader", "pane:reader", "4", .command),
            ("Landing", "pane:landing", "5", .command), ("Back", "back", "[", .command),
            ("Search Everything", "search", "f", .command), ("Toggle Search", "toggleSearch", "k", .command),
            ("Next Result", "next", "g", .command), ("Previous Result", "previous", "g", [.command, .shift]),
        ]
        return rows.map { title, name, key, mods in
            let it = NSMenuItem(title: title, action: #selector(goCommand(_:)), keyEquivalent: key)
            it.keyEquivalentModifierMask = mods
            it.representedObject = name
            it.target = self
            return it
        }
    }

    private func viewItems() -> [NSMenuItem] {
        [("Zoom In", "zoomIn", "="), ("Zoom Out", "zoomOut", "-"), ("Fit", "fit", "0")].map { title, name, key in
            let it = NSMenuItem(title: title, action: #selector(goCommand(_:)), keyEquivalent: key)
            it.representedObject = name
            it.target = self
            return it
        }
    }

    @objc private func goCommand(_ sender: NSMenuItem) {
        guard let name = sender.representedObject as? String else { return }
        MainActor.assumeIsolated {
            if dashboard.web != nil { dashboard.command(name); return }
            if name.hasPrefix("pane:"), let p = Pane(rawValue: String(name.dropFirst(5))) { model.open(Dive(pane: p)) }
        }
    }

    /// Zoom is for the pattern map; it is greyed out on every other pane.
    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        guard let name = item.representedObject as? String, ["zoomIn", "zoomOut", "fit"].contains(name) else { return true }
        return MainActor.assumeIsolated { dashboard.web != nil && dashboard.lastPane == "patterns" }
    }
}
