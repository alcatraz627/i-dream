import AppKit
import SwiftUI

/// A panel that hangs from the menu bar, flush under the app's icon.
///
/// It takes the keyboard without bringing the app to the front, so whatever
/// the person was doing stays in front. Its top edge stays put, so content that
/// grows pushes the panel down and never up behind the menu bar.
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
    }

    /// Put the panel under the icon, on the icon's own screen. Set its content first.
    public func hang(below icon: NSView) {
        guard let bar = icon.window, let screen = bar.screen ?? NSScreen.main else { return }
        contentView?.layoutSubtreeIfNeeded()
        let asked = contentViewController?.preferredContentSize ?? .zero
        let size = asked.width > 0 && asked.height > 0 ? asked : contentView?.fittingSize ?? frame.size
        keepsTopEdge = false
        setFrame(Self.place(size, under: bar.convertToScreen(icon.convert(icon.bounds, to: nil)), in: screen.visibleFrame), display: true)
        keepsTopEdge = true
    }

    /// Centred under the icon, moved sideways only as far as it takes to fit the screen.
    static func place(_ size: NSSize, under icon: NSRect, in area: NSRect) -> NSRect {
        let x = min(max(icon.midX - size.width / 2, area.minX + 6), area.maxX - size.width - 6)
        return NSRect(x: x, y: icon.minY - size.height - 5, width: size.width, height: size.height)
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
