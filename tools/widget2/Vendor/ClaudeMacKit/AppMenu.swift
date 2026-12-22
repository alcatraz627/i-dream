// The standard macOS menu bar for a menu bar app, and its place in the Dock.
//
// A menu bar app has no menu bar of its own, but macOS still routes Cmd-Q,
// Cmd-W, Cmd-H, Cmd-M and the text-editing keys (Cmd-Z, X, C, V, A) through
// NSApp.mainMenu. Without one, those keys do nothing in the app's windows and
// text fields. While a window is open the app also shows this menu at the top
// of the screen, the way every Mac app does.
//
// Guide: ~/.claude/features/mac-apps/windows.md

import AppKit

public enum AppMenu {
    /// Install the menu bar. Call once at launch. `settings` adds
    /// "Settings…" (Cmd-,) to the app menu when the app has a settings view.
    /// `menus` are the app's own menus (a File menu with Refresh, say), placed
    /// between the app menu and Edit.
    @MainActor
    public static func install(appName: String, settings: (target: AnyObject, action: Selector)? = nil,
                               menus: [(title: String, items: [NSMenuItem])] = []) {
        let bar = NSMenu()

        var appItems: [NSMenuItem] = [
            item("About \(appName)", #selector(NSApplication.orderFrontStandardAboutPanel(_:)), ""),
            .separator(),
        ]
        if let settings {
            let s = item("Settings…", settings.action, ",")
            s.target = settings.target
            appItems += [s, .separator()]
        }
        let hideOthers = item("Hide Others", #selector(NSApplication.hideOtherApplications(_:)), "h")
        hideOthers.keyEquivalentModifierMask = [.command, .option]
        let hide = item("Hide \(appName)", #selector(Hider.hideApp), "h")
        hide.target = Hider.shared
        appItems += [
            hide,
            hideOthers,
            .separator(),
            item("Quit \(appName)", #selector(NSApplication.terminate(_:)), "q"),
        ]
        add(appName, appItems, to: bar)
        for menu in menus { add(menu.title, menu.items, to: bar) }

        let redo = item("Redo", Selector(("redo:")), "z")
        redo.keyEquivalentModifierMask = [.command, .shift]
        add("Edit", [
            item("Undo", Selector(("undo:")), "z"),
            redo,
            .separator(),
            item("Cut", #selector(NSText.cut(_:)), "x"),
            item("Copy", #selector(NSText.copy(_:)), "c"),
            item("Paste", #selector(NSText.paste(_:)), "v"),
            item("Select All", #selector(NSText.selectAll(_:)), "a"),
        ], to: bar)

        let window = add("Window", [
            item("Close", #selector(NSWindow.performClose(_:)), "w"),
            item("Minimize", #selector(NSWindow.performMiniaturize(_:)), "m"),
            item("Zoom", #selector(NSWindow.performZoom(_:)), ""),
        ], to: bar)
        NSApp.mainMenu = bar
        NSApp.windowsMenu = window
    }

    @discardableResult
    private static func add(_ title: String, _ items: [NSMenuItem], to bar: NSMenu) -> NSMenu {
        let menu = NSMenu(title: title)
        items.forEach(menu.addItem)
        let host = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        host.submenu = menu
        bar.addItem(host)
        return menu
    }

    private static func item(_ title: String, _ action: Selector?, _ key: String) -> NSMenuItem {
        NSMenuItem(title: title, action: action, keyEquivalent: key)
    }
}

/// Cmd-H. macOS greys out its own Hide command for an app outside the Dock,
/// though hiding works when it is asked for directly.
private final class Hider: NSObject {
    static let shared = Hider()
    @MainActor @objc func hideApp() { NSApp.hide(nil) }
}

/// Whether the app shows in the Dock, Cmd-Tab and app switchers.
///
/// A menu bar app stays out of them until it opens a window, then joins them
/// so the window can be switched to, and leaves again once no window is open.
public enum DockPresence {
    /// Show the app's icon beside the window title, the way document windows
    /// show theirs. Call once when the window is made.
    @MainActor
    public static func decorate(_ window: NSWindow) {
        window.representedURL = Bundle.main.bundleURL
        window.standardWindowButton(.documentIconButton)?.image = NSApp.applicationIconImage
    }

    /// The owner's choice, from the app's settings: join the Dock and the app
    /// switchers while a window is open. macOS ties the two together, so there
    /// is no switcher-only mode.
    ///
    /// A Settings switch reads both constants, never its own literal:
    /// `@AppStorage(DockPresence.switcherKey) var on = DockPresence.switcherDefault`
    public static let switcherKey = "appSwitcher"

    /// Off unless the owner switches it on (owner ruling, 2026-12-11).
    public static let switcherDefault = false

    public static var showsInSwitcher: Bool {
        get { showsInSwitcher(in: .standard) }
        set { UserDefaults.standard.set(newValue, forKey: switcherKey); MainActor.assumeIsolated { apply() } }
    }

    /// The setting as stored in `defaults`; a stored value always wins over
    /// the default, and the default is never written.
    static func showsInSwitcher(in defaults: UserDefaults) -> Bool {
        defaults.object(forKey: switcherKey) as? Bool ?? switcherDefault
    }

    /// Bring the Dock and switcher entry in line with the setting now, so the
    /// toggle takes effect while the window that holds it is still open.
    @MainActor
    public static func apply() {
        let open = NSApp.windows.contains { $0.isVisible && $0.styleMask.contains(.titled) && !($0 is NSPanel) }
        NSApp.setActivationPolicy(open && showsInSwitcher ? .regular : .accessory)
        if open { NSApp.activate(ignoringOtherApps: true) }
    }

    @MainActor
    public static func windowOpened() {
        if showsInSwitcher { NSApp.setActivationPolicy(.regular) }
        NSApp.activate(ignoringOtherApps: true)
    }

    /// Call from `windowWillClose`. The window is still visible at that point,
    /// so the check runs on the next turn of the run loop.
    @MainActor
    public static func windowClosed() {
        DispatchQueue.main.async {
            let open = NSApp.windows.contains { $0.isVisible && $0.styleMask.contains(.titled) && !($0 is NSPanel) }
            if !open { NSApp.setActivationPolicy(.accessory) }
        }
    }
}
