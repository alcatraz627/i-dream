import AppKit

extension SettingsKit {
    /// The moving picture behind an app's name in its Settings window. Every
    /// app draws its own, and no two share one. This holds what they have in
    /// common: when to move, when to hold still, and where the pointer is.
    ///
    /// A subclass puts its layers on `stage`, lays them out in `place`, starts
    /// what repeats in `move`, and answers the pointer in `pointer(at:)`.
    /// Core Animation does all the moving, so the app itself does nothing
    /// between readings.
    open class BannerView: NSView {
        public let stage = CALayer()
        private var watches: [(center: NotificationCenter, token: NSObjectProtocol)] = []

        public init() {
            super.init(frame: .zero)
            wantsLayer = true
            layer?.masksToBounds = true
            layer?.addSublayer(stage)
        }
        public required init?(coder: NSCoder) { fatalError("not used") }
        deinit { watches.forEach { $0.center.removeObserver($0.token) } }

        /// Lay the layers out for the current size, theme and readings.
        open func place() {}
        /// Start whatever repeats. Called again when the window comes back into view.
        open func move() {}
        /// The pointer is at this point, or has left. Never called with Reduce Motion on.
        open func pointer(at point: CGPoint?) {}

        /// Show new readings. `glide` moves to them; `restart` begins the repeating part again.
        public func refresh(glide: Bool = true, restart: Bool = false) {
            guard bounds.width > 0, bounds.height > 0 else { return }
            CATransaction.begin()
            if glide, !SettingsKit.still { CATransaction.setAnimationDuration(0.8) } else { CATransaction.setDisableActions(true) }
            stage.frame = bounds
            effectiveAppearance.performAsCurrentDrawingAppearance { place() }
            sharpen(stage, window?.backingScaleFactor ?? 2)
            CATransaction.commit()
            if restart { settle() }
        }

        /// Behind another window, in a closed one, or with Reduce Motion on, nothing moves.
        private func settle() {
            quiet(stage)
            if !SettingsKit.still, window?.occlusionState.contains(.visible) == true { move() }
        }
        private func quiet(_ l: CALayer) { l.removeAllAnimations(); parts(l).forEach(quiet) }
        private func sharpen(_ l: CALayer, _ scale: CGFloat) { l.contentsScale = scale; parts(l).forEach { sharpen($0, scale) } }
        /// A mask is not among the sublayers, and can move like one.
        private func parts(_ l: CALayer) -> [CALayer] { (l.sublayers ?? []) + (l.mask.map { [$0] } ?? []) }

        open override func layout() { super.layout(); refresh(glide: false, restart: true) }
        open override func viewDidChangeEffectiveAppearance() { super.viewDidChangeEffectiveAppearance(); refresh(glide: false) }
        open override func viewDidChangeBackingProperties() { super.viewDidChangeBackingProperties(); refresh(glide: false) }

        open override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            watches.forEach { $0.center.removeObserver($0.token) }
            watches = []
            guard let window else { return }
            func watch(_ center: NotificationCenter, _ name: Notification.Name, _ object: Any?) {
                watches.append((center, center.addObserver(forName: name, object: object, queue: .main) { [weak self] _ in self?.settle() }))
            }
            watch(.default, NSWindow.didChangeOcclusionStateNotification, window)
            watch(NSWorkspace.shared.notificationCenter, NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, nil)
        }

        // The pointer is followed without being taken: a click goes to what is in front.
        open override func hitTest(_ point: NSPoint) -> NSView? { nil }
        open override func updateTrackingAreas() {
            super.updateTrackingAreas()
            trackingAreas.forEach(removeTrackingArea)
            addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect], owner: self))
        }
        open override func mouseEntered(with e: NSEvent) { follow(e) }
        open override func mouseMoved(with e: NSEvent) { follow(e) }
        open override func mouseExited(with e: NSEvent) { if !SettingsKit.still { pointer(at: nil) } }
        private func follow(_ e: NSEvent) { if !SettingsKit.still { pointer(at: convert(e.locationInWindow, from: nil)) } }

        /// Layers are missing from a picture made without a screen, so one draws them.
        open override func draw(_ dirty: NSRect) {
            guard let ctx = NSGraphicsContext.current, !ctx.isDrawingToScreen else { return }
            stage.render(in: ctx.cgContext)
        }
    }
}
