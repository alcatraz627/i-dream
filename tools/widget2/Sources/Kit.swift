import AppKit
import SwiftUI

// The design kit: one palette for dark and light, one type ramp, one
// severity scale, and the small marks every surface shares. Colour says
// state only (a dot or text, never a fill behind a row), the icon says kind,
// and type says rank.

private func dyn(_ dark: UInt32, _ light: UInt32, _ alphaDark: CGFloat = 1, _ alphaLight: CGFloat = 1) -> Color {
    Color(nsColor: NSColor(name: nil) { ap in
        let isDark = ap.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        let v = isDark ? dark : light
        return NSColor(srgbRed: CGFloat((v >> 16) & 0xFF) / 255, green: CGFloat((v >> 8) & 0xFF) / 255,
                       blue: CGFloat(v & 0xFF) / 255, alpha: isDark ? alphaDark : alphaLight)
    })
}

enum P {
    static let bg = dyn(0x1E1E20, 0xF6F6F8)
    static let win = dyn(0x1C1C1E, 0xF5F5F7)
    static let side = dyn(0x232326, 0xEBEBEE)
    /// A card on the dashboard's translucent backdrop: near-solid, so its text
    /// reads on any wallpaper while the backdrop around it shows through.
    static let card = dyn(0x2A2A2E, 0xFFFFFF, 0.94, 0.92)
    static let card2 = dyn(0xFFFFFF, 0x000000, 0.10, 0.08)
    static let hair = dyn(0xFFFFFF, 0x000000, 0.10, 0.10)
    static let fg = dyn(0xECECF0, 0x1D1D1F)
    static let fg2 = dyn(0xA6A6AD, 0x5C5C62)
    static let fg3 = dyn(0x6D6D75, 0x9A9AA2)
    static let green = dyn(0x35C05C, 0x2E9E58)
    static let amber = dyn(0xD9A21B, 0xC98A12)
    static let red = dyn(0xE25D55, 0xCE4B43)
    static let blue = dyn(0x5AA2FF, 0x2F7AE5)
    static let violet = dyn(0xA78BFA, 0x7C5CF0)
    static let teal = dyn(0x4FD1C5, 0x0F9D8F)
    static let sel = dyn(0x5AA2FF, 0x2F7AE5, 0.16, 0.13)

    static func sev(_ s: Sev) -> Color {
        switch s {
        case .ok: green
        case .wait, .warn: amber
        case .bad: red
        case .none: fg3
        }
    }
    /// Quiet identity hues for pattern categories, never used for severity.
    static func category(_ c: String) -> Color {
        switch c {
        case "approach": violet
        case "user-preference": teal
        case "tool-use": blue
        case "domain": dyn(0xC9B48F, 0xA98A4F)
        case "architecture": dyn(0x8FB2C9, 0x5F8AA8)
        default: fg3
        }
    }
}

/// Apply the appearance setting ("system", "dark" or "light") to every window.
func applyAppearance(_ v: String?) {
    NSApp.appearance = v == "dark" ? NSAppearance(named: .darkAqua) : v == "light" ? NSAppearance(named: .aqua) : nil
}

/// The one size setting: S, M or L. Type grows most, icons less, controls least.
enum UIScale: String, CaseIterable, Identifiable {
    case small = "S", medium = "M", large = "L"
    var id: String { rawValue }
    var text: CGFloat { switch self { case .small: 1.0; case .medium: 1.12; case .large: 1.26 } }
    static var current: UIScale {
        UIScale(rawValue: UserDefaults.standard.string(forKey: "ui.scale") ?? "S") ?? .small
    }
}

enum F {
    static var k: CGFloat { UIScale.current.text }
    static var label: Font { .system(size: 10 * k, weight: .semibold) }
    static var title: Font { .system(size: 13 * k, weight: .semibold) }
    static var head: Font { .system(size: 15 * k, weight: .semibold) }
    static var big: Font { .system(size: 20 * k, weight: .semibold).monospacedDigit() }
    static var body: Font { .system(size: 12.5 * k) }
    static var meta: Font { .system(size: 11 * k) }
    static var mono: Font { .system(size: 10.5 * k, design: .monospaced) }
}

/// "just now", "4m", "3h", "2d": the age grammar every row uses.
func ageText(_ t: TimeInterval?) -> String {
    guard let t else { return "—" }
    if t < 60 { return "<1m" }
    if t < 3600 { return "\(Int(t / 60))m" }
    if t < 86400 * 2 { return "\(Int(t / 3600))h" }
    return "\(Int(t / 86400))d"
}

/// A future time as a person says it: "today 19:35 (in 3h)",
/// "tomorrow 04:30 (in 12h)", "Tue 13:00 (in 6d)".
func whenText(_ at: Date, _ now: Date) -> String {
    let cal = Calendar.current
    let f = DateFormatter()
    f.dateFormat = "HH:mm"
    let day = cal.isDate(at, inSameDayAs: now) ? "today"
        : cal.isDate(at, inSameDayAs: now.addingTimeInterval(86400)) ? "tomorrow"
        : { let d = DateFormatter(); d.dateFormat = "EEE"; return d.string(from: at) }()
    let left = at.timeIntervalSince(now)
    return "\(day) \(f.string(from: at))" + (left > 0 ? " (in \(ageText(left)))" : "")
}

/// Tomorrow at the given hour, local time.
func tomorrowAt(_ hour: Int, _ now: Date) -> Date {
    let cal = Calendar.current
    let t = cal.date(byAdding: .day, value: 1, to: now) ?? now
    return cal.date(bySettingHour: hour, minute: 0, second: 0, of: t) ?? t
}

/// A moment as a person writes it down: "Sun 6 Dec 04:31". The tooltip behind
/// every relative age says this, so "11h" can be checked against the clock.
func absoluteTime(_ at: Date) -> String {
    let f = DateFormatter()
    f.dateFormat = "EEE d MMM HH:mm"
    return f.string(from: at)
}

/// The moment an age counted back from `now` points at.
func absoluteTime(age: TimeInterval, now: Date) -> String { absoluteTime(now.addingTimeInterval(-age)) }

struct Dot: View {
    var color: Color
    var size: CGFloat = 7
    var body: some View { Circle().fill(color).frame(width: size, height: size) }
}

struct Icon: View {
    var name: String
    var color: Color = P.fg2
    var size: CGFloat = 11
    var body: some View {
        Image(systemName: name).font(.system(size: size * F.k)).foregroundStyle(color).frame(width: size * F.k + 4)
    }
}

struct SectionLabel: View {
    var text: String
    var body: some View { Text(text.uppercased()).font(F.label).tracking(0.8).foregroundStyle(P.fg3) }
}

/// The age of a reading. Grey while fresh; amber with "as of" once past twice
/// its cadence, the old value staying on screen. Hovering it gives the clock
/// time: in the popover on the footer line (pass `help`, and `rest`, the line
/// to fall back to when the pointer leaves), in a window as a tooltip.
struct AgeText: View {
    var age: TimeInterval?
    var cadence: TimeInterval? = nil
    var note: String? = nil
    /// Amber only when the row's own verdict is stale or dead, so the age
    /// never contradicts the row's dot.
    var warn = true
    /// The moment the age was counted from; the clock time is worked back from it.
    var now: Date? = nil
    /// What the moment is, for the tooltip: "Last productive cycle".
    var tip: String? = nil
    var help: HoverHelp? = nil
    var rest = ""
    var body: some View {
        let stale = (cadence.map { c in (age ?? 0) > 2 * c } ?? false)
        let label = Text((note.map { "\($0) " } ?? "") + (stale ? "as of " : "") + ageText(age))
            .font(F.mono).foregroundStyle(stale && warn ? P.amber : P.fg3).fixedSize()
        if let age {
            let when = absoluteTime(age: age, now: now ?? Date())
            let phrase = (tip ?? note).map { "\($0.prefix(1).uppercased())\($0.dropFirst()) \(when)" } ?? when
            label.hint(phrase, help, rest: rest)
        } else {
            label
        }
    }
}

/// The app's two speeds and one curve, the same as the page's `--fast` and `--slow`:
/// fast for a hover, a press or a value changing in place, slow for a row opening.
/// Nil under Reduce Motion, so the change is instant.
enum Motion {
    static var reduced: Bool { NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }
    static var fast: Animation? { reduced ? nil : .timingCurve(0.2, 0, 0, 1, duration: 0.13) }
    static var slow: Animation? { reduced ? nil : .timingCurve(0.2, 0, 0, 1, duration: 0.26) }
}

/// A plain button that answers the pointer: a soft shade under it on hover, dimmer while pressed.
/// The shade reaches past the label by `pad` and never moves the layout.
struct LitButton: ButtonStyle {
    var pad: CGFloat = 4
    var radius: CGFloat = 5
    func makeBody(configuration: Configuration) -> some View { Lit(configuration: configuration, pad: pad, radius: radius) }

    private struct Lit: View {
        var configuration: Configuration
        var pad: CGFloat
        var radius: CGFloat
        @Environment(\.isEnabled) private var enabled
        @State private var hover = false
        var body: some View {
            configuration.label
                .contentShape(Rectangle())
                .overlay(RoundedRectangle(cornerRadius: radius).fill(P.card2).opacity(hover && enabled ? 0.7 : 0).padding(-pad).allowsHitTesting(false))
                .opacity(configuration.isPressed ? 0.65 : 1)
                .animation(Motion.fast, value: hover)
                .animation(Motion.fast, value: configuration.isPressed)
                .onHover { hover = $0 }
        }
    }
}

/// How much of something, as a thin bar. It grows from the left when it first shows.
struct ShareBar: View {
    var share: Double
    var color: Color
    @State private var shown = Motion.reduced
    var body: some View {
        GeometryReader { g in
            Capsule().fill(P.hair)
            Capsule().fill(color).frame(width: max(4, g.size.width * min(1, max(0, share)) * (shown ? 1 : 0)))
        }
        .frame(height: 5)
        .onAppear { withAnimation(Motion.slow) { shown = true } }
        .accessibilityHidden(true)
    }
}

/// A row-shaped button whose whole area is the target and lights on hover.
struct HoverRow<Content: View>: View {
    var action: () -> Void
    @ViewBuilder var content: Content
    @State private var hover = false
    var body: some View {
        Button(action: action) { content.contentShape(Rectangle()) }
            .buttonStyle(.plain)
            .background(P.card2.opacity(hover ? 1 : 0))
            .animation(Motion.fast, value: hover)
            .onHover { hover = $0 }
    }
}

/// A one-line footer that names what the pointer is over, because tooltips
/// do not show in a non-activating accessory panel.
final class HoverHelp: ObservableObject {
    @Published var text: String = ""
}

extension View {
    /// The phrase for what the pointer is over: the footer line when a
    /// `HoverHelp` is given (the popover, where tooltips never show), a tooltip
    /// otherwise. `rest` is what the line falls back to on leaving, for an
    /// element inside a row that has a phrase of its own.
    @ViewBuilder func hint(_ text: String, _ help: HoverHelp?, rest: String = "") -> some View {
        if let help {
            self.onHover { help.text = $0 ? text : rest }
        } else {
            self.help(text)
        }
    }
}

/// A small spinner for a wait of a few seconds on one part. Still under Reduce Motion.
struct Spinner: View {
    var size: CGFloat = 10
    @Environment(\.accessibilityReduceMotion) private var reduce
    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / 30, paused: reduce)) { t in
            let turn = reduce ? 0 : t.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 0.9) / 0.9 * 360
            Circle().trim(from: 0, to: 0.72)
                .stroke(P.fg2, style: StrokeStyle(lineWidth: 1.6, lineCap: .round))
                .rotationEffect(.degrees(turn))
                .frame(width: size, height: size)
        }
        .accessibilityHidden(true)
    }
}

/// A spinner and the verb for what is happening: "Checking outcomes".
struct Busy: View {
    var text: String
    var color: Color = P.fg2
    var body: some View {
        HStack(spacing: 5) {
            Spinner()
            Text(text).font(F.meta).foregroundStyle(color).lineLimit(1)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(text)
    }
}

/// A grey bar standing where text will land; breathes slowly, still under Reduce Motion.
struct SkeletonBar: View {
    var width: CGFloat? = nil
    var height: CGFloat = 9
    @Environment(\.accessibilityReduceMotion) private var reduce
    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / 15, paused: reduce)) { t in
            let phase = reduce ? 0.5 : 0.5 + 0.5 * sin(t.date.timeIntervalSinceReferenceDate * 2.4)
            RoundedRectangle(cornerRadius: min(height / 2, 8)).fill(P.fg3.opacity(0.18 + 0.14 * phase))
                .frame(width: width, height: height)
        }
        .frame(width: width, height: height)
        .accessibilityHidden(true)
    }
}

struct CopyButton: View {
    var value: String
    /// What gets copied, in a phrase: "Copy the command".
    var what = "Copy"
    var help: HoverHelp? = nil
    @State private var copied = false
    var body: some View {
        Button {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(value, forType: .string)
            copied = true
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) { copied = false }
        } label: {
            Label(copied ? "copied" : "copy", systemImage: copied ? "checkmark" : "doc.on.doc").font(F.meta)
        }
        .buttonStyle(.plain).foregroundStyle(P.blue)
        .hint(what, help)
    }
}

extension View {
    /// Shows nothing for the first `seconds`, so a wait that ends sooner never flashes.
    func afterDelay(_ seconds: Double) -> some View { modifier(AfterDelay(seconds: seconds)) }
}

/// The headless probe sets the scale to 0 so a picture can show a wait that a person would see after the delay.
enum WaitDelay { static var scale = 1.0 }

private struct AfterDelay: ViewModifier {
    var seconds: Double
    @State private var shown = false
    func body(content: Content) -> some View {
        content.opacity(shown ? 1 : 0)
            .task { try? await Task.sleep(nanoseconds: UInt64(seconds * WaitDelay.scale * 1_000_000_000)); shown = true }
    }
}
