import AppKit

/// Closes a panel under the menu bar icon when the owner clicks anywhere else.
///
/// The icon itself is the hard part. macOS reports a press on it as a press
/// outside the panel, so a panel that simply closes on every outside press
/// closes there and opens again when the button's own click arrives. A press on
/// the icon is therefore left to the button. The icon drawn on a second display
/// cannot be recognised by its place, so `justClosed` covers it: ask it before
/// opening the panel.
///
/// The app's own window is outside too, and macOS reports a press there
/// separately, so it is watched on its own.
public final class OutsideClick {
    private let item: NSStatusItem, close: () -> Void
    private var monitors: [Any] = []
    private var closedAt: TimeInterval = -1
    private var closedBy: UInt32 = 0
    /// How many times the left button has gone down since the Mac started.
    var presses: () -> UInt32 = { CGEventSource.counterForEventType(.combinedSessionState, eventType: .leftMouseDown) }

    public init(icon: NSStatusItem, close: @escaping () -> Void) { (item, self.close) = (icon, close) }
    deinit { stop() }

    /// Call when the panel opens.
    public func start() {
        stop()
        let presses: NSEvent.EventTypeMask = [.leftMouseDown, .rightMouseDown]
        let own = NSEvent.addLocalMonitorForEvents(matching: presses) { [weak self] e in
            if Self.isAppWindow(e.window) { self?.close() }
            return e
        }
        let others = NSEvent.addGlobalMonitorForEvents(matching: presses) { [weak self] e in
            guard let self else { return }
            self.pressed(left: e.type == .leftMouseDown, onIcon: self.pointerIsOnIcon)
        }
        monitors = [own, others].compactMap { $0 }
    }

    /// A press somewhere outside the panel.
    func pressed(left: Bool, onIcon: Bool) {
        if left, onIcon { return }
        (closedAt, closedBy) = (left ? ProcessInfo.processInfo.systemUptime : -1, presses())
        close()
    }

    /// A window with a title bar. The panel, the icon and a menu have none.
    static func isAppWindow(_ w: NSWindow?) -> Bool { w?.styleMask.contains(.titled) ?? false }

    /// Call when the panel closes, however it closes.
    public func stop() {
        monitors.forEach(NSEvent.removeMonitor)
        monitors = []
    }

    /// The press behind this click has already closed the panel. A newer press has not.
    public var justClosed: Bool { ProcessInfo.processInfo.systemUptime - closedAt < 0.4 && presses() == closedBy }

    private var pointerIsOnIcon: Bool {
        MainActor.assumeIsolated {
            guard let b = item.button, let w = b.window else { return false }
            return NSMouseInRect(NSEvent.mouseLocation, w.convertToScreen(b.frame).insetBy(dx: -2, dy: -4), false)
        }
    }
}
