import AppKit
import SwiftUI

/// The system's translucent backdrop: whatever is behind the window shows
/// through, blurred, the way macOS menus and popovers do.
public struct VisualEffect: NSViewRepresentable {
    public var material: NSVisualEffectView.Material
    public var cornerRadius: CGFloat

    public init(material: NSVisualEffectView.Material, cornerRadius: CGFloat = 0) {
        self.material = material
        self.cornerRadius = cornerRadius
    }

    public func makeNSView(context: Context) -> NSVisualEffectView {
        let v = NSVisualEffectView()
        v.material = material
        v.blendingMode = .behindWindow
        // Active even though the app is never frontmost; inactive turns it flat grey.
        v.state = .active
        v.wantsLayer = true
        v.layer?.cornerRadius = cornerRadius
        v.layer?.cornerCurve = .continuous
        v.layer?.masksToBounds = cornerRadius > 0
        return v
    }

    public func updateNSView(_ v: NSVisualEffectView, context: Context) {
        v.material = material
        v.layer?.cornerRadius = cornerRadius
    }
}
