import AppKit

/// The menu bar face: the sleep-wave glyph, how many changes the owner has not
/// seen yet, and one dot only when something needs the owner.
enum StatusFace {
    /// Two stacked sine waves, the lower one fainter: a sleeper's breathing.
    /// A template image, so the menu bar tints it for dark, light and
    /// highlighted states.
    static let glyph: NSImage = {
        let size = NSSize(width: 18, height: 16)
        let img = NSImage(size: size, flipped: false) { _ in
            func wave(y: CGFloat, amp: CGFloat, alpha: CGFloat, width w: CGFloat) {
                let p = NSBezierPath()
                p.lineWidth = w
                p.lineCapStyle = .round
                p.lineJoinStyle = .round
                let x0: CGFloat = 1.5, x1: CGFloat = 16.5
                p.move(to: NSPoint(x: x0, y: y))
                let steps = 40
                for i in 1...steps {
                    let t = CGFloat(i) / CGFloat(steps)
                    let x = x0 + (x1 - x0) * t
                    p.line(to: NSPoint(x: x, y: y + amp * sin(t * 2 * .pi)))
                }
                NSColor.black.withAlphaComponent(alpha).setStroke()
                p.stroke()
            }
            wave(y: 9.6, amp: 3.0, alpha: 1.0, width: 1.6)
            wave(y: 4.2, amp: 1.7, alpha: 0.55, width: 1.4)
            return true
        }
        img.isTemplate = true
        img.accessibilityDescription = "i-dream"
        return img
    }()

    static func dot(_ color: NSColor) -> NSImage {
        let img = NSImage(size: NSSize(width: 6, height: 6), flipped: false) { r in
            color.setFill(); NSBezierPath(ovalIn: r).fill(); return true
        }
        return img
    }

    /// The text beside the glyph: the count of unseen changes, or nothing when
    /// there are none. Then a red dot when something is broken, or an amber
    /// dot and the count of items when something waits on the owner.
    static func title(_ r: Record?, reading: ReadingState) -> NSAttributedString {
        // The menu bar's own size, so the digits sit level with the neighbours.
        let font = NSFont.monospacedDigitSystemFont(ofSize: NSFont.menuBarFont(ofSize: 0).pointSize, weight: .regular)
        let out = NSMutableAttributedString()
        func text(_ s: String) { out.append(NSAttributedString(string: s, attributes: [.font: font])) }
        func pip(_ c: NSColor) {
            let a = NSTextAttachment()
            a.image = dot(c)
            // Centre the dot on the digits' x-height, not the baseline.
            a.bounds = NSRect(x: 0, y: (font.xHeight - 6) / 2 + 0.5, width: 6, height: 6)
            out.append(NSAttributedString(attachment: a))
        }
        guard let r else {
            if case .unavailable = reading { text(" —") } else if case .failed = reading { text(" !") }
            return out
        }
        let n = r.since.unseen.count
        if n > 0 { text(" \(n) new") }
        if r.statusSev == .bad {
            text(" ")
            pip(.systemRed)
        }
        // A waiting page shows whatever else is wrong: it is the one thing only the owner can clear.
        if r.awaitingItems > 0 {
            text(" ")
            pip(NSColor(srgbRed: 0.85, green: 0.64, blue: 0.11, alpha: 1))
            text(" \(r.awaitingItems)")
        }
        return out
    }

    static func tooltip(_ r: Record?) -> String {
        guard let r else { return "i-dream" }
        var parts = ["last productive cycle " + ageText(r.lastProductive.map { r.now.timeIntervalSince($0) }) + " ago"
                     + (r.lastProductive.map { ", " + absoluteTime($0) } ?? "")]
        if !r.since.unseen.isEmpty { parts.insert("\(plural(r.since.unseen.count, "change")) since you last looked", at: 0) }
        if r.awaitingItems > 0 { parts.append("\(plural(r.awaitingItems, "item")) waiting on you") }
        if r.broken > 0 { parts.append("\(r.broken) broken") }
        // The source's id and its raw reason belong in the Ledger pane, not a tooltip.
        if !r.dead.isEmpty { parts.append("\(plural(r.dead.count, "source")) stopped sending") }
        if !r.daemonRunning {
            parts.append("daemon \(r.daemonWord)")
            parts.append("last cycle \(ageText(r.lastCycle.map { r.now.timeIntervalSince($0) })) ago")
        }
        // One idea per line: a tooltip that runs on is read as noise.
        return parts.joined(separator: "\n")
    }
}
