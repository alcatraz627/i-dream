import AppKit
import SwiftUI

/// The panel that hangs flush under the menu bar icon, with no arrow, the way the
/// system's own menu bar panels do. The same shape as Switchboard's.
///
/// It fades in, keeps its top edge in place while its content grows, and closes on
/// esc, on a click anywhere else, and when another app or Space comes forward.
final class AnchoredPanel {
    let window = AnchoredWindow()
    /// Runs after each close, however it came about.
    var onClose: () -> Void = {}
    /// Keys the content answers itself; true when it took the key.
    var onKey: (NSEvent) -> Bool = { _ in false }
    private var monitors: [Any] = []
    private var watches: [NSObjectProtocol] = []
    private weak var button: NSButton?
    private var closedOutsideAt: TimeInterval = -1

    init(_ content: NSViewController) {
        window.contentViewController = content
        window.onKey = { [weak self] in self?.key($0) ?? false }
    }

    var isShown: Bool { window.isVisible }

    /// The press behind this click has already closed the panel, so the click must not open it again.
    /// It happens when another app comes forward while the icon is held down.
    var justClosed: Bool { ProcessInfo.processInfo.systemUptime - closedOutsideAt < 0.4 }

    /// Hang the panel under the icon and give it the keyboard, without bringing the app forward.
    func show(under view: NSButton) {
        guard !isShown else { return }
        window.anchor(below: view)
        window.alphaValue = Motion.reduced ? 1 : 0
        window.makeKeyAndOrderFront(nil)
        // Tab still walks the controls; opening alone puts a ring on none of them.
        window.makeFirstResponder(nil)
        if !Motion.reduced { NSAnimationContext.runAnimationGroup { $0.duration = Motion.fastTime; window.animator().alphaValue = 1 } }
        button = view
        // The button drops its own highlight as the click ends.
        DispatchQueue.main.async { [weak self] in if self?.isShown == true { view.highlight(true) } }
        let clicks: NSEvent.EventTypeMask = [.leftMouseDown, .rightMouseDown]
        // macOS can report a click on the icon as another app's; closing here would let that same click open the menu again.
        if let m = NSEvent.addGlobalMonitorForEvents(matching: clicks, handler: { [weak self, weak view] _ in
            // Read at the click: the count beside the icon can change its width while the menu is open.
            let icon = view.flatMap { v in v.window?.convertToScreen(v.convert(v.bounds, to: nil)) } ?? .zero
            if !icon.insetBy(dx: -2, dy: -4).contains(NSEvent.mouseLocation) { self?.closeFromOutside() }
        }) { monitors.append(m) }
        if let m = NSEvent.addLocalMonitorForEvents(matching: clicks, handler: { [weak self] e in
            // The icon closes the panel with its own click; a menu opened from a row is part of the panel.
            if let self, let w = e.window, w !== self.window, w !== self.button?.window, w.parent !== self.window,
               !String(describing: type(of: w)).contains("Menu") { self.close() }
            return e
        }) { monitors.append(m) }
        let ws = NSWorkspace.shared.notificationCenter
        for n in [NSWorkspace.didActivateApplicationNotification, NSWorkspace.activeSpaceDidChangeNotification] {
            watches.append(ws.addObserver(forName: n, object: nil, queue: .main) { [weak self] _ in self?.closeFromOutside() })
        }
    }

    private func closeFromOutside() {
        if isShown { closedOutsideAt = ProcessInfo.processInfo.systemUptime }
        close()
    }

    func close() {
        monitors.forEach(NSEvent.removeMonitor)
        watches.forEach(NSWorkspace.shared.notificationCenter.removeObserver)
        monitors = []
        watches = []
        guard isShown else { return }
        window.orderOut(nil)
        button?.highlight(false)
        onClose()
    }

    private func key(_ e: NSEvent) -> Bool {
        if e.keyCode == 53 { close(); return true }
        return onKey(e)
    }
}

/// A borderless window above other apps, on every Space, that can take the keyboard
/// while another app stays in front.
final class AnchoredWindow: NSPanel {
    var onKey: (NSEvent) -> Bool = { _ in false }
    private var keepsTopEdge = false

    init() {
        super.init(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        level = .statusBar
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        // The icon still answers after ⌘H has hidden the app's windows.
        canHide = false
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient, .ignoresCycle]
    }

    override var canBecomeKey: Bool { !ignoresMouseEvents }
    override var canBecomeMain: Bool { false }

    /// Keys are offered to the panel before its controls, so esc and the arrows work wherever the focus is.
    override func sendEvent(_ e: NSEvent) {
        if e.type == .keyDown, e.modifierFlags.intersection([.command, .control, .option]).isEmpty, onKey(e) { return }
        super.sendEvent(e)
    }

    override func setFrame(_ rect: NSRect, display flag: Bool) {
        var r = rect
        if keepsTopEdge, frame.height > 0, r.height != frame.height { r.origin.y = frame.maxY - r.height }
        super.setFrame(r, display: flag)
    }

    /// Centred under the icon, kept on the screen, a few points below the menu bar.
    func anchor(below view: NSView) {
        guard let bar = view.window, let screen = bar.screen ?? NSScreen.main else { return }
        hang(from: bar.convertToScreen(view.convert(view.bounds, to: nil)), in: screen.visibleFrame)
    }

    func hang(from icon: NSRect, in area: NSRect) {
        contentView?.layoutSubtreeIfNeeded()
        let asked = contentViewController?.preferredContentSize ?? .zero
        let size = asked.width > 0 && asked.height > 0 ? asked : contentView?.fittingSize ?? frame.size
        let x = min(max(icon.midX - size.width / 2, area.minX + 6), area.maxX - size.width - 6)
        keepsTopEdge = false
        setFrame(NSRect(x: x, y: icon.minY - size.height - 5, width: size.width, height: size.height), display: true)
        keepsTopEdge = true
    }
}

extension View {
    /// The rounded, translucent backdrop a menu bar panel sits on, with a hairline that
    /// keeps its edge on a desktop of a similar colour.
    func panelSurface(_ material: NSVisualEffectView.Material = .popover) -> some View {
        let shape = RoundedRectangle(cornerRadius: 12.sp, style: .continuous)
        return background(VisualEffect(material: material, cornerRadius: 12.sp).overlay(P.panelTint).clipShape(shape))
            .overlay(shape.strokeBorder(P.panelLine).allowsHitTesting(false))
            .clipShape(shape)
    }
}

/// The row the arrow keys are on in the menu, and what return does there.
final class MenuCursor: ObservableObject {
    struct Stop { let id: UUID; let act: () -> Void }
    @Published private(set) var at: UUID?
    /// Every row in the order it is drawn, written as the menu lays out.
    var stops: [Stop] = []
    /// Where in the order it last was, for when that row has gone.
    private var last = 0
    /// The row the pointer is on, where the arrows start from.
    private var under: UUID?
    /// Where the pointer rested when an arrow was pressed.
    private var rested = NSPoint.zero

    func clear() { if at != nil { at = nil } }

    /// The pointer came onto a row, so it is the lit one and the arrows' row lets go. A row that
    /// scrolled under a resting pointer changes nothing.
    func point(_ id: UUID) {
        under = id
        if at != nil, NSEvent.mouseLocation != rested { at = nil }
    }

    func leave(_ id: UUID) { if under == id { under = nil } }

    /// ↑ ↓ and j k move, return opens; true when the key was one of these.
    func take(_ e: NSEvent) -> Bool {
        switch (e.keyCode, e.charactersIgnoringModifiers) {
        case (125, _), (_, "j"): return move(1)
        case (126, _), (_, "k"): return move(-1)
        case (36, _), (76, _):
            guard let s = stops.first(where: { $0.id == at }) else { return false }
            // Held down, return acts once.
            if !e.isARepeat { s.act() }
            return true
        default: return false
        }
    }

    private func move(_ d: Int) -> Bool {
        guard !stops.isEmpty else { return true }
        // A row that answered and went leaves its place: the next one down has moved into it.
        rested = NSEvent.mouseLocation
        let i = stops.firstIndex { $0.id == at ?? under } ?? (at == nil ? nil : d > 0 ? last - 1 : last)
        last = i.map { min(max($0 + d, 0), stops.count - 1) } ?? (d > 0 ? 0 : stops.count - 1)
        at = stops[last].id
        return true
    }
}

struct MenuStops: PreferenceKey {
    static var defaultValue: [MenuCursor.Stop] = []
    static func reduce(value: inout [MenuCursor.Stop], nextValue: () -> [MenuCursor.Stop]) { value += nextValue() }
}

/// Puts a control on the arrow keys' path, and shades it while they are on it.
private struct MenuStopMark: ViewModifier {
    @EnvironmentObject private var cursor: MenuCursor
    @State private var id = UUID()
    var pad: CGFloat
    var radius: CGFloat
    var act: () -> Void

    func body(content: Content) -> some View {
        let on = cursor.at == id
        content
            .background(RoundedRectangle(cornerRadius: radius).fill(on ? P.sel : .clear).padding(-pad))
            .onHover { if $0 { cursor.point(id) } else { cursor.leave(id) } }
            .accessibilityAddTraits(on ? .isSelected : [])
            // The controls inside a row come after the row itself.
            .transformPreference(MenuStops.self) { $0.insert(.init(id: id, act: act), at: 0) }
            .id(id)
    }
}

extension View {
    func menuStop(pad: CGFloat = 0, radius: CGFloat = 0, _ act: @escaping () -> Void) -> some View {
        modifier(MenuStopMark(pad: pad, radius: radius, act: act))
    }
}

/// Keeps the row the arrows are on in view.
struct FollowCursor: View {
    @EnvironmentObject private var cursor: MenuCursor
    var proxy: ScrollViewProxy
    var body: some View {
        Color.clear.onChange(of: cursor.at) { _, id in if let id { proxy.scrollTo(id) } }
    }
}

/// What resting on the icon shows: the headline, what needs the owner, and what runs next.
/// It takes no clicks; the menu is one click away.
struct HoverCard: View {
    @ObservedObject var model: AppModel

    var body: some View {
        VStack(alignment: .leading, spacing: 10.sp) {
            if let r = model.record {
                let h = model.headline(r)
                HStack(spacing: 10.sp) {
                    HeroTile(icon: h.icon, tint: h.tint)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(h.title).font(F.hero).foregroundStyle(P.fg)
                        if !h.sub.isEmpty { Text(h.sub).font(F.heroSub).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true) }
                    }
                }
                // Only what the headline leaves out: a page that waits while something has stopped.
                let rows = h.sev == .bad ? r.you : []
                if !rows.isEmpty {
                    VStack(alignment: .leading, spacing: 5.sp) {
                        ForEach(Array(rows)) { row in
                            HStack(alignment: .firstTextBaseline, spacing: 7.sp) {
                                Dot(color: P.sev(row.sev), size: 6)
                                Text(row.title).font(F.body).foregroundStyle(P.fg).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                }
                Rectangle().fill(P.hair).frame(height: 0.5)
                VStack(alignment: .leading, spacing: 3.sp) {
                    if let j = r.jobs.filter({ ($0.held ?? $0.next) != nil }).min(by: { ($0.held ?? $0.next)! < ($1.held ?? $1.next)! }) {
                        line("Next", "\(j.title), \(whenText((j.held ?? j.next)!, r.now).components(separatedBy: " (")[0])")
                    }
                    if let at = r.lastProductive { line("Last useful", "\(ageText(r.now.timeIntervalSince(at))) ago") }
                    if !r.since.unseen.isEmpty { line("New", plural(r.since.unseen.count, "change")) }
                }
            } else {
                Text("No reading yet").font(F.body).foregroundStyle(P.fg2)
            }
        }
        .padding(12.sp)
        .frame(width: 290.sp, alignment: .leading)
    }

    private func line(_ label: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8.sp) {
            Text(label).font(F.meta).foregroundStyle(P.fg2).frame(width: 72.sp, alignment: .leading)
            Text(value).font(F.meta).foregroundStyle(P.fg).fixedSize(horizontal: false, vertical: true)
        }
    }
}
