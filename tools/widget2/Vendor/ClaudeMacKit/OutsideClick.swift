import AppKit

/// Closes a panel under the menu bar icon when the owner clicks anywhere else.
///
/// The icon itself is the hard part. macOS reports a press on it as a press
/// outside the panel, so a panel that simply closes on every outside press
/// closes there and opens again when the button's own click arrives. A press on
/// the icon is therefore left to the button. The icon drawn on a second display
/// cannot be recognised by its place, so `justClosed` covers it: ask it before
/// opening the panel.
public final class OutsideClick {
    private let item: NSStatusItem, close: () -> Void
    private var monitor: Any?
    private var closedAt: TimeInterval = -1

    public init(icon: NSStatusItem, close: @escaping () -> Void) { (item, self.close) = (icon, close) }
    deinit { stop() }

    /// Call when the panel opens.
    public func start() {
        stop()
        monitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] e in
            guard let self else { return }
            let left = e.type == .leftMouseDown
            if left, self.pointerIsOnIcon { return }
            self.closedAt = left ? ProcessInfo.processInfo.systemUptime : -1
            self.close()
        }
    }

    /// Call when the panel closes, however it closes.
    public func stop() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }

    /// The press behind this click has already closed the panel.
    public var justClosed: Bool { ProcessInfo.processInfo.systemUptime - closedAt < 0.4 }

    private var pointerIsOnIcon: Bool {
        MainActor.assumeIsolated {
            guard let b = item.button, let w = b.window else { return false }
            return NSMouseInRect(NSEvent.mouseLocation, w.convertToScreen(b.frame).insetBy(dx: -2, dy: -4), false)
        }
    }
}
