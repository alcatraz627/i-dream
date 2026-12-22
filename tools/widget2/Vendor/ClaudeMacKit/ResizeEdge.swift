import AppKit

/// The edge a person grabs to resize a floating window that has no title bar.
///
/// macOS gives such a window an edge a few points thick with nothing to show for it. This one is wide enough to catch,
/// glows softly while the pointer is on the window, and lights up the side or corner a press would take.
///
/// Wrap the window's content in it, make the window borderless without `.resizable`, and give the window
/// `windowFrame(for:)` of the frame the content should have. The band stands mostly outside the content, in a clear
/// margin of the window, so it covers none of it. Save and compare `contentFrame(for:)`, never the window's own frame.
public final class ResizeEdge: NSView {
    /// A side, or two sides that meet in a corner.
    public struct Part: OptionSet, Hashable, Sendable {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }
        public static let left = Part(rawValue: 1), right = Part(rawValue: 2), top = Part(rawValue: 4), bottom = Part(rawValue: 8)
    }

    /// How far the band reaches out of the content and into it, and how much of each side belongs to its corner.
    public static let outside: CGFloat = 10, inside: CGFloat = 4, corner: CGFloat = 26

    /// The glow's colour, asked for each time it lights up.
    public var tint: () -> NSColor = { .controlAccentColor }
    public var cornerRadius: CGFloat = 12 { didSet { needsLayout = true } }
    /// A folded window keeps its height: only its left and right sides are caught.
    public var widthOnly = false { didSet { light(hot) } }
    public var minimum = NSSize(width: 160, height: 80)
    /// Runs once when a resize ends, for saving the new frame.
    public var ended: () -> Void = {}

    public let content: NSView
    /// The part under the pointer, or being dragged.
    public private(set) var hot: Part = []
    private var over = false
    private var grab: (part: Part, mouse: NSPoint, frame: NSRect)?
    private let rim = CAShapeLayer(), bar = CAShapeLayer()
    /// Whether the window had a shadow before the glow took its place.
    private var shadowed = false

    public init(_ content: NSView) {
        self.content = content
        super.init(frame: content.frame.insetBy(dx: -Self.outside, dy: -Self.outside))
        wantsLayer = true
        layer?.masksToBounds = false
        content.translatesAutoresizingMaskIntoConstraints = false
        addSubview(content)
        NSLayoutConstraint.activate([
            content.leadingAnchor.constraint(equalTo: leadingAnchor, constant: Self.outside),
            content.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -Self.outside),
            content.topAnchor.constraint(equalTo: topAnchor, constant: Self.outside),
            content.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -Self.outside),
        ])
        for (l, width, blur) in [(rim, CGFloat(2), CGFloat(4)), (bar, CGFloat(5), CGFloat(5))] {
            l.fillColor = nil
            l.lineWidth = width
            l.lineCap = .round
            l.shadowRadius = blur
            l.shadowOffset = .zero
            l.shadowOpacity = 1
            l.opacity = 0
            l.zPosition = 10
            layer?.addSublayer(l)
        }
    }
    @available(*, unavailable) public required init?(coder: NSCoder) { fatalError("not used from a nib") }

    // ── Frames ──

    public static func windowFrame(for content: NSRect) -> NSRect { content.insetBy(dx: -outside, dy: -outside) }
    public static func contentFrame(for window: NSRect) -> NSRect { window.insetBy(dx: outside, dy: outside) }

    /// The part of a window this size that a point takes, the origin at its bottom left. Empty over the content.
    public static func part(at p: NSPoint, in size: NSSize, widthOnly: Bool = false) -> Part {
        let band = outside + inside
        guard NSRect(origin: .zero, size: size).contains(p) else { return [] }
        let l = p.x < band, r = p.x > size.width - band, b = p.y < band, t = p.y > size.height - band
        if widthOnly { return l ? .left : r ? .right : [] }
        guard l || r || b || t else { return [] }
        // on a side, the last stretch before its end takes the corner; a short side gives each corner a third
        let across = min(outside + corner, size.width / 3), up = min(outside + corner, size.height / 3)
        var part: Part = []
        if l || ((t || b) && p.x < across) { part.insert(.left) } else if r || ((t || b) && p.x > size.width - across) { part.insert(.right) }
        if b || ((l || r) && p.y < up) { part.insert(.bottom) } else if t || ((l || r) && p.y > size.height - up) { part.insert(.top) }
        return part
    }

    /// A frame with one part moved. The opposite sides stay put, whatever the smallest size does.
    public static func resized(_ f: NSRect, _ part: Part, by d: NSPoint, minimum: NSSize) -> NSRect {
        var r = f
        if part.contains(.right) { r.size.width = max(minimum.width, f.width + d.x) }
        if part.contains(.left) { r.size.width = max(minimum.width, f.width - d.x) }
        if part.contains(.top) { r.size.height = max(minimum.height, f.height + d.y) }
        if part.contains(.bottom) { r.size.height = max(minimum.height, f.height - d.y) }
        return anchored(r.size, to: f, part)
    }
    /// A size laid against the sides that are not being moved.
    static func anchored(_ s: NSSize, to f: NSRect, _ part: Part) -> NSRect {
        NSRect(x: part.contains(.left) ? f.maxX - s.width : f.minX, y: part.contains(.bottom) ? f.maxY - s.height : f.minY, width: s.width, height: s.height)
    }

    // ── The pointer ──

    private func part(_ e: NSEvent) -> Part { Self.part(at: convert(e.locationInWindow, from: nil), in: bounds.size, widthOnly: widthOnly) }

    public override func hitTest(_ point: NSPoint) -> NSView? {
        let p = superview.map { convert(point, from: $0) } ?? point
        guard bounds.contains(p) else { return nil }
        return Self.part(at: p, in: bounds.size, widthOnly: widthOnly).isEmpty ? super.hitTest(point) : self
    }
    public override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    public override var mouseDownCanMoveWindow: Bool { false }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // Said outright, a window takes presses on its clear parts too. Left unsaid, macOS lets them through to
        // whatever is behind, and the margin could not be caught.
        if let w = window, !w.ignoresMouseEvents { w.ignoresMouseEvents = false }
    }
    public override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.filter { $0.owner === self }.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.activeAlways, .inVisibleRect, .mouseEnteredAndExited, .mouseMoved, .cursorUpdate], owner: self))
    }
    public override func mouseEntered(with e: NSEvent) { over = true; light(part(e)) }
    public override func mouseMoved(with e: NSEvent) {
        over = true
        let p = part(e), was = hot
        light(p)
        if !p.isEmpty { Self.cursor(p).set() } else if !was.isEmpty { NSCursor.arrow.set() }
    }
    public override func cursorUpdate(with e: NSEvent) {
        let p = part(e)
        p.isEmpty ? super.cursorUpdate(with: e) : Self.cursor(p).set()
    }
    public override func mouseExited(with e: NSEvent) {
        guard grab == nil else { over = false; return }
        over = false
        if !hot.isEmpty { NSCursor.arrow.set() }
        light([])
    }
    public override func mouseDown(with e: NSEvent) {
        let p = part(e)
        guard let w = window, !p.isEmpty else { return super.mouseDown(with: e) }
        grab = (p, NSEvent.mouseLocation, w.frame)
        light(p)
    }
    public override func mouseDragged(with e: NSEvent) {
        guard let g = grab else { return super.mouseDragged(with: e) }
        let now = NSEvent.mouseLocation
        drag(g.part, from: g.frame, by: NSPoint(x: now.x - g.mouse.x, y: now.y - g.mouse.y))
        Self.cursor(g.part).set()
    }
    public override func mouseUp(with e: NSEvent) {
        guard grab != nil else { return super.mouseUp(with: e) }
        grab = nil
        light(over ? part(e) : [])
        ended()
    }

    /// Moves one part of the window from the frame it had when it was grabbed.
    public func drag(_ part: Part, from start: NSRect, by d: NSPoint) {
        guard let w = window else { return }
        var d = d
        // the top stops under the menu bar, where the window's own top row could no longer be reached
        if part.contains(.top), let room = w.screen?.visibleFrame { d.y = min(d.y, max(0, room.maxY + Self.outside - start.maxY)) }
        let least = NSSize(width: minimum.width + 2 * Self.outside, height: minimum.height + 2 * Self.outside)
        let want = Self.resized(start, part, by: d, minimum: least)
        w.setFrame(want, display: true)
        w.layoutIfNeeded()
        // content that refuses to get smaller makes the window bigger than asked; the far sides still stay put
        if abs(w.frame.width - want.width) > 0.5 || abs(w.frame.height - want.height) > 0.5 { w.setFrame(Self.anchored(w.frame.size, to: start, part), display: true) }
    }

    static func cursor(_ p: Part) -> NSCursor {
        if #available(macOS 15, *) {
            let at: NSCursor.FrameResizePosition
            switch p {
            case [.left, .top]: at = .topLeft
            case [.right, .top]: at = .topRight
            case [.left, .bottom]: at = .bottomLeft
            case [.right, .bottom]: at = .bottomRight
            case .left: at = .left
            case .right: at = .right
            case .top: at = .top
            default: at = .bottom
            }
            return .frameResize(position: at, directions: .all)
        }
        return p == .top || p == .bottom ? .resizeUpDown : .resizeLeftRight
    }

    // ── The glow ──

    public override func layout() {
        super.layout()
        draw()
    }

    /// Lights one part, or only the soft rim when none is given, as the pointer would. For pictures too.
    public func light(_ part: Part, over inside: Bool? = nil) {
        if let inside { over = inside }
        hot = widthOnly ? part.intersection([.left, .right]) : part
        draw()
        let ink = tint()
        effectiveAppearance.performAsCurrentDrawingAppearance {
            for l in [rim, bar] { l.strokeColor = ink.cgColor; l.shadowColor = ink.cgColor }
        }
        CATransaction.begin()
        CATransaction.setAnimationDuration(0.14)
        rim.opacity = lit ? 0.45 : 0
        bar.opacity = hot.isEmpty ? 0 : 1
        CATransaction.commit()
        shade()
    }
    private var lit: Bool { over || !hot.isEmpty }

    /// macOS draws a window's shadow round everything in it, the glow too, which gives the glow a hard dark outline.
    /// So the window goes without its shadow while the glow shows.
    private func shade() {
        guard let w = window else { return }
        if lit, w.hasShadow { shadowed = true; w.hasShadow = false } else if !lit, shadowed { shadowed = false; w.hasShadow = true }
    }

    private func draw() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let ring = bounds.insetBy(dx: Self.outside - 1, dy: Self.outside - 1), r = min(cornerRadius + 1, ring.height / 2, ring.width / 2)
        if ring.width > 0, ring.height > 0 {
            rim.path = CGPath(roundedRect: ring, cornerWidth: r, cornerHeight: r, transform: nil)
            if !hot.isEmpty { bar.path = Self.stroke(hot, bounds.insetBy(dx: Self.outside - 3, dy: Self.outside - 3), r + 2) }
        }
        CATransaction.commit()
    }

    /// The bright bar: a corner's bend with a short leg each way, or the middle of a side.
    static func stroke(_ part: Part, _ b: NSRect, _ r: CGFloat) -> CGPath {
        let path = CGMutablePath(), leg = min(corner, b.width / 3, b.height / 3)
        let x = part.contains(.left) ? b.minX : b.maxX, y = part.contains(.bottom) ? b.minY : b.maxY
        let inX: CGFloat = part.contains(.left) ? 1 : -1, inY: CGFloat = part.contains(.bottom) ? 1 : -1
        let sideways = !part.isDisjoint(with: [.left, .right]), upright = !part.isDisjoint(with: [.top, .bottom])
        if sideways && upright {
            path.move(to: CGPoint(x: x, y: y + inY * max(leg, r)))
            path.addLine(to: CGPoint(x: x, y: y + inY * r))
            path.addQuadCurve(to: CGPoint(x: x + inX * r, y: y), control: CGPoint(x: x, y: y))
            path.addLine(to: CGPoint(x: x + inX * max(leg, r), y: y))
        } else if sideways {
            let trim = min(max(r, corner), b.height / 3)
            path.move(to: CGPoint(x: x, y: b.minY + trim))
            path.addLine(to: CGPoint(x: x, y: b.maxY - trim))
        } else {
            let trim = min(max(r, corner), b.width / 3)
            path.move(to: CGPoint(x: b.minX + trim, y: y))
            path.addLine(to: CGPoint(x: b.maxX - trim, y: y))
        }
        return path
    }
}
