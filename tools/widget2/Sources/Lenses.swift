import SwiftUI

// The three lenses. Each encodes one variable a table cannot show:
// the hypnogram encodes time (when cycles ran and how deep they went),
// the constellation encodes association (which patterns link, how strong),
// and the tide is texture under the mood word, whose sentence carries the fact.

// MARK: - Constellation

struct Constellation: View {
    var patterns: [PatternNode]
    var associations: [StatusDoc.Association]
    var focus: String?
    var big = false
    var dimmed: Set<String> = []
    /// The list row the keyboard is on; its star gets a ring so the map follows j/k.
    var cursor: String? = nil
    var onSelect: (PatternNode) -> Void = { _ in }
    var onClear: () -> Void = {}
    var help: HoverHelp?

    /// How close the pointer must be to a star's centre to hover or pick it.
    private var reach: CGFloat { big ? 22 : 14 }

    @State private var hover: String?
    @State private var pan: CGSize = .zero
    @State private var panStart: CGSize = .zero
    @State private var zoom: CGFloat = 1
    @State private var zoomStart: CGFloat = 1

    static let categories = ["approach", "user-preference", "tool-use", "domain", "architecture"]

    /// Stable position for a pattern: its category picks a region, its id
    /// picks a spot inside it, so the map does not reshuffle between reads.
    static func position(_ p: PatternNode, in size: CGSize) -> CGPoint {
        let cats = categories
        let i = cats.firstIndex(of: p.category) ?? cats.count
        let cols = CGFloat(cats.count + 1)
        let cx = size.width * (CGFloat(i) + 0.75) / cols
        let cy = size.height * (i % 2 == 0 ? 0.42 : 0.6)
        var hsh: UInt64 = 1469598103934665603
        for b in p.id.utf8 { hsh = (hsh ^ UInt64(b)) &* 1099511628211 }
        let a = Double(hsh % 6283) / 1000
        let rad = Double((hsh >> 16) % 1000) / 1000
        let rx = size.width / cols * 0.55, ry = size.height * 0.36
        return CGPoint(x: cx + CGFloat(cos(a) * sqrt(rad)) * rx, y: cy + CGFloat(sin(a) * sqrt(rad)) * ry)
    }

    private func place(_ p: PatternNode, _ size: CGSize) -> CGPoint {
        let b = Self.position(p, in: size)
        let c = CGPoint(x: size.width / 2, y: size.height / 2)
        return CGPoint(x: c.x + (b.x - c.x) * zoom + pan.width, y: c.y + (b.y - c.y) * zoom + pan.height)
    }

    var body: some View {
        GeometryReader { geo in
            let size = geo.size
            let byId = Dictionary(patterns.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
            let lit: Set<String> = {
                guard let f = focus ?? hover ?? cursor, byId[f] != nil else { return [] }
                // Only stars joined by a line drawn here: a larger group has members with no line between them.
                return associations.reduce(into: [f]) { s, a in
                    if a.a == f { s.insert(a.b) } else if a.b == f { s.insert(a.a) }
                }
            }()
            Canvas { ctx, _ in
                if big {
                    for (i, c) in Self.categories.enumerated() {
                        let cols = CGFloat(Self.categories.count + 1)
                        let pt = CGPoint(x: size.width / 2 + (size.width * (CGFloat(i) + 0.75) / cols - size.width / 2) * zoom + pan.width,
                                         y: size.height / 2 + (size.height * (i % 2 == 0 ? 0.06 : 0.94) - size.height / 2) + pan.height)
                        ctx.draw(Text(c.uppercased()).font(.system(size: 9, weight: .semibold)).tracking(0.6).foregroundStyle(P.category(c)), at: pt)
                    }
                }
                for a in associations {
                    guard let pa = byId[a.a], let pb = byId[a.b] else { continue }
                    let on = lit.contains(a.a) && lit.contains(a.b)
                    var p = Path(); p.move(to: place(pa, size)); p.addLine(to: place(pb, size))
                    ctx.stroke(p, with: .color(on ? P.teal : P.fg3.opacity(lit.isEmpty ? 0.35 : 0.12)), lineWidth: on ? 1.4 : 0.6)
                }
                for p in patterns {
                    let pt = place(p, size)
                    let base: CGFloat = big ? 2 : 1.2
                    let r = base + CGFloat(p.strength) * (big ? 6 : 3)
                    let faded = (!lit.isEmpty && !lit.contains(p.id)) || dimmed.contains(p.id)
                    if p.trend == "worsening" || p.trend == "reinforced" {
                        let hr = r + (big ? 6 : 3)
                        ctx.fill(Path(ellipseIn: CGRect(x: pt.x - hr, y: pt.y - hr, width: hr * 2, height: hr * 2)),
                                 with: .color((p.trend == "worsening" ? P.red : P.green).opacity(faded ? 0.04 : 0.18)))
                    }
                    ctx.fill(Path(ellipseIn: CGRect(x: pt.x - r, y: pt.y - r, width: r * 2, height: r * 2)),
                             with: .color(P.category(p.category).opacity(faded ? 0.12 : 0.35 + p.strength * 0.65)))
                    if p.id == focus {
                        ctx.stroke(Path(ellipseIn: CGRect(x: pt.x - r - 3, y: pt.y - r - 3, width: r * 2 + 6, height: r * 2 + 6)), with: .color(P.blue), lineWidth: 1.2)
                    } else if p.id == cursor || p.id == hover {
                        ctx.stroke(Path(ellipseIn: CGRect(x: pt.x - r - 3, y: pt.y - r - 3, width: r * 2 + 6, height: r * 2 + 6)),
                                   with: .color(P.fg), style: StrokeStyle(lineWidth: 1, dash: [2, 2]))
                    }
                }
                // The hovered pattern's text, in a box beside its star.
                if big, let h = hover, let n = byId[h] {
                    let pt = place(n, size)
                    let label = ctx.resolve(Text(n.text).font(.system(size: 11)).foregroundStyle(P.fg))
                    let boxW: CGFloat = 260
                    let t = label.measure(in: CGSize(width: boxW - 16, height: .infinity))
                    let w = t.width + 16, hgt = t.height + 12
                    let x = pt.x + 14 + w > size.width ? pt.x - 14 - w : pt.x + 14
                    let y = min(max(pt.y - hgt / 2, 4), size.height - hgt - 4)
                    let box = CGRect(x: x, y: y, width: w, height: hgt)
                    ctx.fill(Path(roundedRect: box, cornerRadius: 6), with: .color(P.card2))
                    ctx.stroke(Path(roundedRect: box, cornerRadius: 6), with: .color(P.hair), lineWidth: 0.5)
                    ctx.draw(label, in: box.insetBy(dx: 8, dy: 6))
                }
            }
            .overlay(alignment: .bottomTrailing) {
                if big {
                    HStack(spacing: 4) {
                        zoomButton("minus.magnifyingglass", "Zoom out") { zoom = max(0.6, zoom / 1.3); zoomStart = zoom }
                        zoomButton("arrow.counterclockwise", "Reset the view") { zoom = 1; zoomStart = 1; pan = .zero; panStart = .zero }
                        zoomButton("plus.magnifyingglass", "Zoom in") { zoom = min(4, zoom * 1.3); zoomStart = zoom }
                    }
                    .padding(8)
                }
            }
            .contentShape(Rectangle())
            .onContinuousHover { phase in
                switch phase {
                case .active(let pt):
                    let n = patterns.min { dist(place($0, size), pt) < dist(place($1, size), pt) }
                    if let n, dist(place(n, size), pt) < reach {
                        hover = n.id
                        // The pattern text shows in the box beside the star, so the status line stays one short line.
                        help?.text = big
                            ? "\(n.category) · strength \(String(format: "%.2f", n.strength)) · rank \(n.rank) of \(patterns.count) · \(n.trend) · click to open"
                            : "\(n.category) · \(n.trend)"
                    } else { hover = nil; help?.text = "" }
                case .ended: hover = nil; help?.text = ""
                }
            }
            .simultaneousGesture(SpatialTapGesture().onEnded { v in
                let n = patterns.min { dist(place($0, size), v.location) < dist(place($1, size), v.location) }
                if let n, dist(place(n, size), v.location) < reach { onSelect(n) } else { onClear() }
            })
            .gesture(big ? DragGesture(minimumDistance: 4)
                .onChanged { v in pan = CGSize(width: panStart.width + v.translation.width, height: panStart.height + v.translation.height) }
                .onEnded { _ in panStart = pan } : nil)
            .simultaneousGesture(big ? MagnifyGesture()
                .onChanged { v in zoom = max(0.6, min(4, zoomStart * v.magnification)) }
                .onEnded { _ in zoomStart = zoom } : nil)
        }
    }

    private func dist(_ a: CGPoint, _ b: CGPoint) -> CGFloat { hypot(a.x - b.x, a.y - b.y) }

    private func zoomButton(_ icon: String, _ label: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon).font(.system(size: 11)).foregroundStyle(P.fg2)
                .frame(width: 24, height: 22)
                .background(RoundedRectangle(cornerRadius: 5).fill(P.card2))
                .overlay(RoundedRectangle(cornerRadius: 5).stroke(P.hair, lineWidth: 0.5))
        }
        .buttonStyle(.plain)
        .focusEffectDisabled()
        .help(label)
        .accessibilityLabel(label)
    }
}

// MARK: - Tide

/// Texture under the dropdown's top strip. Its height follows the mood
/// level; the fact itself is the mood word's sentence.
struct Tide: View {
    var level: Int
    var body: some View {
        GeometryReader { geo in
            let w = geo.size.width, h = geo.size.height
            Path { p in
                // Amplitudes scale with the band, so the swell reads at any height.
                let a = h * 0.4
                let base = h * (0.7 - 0.1 * CGFloat(min(level, 3)))
                p.move(to: CGPoint(x: 0, y: base))
                p.addCurve(to: CGPoint(x: w * 0.5, y: base - a * 0.25), control1: CGPoint(x: w * 0.15, y: base - a), control2: CGPoint(x: w * 0.3, y: base + a * 0.7))
                p.addCurve(to: CGPoint(x: w, y: base - a * 0.15), control1: CGPoint(x: w * 0.7, y: base - a * 1.1), control2: CGPoint(x: w * 0.85, y: base + a * 0.6))
                p.addLine(to: CGPoint(x: w, y: h)); p.addLine(to: CGPoint(x: 0, y: h)); p.closeSubpath()
            }
            .fill(LinearGradient(colors: [P.violet.opacity(0.14), P.blue.opacity(0.16), P.teal.opacity(0.12)], startPoint: .leading, endPoint: .trailing))
        }
        .allowsHitTesting(false)
    }
}
