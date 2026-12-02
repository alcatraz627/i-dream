import AppKit
import SwiftUI

/// The system's translucent backdrop: whatever is behind the window shows
/// through, blurred, the way macOS menus and popovers do. Shared with the other
/// Claude-made Mac apps; see ~/.claude/features/macos-menubar-widget.md §14.
struct VisualEffect: NSViewRepresentable {
    var material: NSVisualEffectView.Material
    var cornerRadius: CGFloat = 0

    func makeNSView(context: Context) -> NSVisualEffectView {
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

    func updateNSView(_ v: NSVisualEffectView, context: Context) {
        v.material = material
        v.layer?.cornerRadius = cornerRadius
    }
}
