import AppKit
import SwiftUI

/// Uses an app's real window by keys and clicks, where nobody sees it and
/// without taking the keyboard or the pointer from anyone. It finds the faults
/// that need a sequence, which no still picture shows.
///
///     my-app --rehearse <folder> "key cmd f; type size; wait 1; shot found; key esc"
///
/// Steps: `wait s`, `type words`, `key [cmd] name`, `click x,y`, `drag x,y,dx,dy`,
/// `scroll n`, `size`, `cost s`, `shot name`. Places are counted from the top left,
/// and a y below zero from the foot. An app adds steps of its own with `own`.
/// Read the pictures: the log alone misses what a person would see.
@MainActor public final class KitRehearsal {
    /// A window for a view that has none yet, such as a Settings page.
    public final class Stage: NSPanel {
        public override var canBecomeKey: Bool { true }
        /// Fields take typing only in a window that has the keyboard, and this one must not have it.
        public override var isKeyWindow: Bool { true }
    }
    public static func stage<V: View>(_ view: V, _ size: NSSize) -> NSWindow {
        let w = Stage(contentRect: NSRect(origin: NSPoint(x: 60, y: 60), size: size), styleMask: [.borderless], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false
        w.backgroundColor = .windowBackgroundColor
        w.contentViewController = NSHostingController(rootView: view)
        w.setContentSize(size)
        hide(w)
        return w
    }
    /// Under the desktop picture: drawn as any window is, and out of sight.
    public static func hide(_ w: NSWindow) {
        w.level = NSWindow.Level(Int(CGWindowLevelForKey(.desktopWindow)) - 1)
        w.orderFront(nil)
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: w)
    }

    private let dir: String, window: () -> NSWindow?
    /// The app's own steps by their first word. One named as a step here takes its place.
    public var own: [String: (String) -> Void] = [:]
    /// Offered each key first, for an app whose keys come through a monitor.
    public var onKey: (NSEvent) -> Bool = { _ in false }
    /// Said beside each step in the log.
    public var state: () -> String = { "" }

    public init(into dir: String, window: @escaping () -> NSWindow?) {
        (self.dir, self.window) = (dir, window)
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
    }

    /// Goes through the steps, 0 when every one was known.
    public func run(_ steps: String) -> Int32 {
        for step in steps.split(separator: ";").map({ $0.trimmingCharacters(in: .whitespaces) }) where !step.isEmpty {
            let words = step.split(separator: " ", maxSplits: 1).map(String.init), rest = words.count > 1 ? words[1] : ""
            let numbers = rest.split(separator: ",").compactMap { Double($0) }
            if let mine = own[words[0]] { mine(rest) } else {
                switch words[0] {
                case "wait": wait(Double(rest) ?? 1)
                case "type": for c in rest { press(String(c)); wait(0.05) }
                // Pressed with no time to redraw in between, as on a busy Mac.
                case "burst": rest.split(separator: ",").forEach { press(String($0)) }
                case "key": press(rest)
                case "click" where numbers.count == 2: click(numbers[0], numbers[1])
                case "drag" where numbers.count == 4: drag((numbers[0], numbers[1]), (numbers[2], numbers[3]))
                case "scroll": scroll(Int32(rest) ?? 0)
                case "size": print("  -> \(window().map { "\(Int(seen($0).width)) x \(Int(seen($0).height))" } ?? "none")")
                case "cost":
                    let from = Self.used(), s = Double(rest) ?? 5
                    wait(s)
                    print(String(format: "  -> %.2f%% of a core", (Self.used() - from) / s * 100))
                case "shot": shoot(rest)
                default: print("unknown step: \(step)"); return 1
                }
            }
            wait(0.5)
            let said = state()
            print(said.isEmpty ? step : "\(step)  |  \(said)")
        }
        return 0
    }

    public func wait(_ s: Double) { RunLoop.main.run(until: Date().addingTimeInterval(s)) }

    /// The edge a window is resized by, which hangs a little outside what is seen.
    private func edge(_ w: NSWindow) -> ResizeEdge? { w.contentView as? ResizeEdge }
    private func seen(_ w: NSWindow) -> NSRect { edge(w).map { ResizeEdge.contentFrame(for: w.frame, $0.parts) } ?? w.frame }
    /// A place counted from the top left of what is seen, as the window counts it.
    private func place(_ x: Double, _ y: Double, _ w: NSWindow) -> NSPoint {
        let s = seen(w)
        return NSPoint(x: s.minX - w.frame.minX + x, y: (y < 0 ? s.minY - y : s.maxY - y) - w.frame.minY)
    }

    private static let codes: [String: (UInt16, String)] = [
        "esc": (53, "\u{1b}"), "return": (36, "\r"), "tab": (48, "\t"), "space": (49, " "), "delete": (51, "\u{7f}"),
        "up": (126, "\u{F700}"), "down": (125, "\u{F701}"), "left": (123, "\u{F702}"), "right": (124, "\u{F703}"),
    ]
    public func press(_ said: String) {
        guard let w = window() else { return }
        let command = said.hasPrefix("cmd "), name = command ? String(said.dropFirst(4)) : said, (code, text) = Self.codes[name] ?? (0, name)
        for kind in [NSEvent.EventType.keyDown, .keyUp] {
            guard let e = NSEvent.keyEvent(with: kind, location: .zero, modifierFlags: command ? .command : [], timestamp: ProcessInfo.processInfo.systemUptime,
                                           windowNumber: w.windowNumber, context: nil, characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: code) else { continue }
            if kind == .keyDown, onKey(e) || (command && w.performKeyEquivalent(with: e)) { continue }
            w.sendEvent(e)
        }
    }

    private func mouse(_ kind: NSEvent.EventType, _ at: NSPoint, _ w: NSWindow, clicks: Int = 1) {
        guard let e = NSEvent.mouseEvent(with: kind, location: at, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                         windowNumber: w.windowNumber, context: nil, eventNumber: 0, clickCount: clicks, pressure: 1) else { return }
        w.sendEvent(e)
    }
    /// A press and its release, the second of two when `clicks` is 2.
    public func click(_ x: Double, _ y: Double, clicks: Int = 1) {
        guard let w = window() else { return }
        for kind in [NSEvent.EventType.leftMouseDown, .leftMouseUp] { mouse(kind, place(x, y, w), w, clicks: clicks); wait(0.05) }
    }

    private func drag(_ from: (Double, Double), _ by: (Double, Double)) {
        guard let w = window() else { return }
        // Fixed on the screen before the window starts to move under it.
        let start = w.convertPoint(toScreen: place(from.0, from.1, w)), edge = edge(w)
        defer { edge?.pointer = { NSEvent.mouseLocation } }
        func send(_ kind: NSEvent.EventType, _ part: Double) {
            let at = NSPoint(x: start.x + by.0 * part, y: start.y - by.1 * part)
            edge?.pointer = { at }
            mouse(kind, w.convertPoint(fromScreen: at), w)
            wait(0.04)
        }
        send(.leftMouseDown, 0)
        for i in 1...10 { send(.leftMouseDragged, Double(i) / 10) }
        send(.leftMouseUp, 1)
    }

    /// Aimed low in the window, where a list is.
    private func scroll(_ n: Int32) {
        guard let w = window(), let cg = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: Int32(clamping: -Int(n)), wheel2: 0, wheel3: 0) else { return }
        let spot = NSPoint(x: w.frame.width / 2, y: 170), at = w.convertPoint(toScreen: spot)
        cg.location = CGPoint(x: at.x, y: (NSScreen.screens.first?.frame.height ?? 0) - at.y)
        if let e = NSEvent(cgEvent: cg) { w.contentView?.hitTest(spot)?.scrollWheel(with: e) }
    }

    /// What the window server shows of it, not a drawing made for the occasion.
    private func shoot(_ name: String) {
        guard let w = window() else { return }
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
        p.arguments = ["-x", "-o", "-l", "\(w.windowNumber)", "\(dir)/\(name).png"]
        try? p.run()
        while p.isRunning { wait(0.02) }
    }

    private static func used() -> Double {
        var u = rusage()
        getrusage(RUSAGE_SELF, &u)
        return Double(u.ru_utime.tv_sec + u.ru_stime.tv_sec) + Double(u.ru_utime.tv_usec + u.ru_stime.tv_usec) / 1e6
    }
}
