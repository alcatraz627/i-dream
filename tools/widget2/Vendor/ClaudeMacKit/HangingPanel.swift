import AppKit
import SwiftUI

/// A panel that hangs from the menu bar, flush under the app's icon.
///
/// It takes the keyboard without bringing the app to the front, so whatever
/// the person was doing stays in front. Its top edge stays put, so content that
/// grows pushes the panel down and never up behind the menu bar. Content taller
/// than the screen scrolls, so what is at its foot can still be reached.
///
/// Used in place of a popover, whose arrow and gap leave it floating. Pair it
/// with `OutsideClick`, and put `hangingSurface()` on its content.
public final class HangingPanel: NSPanel {
    /// Escape was pressed.
    public var onCancel: (() -> Void)?
    /// A key with no ⌘, ⌃ or ⌥, offered before the panel's own controls so that
    /// arrows work wherever the focus is. Answer true when it was used.
    public var onKey: ((NSEvent) -> Bool)?
    /// The letter of a ⌘ shortcut. Answer true when it was used.
    public var onCommandKey: ((String) -> Bool)?
    private var keepsTopEdge = false
    /// The lowest the panel may reach on the screen it hangs on.
    private var foot = -CGFloat.infinity
    private let interactive: Bool

    /// A card that only shows something, such as one on hover, is not interactive.
    public init(interactive: Bool = true) {
        self.interactive = interactive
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
        ignoresMouseEvents = !interactive
    }

    public override var canBecomeKey: Bool { interactive }
    public override var canBecomeMain: Bool { false }
    public override func cancelOperation(_ sender: Any?) { onCancel?() }

    public override func sendEvent(_ e: NSEvent) {
        // macOS spends the first press on a window that has lost the keyboard, so
        // with another window of the app open a button needed a second click.
        if e.type == .leftMouseDown, interactive, !isKeyWindow, attachedSheet == nil { makeKey() }
        if e.type == .keyDown, e.modifierFlags.intersection([.command, .control, .option]).isEmpty, onKey?(e) == true { return }
        super.sendEvent(e)
    }

    public override func performKeyEquivalent(with e: NSEvent) -> Bool {
        if e.modifierFlags.intersection(.deviceIndependentFlagsMask) == .command,
           let letter = e.charactersIgnoringModifiers?.lowercased(), onCommandKey?(letter) == true { return true }
        return super.performKeyEquivalent(with: e)
    }

    public override func setFrame(_ rect: NSRect, display flag: Bool) {
        var r = rect
        if keepsTopEdge, frame.height > 0, r.height != frame.height { r.origin.y = frame.maxY - r.height }
        super.setFrame(r, display: flag)
        // Later, because the window is in the middle of answering its content.
        if keepsTopEdge, r.minY < foot, contentViewController != nil { DispatchQueue.main.async { [weak self] in self?.scrollIfTooTall() } }
    }

    /// Puts content that has outgrown the screen in a scroll view.
    private func scrollIfTooTall() {
        guard let inner = contentViewController, !(inner is HangingPanelScroll), inner.preferredContentSize.height > frame.maxY - foot else { return }
        let was = frame, room = was.maxY - foot
        contentViewController = nil
        contentViewController = HangingPanelScroll(inner, room: room)
        super.setFrame(NSRect(x: was.minX, y: foot, width: was.width, height: room), display: true)
    }

    /// Put the panel under the icon, on the icon's own screen. Set its content first.
    public func hang(below icon: NSView) {
        guard let bar = icon.window, let screen = bar.screen ?? NSScreen.main else { return }
        contentView?.layoutSubtreeIfNeeded()
        let asked = contentViewController?.preferredContentSize ?? .zero
        let size = asked.width > 0 && asked.height > 0 ? asked : contentView?.fittingSize ?? frame.size
        keepsTopEdge = false
        foot = screen.visibleFrame.minY + 6
        setFrame(Self.place(size, under: bar.convertToScreen(icon.convert(icon.bounds, to: nil)), in: screen.visibleFrame), display: true)
        scrollIfTooTall()
        keepsTopEdge = true
    }

    /// Centred under the icon, moved sideways only as far as it takes to fit the screen.
    static func place(_ size: NSSize, under icon: NSRect, in area: NSRect) -> NSRect {
        let x = min(max(icon.midX - size.width / 2, area.minX + 6), area.maxX - size.width - 6)
        return NSRect(x: x, y: icon.minY - size.height - 5, width: size.width, height: size.height)
    }
}

/// A panel's content in a scroll view. It is as tall as the content, up to the room there is.
private final class HangingPanelScroll: NSViewController {
    private let inner: NSViewController, room: CGFloat
    private var watch: CFRunLoopObserver?

    init(_ inner: NSViewController, room: CGFloat) {
        (self.inner, self.room) = (inner, room)
        super.init(nibName: nil, bundle: nil)
        addChild(inner)
    }
    required init?(coder: NSCoder) { fatalError("not used") }

    override func loadView() {
        let scroll = NSScrollView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.scrollerStyle = .overlay   // takes no width from the content
        scroll.wantsLayer = true
        scroll.layer?.cornerRadius = 14
        scroll.layer?.masksToBounds = true
        inner.view.autoresizingMask = []
        scroll.documentView = inner.view
        view = scroll
        follow()
        listen()
    }
    override func viewDidAppear() { super.viewDidAppear(); listen() }
    override func viewWillDisappear() { super.viewWillDisappear(); rest() }
    deinit { if let watch { CFRunLoopObserverInvalidate(watch) } }

    // SwiftUI tells only the window's own controller that its size changed, so this
    // one looks each time the app has finished doing something, while it is shown.
    private func listen() {
        guard watch == nil else { return }
        watch = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity.beforeWaiting.rawValue, true, 0) { [weak self] _, _ in
            MainActor.assumeIsolated { self?.follow() }
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), watch, .commonModes)
    }
    private func rest() {
        if let watch { CFRunLoopObserverInvalidate(watch) }
        watch = nil
    }

    private func follow() {
        let size = inner.preferredContentSize
        guard size != inner.view.frame.size else { return }
        inner.view.frame = NSRect(origin: .zero, size: size)
        preferredContentSize = NSSize(width: size.width, height: min(size.height, room))
    }
}

public extension View {
    /// The rounded, translucent backdrop of a hanging panel, with a hairline edge
    /// that keeps it apart from a desktop of a similar colour.
    func hangingSurface(_ material: NSVisualEffectView.Material = .popover, radius: CGFloat = 14) -> some View {
        background(VisualEffect(material: material, cornerRadius: radius))
            .overlay(RoundedRectangle(cornerRadius: radius, style: .continuous).strokeBorder(Color.primary.opacity(0.12)))
    }
}
