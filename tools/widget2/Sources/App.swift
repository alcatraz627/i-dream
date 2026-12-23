import AppKit
import Combine
import SwiftUI

/// The menu bar app: a status item that opens the menu in a panel on a left
/// click and a short escape-hatch menu on a right click, shows a small card
/// while the pointer rests on it, and the dashboard window the rows dive into.
final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuItemValidation {
    let model = AppModel()
    private var item: NSStatusItem!
    /// The view pins its own height (default 540, draggable, remembered), so the
    /// panel follows that and never grows to the screen's height.
    private lazy var panel: AnchoredPanel = {
        let host = NSHostingController(rootView: DropdownView(model: model, height: DropdownView.height, openLogs: { [weak self] in self?.openLogs() }).panelSurface())
        host.sizingOptions = [.preferredContentSize]
        let p = AnchoredPanel(host)
        p.onKey = { [model] in model.cursor.take($0) }
        p.onClose = { [weak self] in self?.panelClosed() }
        return p
    }()
    /// The card a resting pointer shows. Made on first use; it never takes the mouse or the keyboard.
    private lazy var card: AnchoredWindow = {
        let w = AnchoredWindow()
        w.ignoresMouseEvents = true
        let host = NSHostingController(rootView: HoverCard(model: model).panelSurface(.toolTip))
        host.sizingOptions = [.preferredContentSize]
        w.contentViewController = host
        return w
    }()
    private var cardWait: DispatchWorkItem?
    private lazy var dashboard: WebDashboard = MainActor.assumeIsolated {
        let web = Bundle.main.resourceURL?.appendingPathComponent("web") ?? URL(fileURLWithPath: "/nonexistent")
        let d = WebDashboard(model: model, root: web)
        d.onShow = { [weak self] in
            guard let self else { return }
            self.panel.close()
            self.model.visible = true
            self.model.logOpen("dashboard")
        }
        d.onClose = { [weak self] in
            guard let self else { return }
            self.model.visible = self.panel.isShown || self.settingsWindow.isVisible
        }
        return d
    }
    private lazy var settingsWindow: SettingsWindow = {
        let w = SettingsWindow(model: model) { [weak self] key, value in
            MainActor.assumeIsolated {
                guard let self else { return }
                if key == "lastLook.forget" { self.dashboard.forgetLook(self.model) } else { _ = self.dashboard.setUI(key, value) }
            }
        }
        w.onVisible = { [weak self] in self?.lookAgain() }
        return w
    }()
    /// Something is on screen while any of the three is open, and the readings come faster then.
    private func lookAgain() { model.visible = panel.isShown || window?.isVisible ?? false || settingsWindow.isVisible }
    private var window: NSWindow? { MainActor.assumeIsolated { dashboard.window } }
    private var bag = Set<AnyCancellable>()
    private var dashboardSignal: DispatchSourceSignal?
    /// Hands the desktop widget what the menu says.
    private lazy var widget: WidgetHost = MainActor.assumeIsolated { WidgetHost(folder: "i-dream") }

    func applicationDidFinishLaunching(_ note: Notification) {
        // Opened again, the copy already there shows its dashboard and this one leaves.
        let folder = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("i-dream")
        guard SingleInstance.claim(in: folder) else { NSApp.terminate(nil); return }
        SingleInstance.whenAsked { [weak self] in self?.menuDashboard() }
        applyAppearanceSetting()
        item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let b = item.button {
            b.image = StatusFace.glyph
            b.imagePosition = .imageLeading
            b.target = self
            b.action = #selector(clicked(_:))
            b.sendAction(on: [.leftMouseUp, .rightMouseUp])
            b.addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self, userInfo: nil))
        }
        let refresh = NSMenuItem(title: "Refresh", action: #selector(menuRefresh), keyEquivalent: "r")
        refresh.target = self
        AppMenu.install(appName: "i-dream", settings: (self, #selector(menuSettings)), menus: [("File", [refresh]), ("Go", goItems()), ("View", viewItems())])

        // Every dive goes to the page, which draws every pane.
        model.webOpen = { [weak self] d in MainActor.assumeIsolated { self?.dashboard.open(d) } }
        // The menu makes way for what it opens, even when that app was already in front.
        model.openURL = { [weak self] u in self?.panel.close(); NSWorkspace.shared.open(u) }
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
                self?.item.button?.setAccessibilityHelp(StatusFace.tooltip(r))
            }
            .store(in: &bag)
        // A build that runs from the source folder must not speak for the installed app.
        if Bundle.main.bundlePath.contains("/Applications/") {
            MainActor.assumeIsolated { widget.start() }
            model.objectWillChange.debounce(for: .seconds(1), scheduler: RunLoop.main)
                .sink { [weak self] _ in
                    guard let self, let s = NightState(self.model) else { return }
                    MainActor.assumeIsolated { self.widget.publish(s, headline: s.headline) }
                }
                .store(in: &bag)
        }

        model.start()
    }

    private func applyAppearanceSetting() {
        applyAppearance(UserDefaults.standard.string(forKey: "ui.appearance"))
    }

    // MARK: the icon

    @objc(mouseEntered:) func mouseEntered(with e: NSEvent) {
        guard !panel.isShown else { return }
        let w = DispatchWorkItem { [weak self] in
            guard let self, !self.panel.isShown, let b = self.item.button else { return }
            self.card.anchor(below: b)
            self.card.alphaValue = Motion.reduced ? 1 : 0
            self.card.orderFrontRegardless()
            if !Motion.reduced { NSAnimationContext.runAnimationGroup { $0.duration = Motion.fastTime; self.card.animator().alphaValue = 1 } }
        }
        cardWait = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.35, execute: w)
    }

    @objc(mouseExited:) func mouseExited(with e: NSEvent) { hideCard() }

    private func hideCard() {
        guard let w = cardWait else { return }
        w.cancel()
        cardWait = nil
        card.orderOut(nil)
    }

    @objc private func clicked(_ sender: NSStatusBarButton) {
        hideCard()
        if NSApp.currentEvent?.type == .rightMouseUp {
            panel.close()
            item.menu = escapeMenu()
            item.button?.performClick(nil)
            item.menu = nil
            return
        }
        if panel.isShown { panel.close(); return }
        if panel.justClosed { return }
        model.visible = true
        model.refresh()
        model.logOpen("dropdown")
        model.cursor.clear()
        model.menuRoom = sender.window?.screen?.visibleFrame.height
        panel.show(under: sender)
    }

    /// The right-click menu: the few things worth reaching without the
    /// dropdown. Every item does what it says.
    private func escapeMenu() -> NSMenu {
        let m = NSMenu()
        m.addItem(withTitle: "Open Dashboard", action: #selector(menuDashboard), keyEquivalent: "").target = self
        m.addItem(withTitle: "Settings…", action: #selector(menuSettings), keyEquivalent: "").target = self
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
    @objc private func menuSettings() { panel.close(); MainActor.assumeIsolated { settingsWindow.show() } }
    @objc private func menuLogs() { openLogs() }
    @objc private func menuPage() { if let u = model.record?.awaitingPages.first?.url { model.openURL(u) } }

    /// Today's daemon log in the system log viewer. The widget does not read
    /// it; the file name comes from the status contract.
    private func openLogs() {
        panel.close()
        let dir = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".claude/subconscious/logs")
        let url = model.record?.logFile.map { dir.appendingPathComponent($0) } ?? dir
        NSWorkspace.shared.open(FileManager.default.fileExists(atPath: url.path) ? url : dir)
    }

    private func panelClosed() {
        model.markLooked()
        lookAgain()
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
            ("Landing", "pane:landing", "5", .command), ("Back", "back", "[", .command), ("Forward", "forward", "]", .command),
            ("Search Everything", "toggleSearch", "k", .command), ("Find in This View", "find", "f", .command),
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
        [("Bigger", "zoomIn", "+"), ("Bigger", "zoomIn", "="), ("Smaller", "zoomOut", "-"), ("Normal Size", "fit", "0"), ("Show Keys", "keys", "/")].map { title, name, key in
            let it = NSMenuItem(title: title, action: #selector(goCommand(_:)), keyEquivalent: key)
            it.representedObject = name
            it.target = self
            // ⌘= is ⌘+ without the shift key: it works and is not listed twice.
            if key == "=" { it.isHidden = true; it.allowsKeyEquivalentWhenHidden = true }
            return it
        }
    }

    @objc private func goCommand(_ sender: NSMenuItem) {
        guard let name = sender.representedObject as? String else { return }
        MainActor.assumeIsolated {
            // From the menu, a pane's key opens the window on it.
            if name.hasPrefix("pane:"), window?.isKeyWindow != true {
                if let p = Pane(rawValue: String(name.dropFirst(5))) { model.open(Dive(pane: p)) }
                return
            }
            if name.hasPrefix("zoom") || name == "fit", settingsWindow.isKey {
                _ = dashboard.setUI("ui.scale", (name == "fit" ? .standard : UIScale.current.moved(name == "zoomIn" ? 1 : -1)).rawValue)
                return
            }
            // Asked from the menu or from Settings, the dashboard comes forward, and its search opens rather than closes.
            let behind = window?.isKeyWindow != true
            if behind { dashboard.show() }
            dashboard.command(behind && name == "toggleSearch" ? "search" : name)
        }
    }

    /// The size keys zoom the pattern map and change the text everywhere else, and the menu says which.
    /// With the window closed only a pane's own item and the search work, and each opens it.
    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        guard let name = item.representedObject as? String else { return true }
        return MainActor.assumeIsolated {
            let map = dashboard.lastPane == "patterns" && !settingsWindow.isKey
            let size = name.hasPrefix("zoom") || name == "fit"
            switch name {
            case "zoomIn": item.title = map ? "Zoom In" : "Bigger"
            case "zoomOut": item.title = map ? "Zoom Out" : "Smaller"
            case "fit": item.title = map ? "Fit the Map" : "Normal Size"
            default: break
            }
            return name.hasPrefix("pane:") || name == "toggleSearch" || dashboard.web != nil || size && settingsWindow.isKey
        }
    }
}
