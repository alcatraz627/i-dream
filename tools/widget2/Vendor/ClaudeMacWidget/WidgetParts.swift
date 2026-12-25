import AppIntents
import AppKit
import SwiftUI
import WidgetKit

// The parts every desktop widget here is made of. Compiled into widgets only,
// together with AppCost.swift from the kit; the app's own side is WidgetHost.
//
// macOS greys a desktop widget while another window is in use, so nothing here
// says something by colour alone: a state always has its word.

/// What a widget reads. Its sandbox gives it a private "home", so paths start
/// from the real one, and reach only the folders its entitlements name.
enum WidgetFiles {
    static let support = AppCost.folder.deletingLastPathComponent().deletingLastPathComponent()

    /// What the app last published with `WidgetHost`, and when. Name the app's
    /// bundle id where the state is only true while the app runs: without the
    /// app, or before this run of it has said anything, there is then no state,
    /// and never an old one shown as if it held.
    static func state<T: Decodable>(_ app: String, as type: T.Type = T.self, while bundle: String? = nil) -> (value: T, at: Date)? {
        let file = support.appendingPathComponent("\(app)/widget/state.json")
        guard let data = try? Data(contentsOf: file), let value = try? JSONDecoder().decode(T.self, from: data),
              let at = (try? FileManager.default.attributesOfItem(atPath: file.path))?[.modificationDate] as? Date else { return nil }
        if let bundle, !NSRunningApplication.runningApplications(withBundleIdentifier: bundle).contains(where: { started($0.processIdentifier) <= at }) { return nil }
        return (value, at)
    }

    /// When a program was started, asked in the one way that a sandbox allows and
    /// that also knows a program nobody opened from the Finder.
    private static func started(_ pid: pid_t) -> Date {
        var info = kinfo_proc(), size = MemoryLayout<kinfo_proc>.stride, name = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid]
        guard sysctl(&name, 4, &info, &size, nil, 0) == 0, size > 0 else { return .distantFuture }
        let at = info.kp_proc.p_un.__p_starttime
        return Date(timeIntervalSince1970: Double(at.tv_sec) + Double(at.tv_usec) / 1e6)
    }

    /// What the app and its widgets cost, or nil without sys-monitor.
    static func cost(of bundle: String) -> AppCost? { AppCost.Sheet.read(freshFor: 1200)?[bundle] }
}

/// A button's way to the app: a word with nothing attached, heard by
/// `WidgetHost.on`. Any program on the Mac can say the same word, so a button
/// may only do what any program could do anyway without asking macOS.
enum WidgetWord {
    static func send(_ word: String, to app: String) async {
        DistributedNotificationCenter.default().postNotificationName(
            .init("\(app).widget.\(word)"), object: nil, userInfo: nil, deliverImmediately: true)
        // Time for the app to act and write before macOS draws the widget again.
        try? await Task.sleep(nanoseconds: 1_200_000_000)
    }
}

/// A small button that runs one of the widget's intents.
struct WidgetButton<I: AppIntent>: View {
    let intent: I, symbol: String, says: String
    var title: String?

    var body: some View {
        Button(intent: intent) {
            HStack(spacing: 4) {
                Image(systemName: symbol).font(.system(size: 10, weight: .semibold))
                if let title { Text(title).font(.system(size: 10.5, weight: .medium)).lineLimit(1) }
            }
            .padding(.horizontal, 7).frame(minWidth: 22, minHeight: 20)
            .background(Capsule().fill(Color.primary.opacity(0.09)))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(says)
    }
}

/// Whose widget this is, said the same way in every app: the app's icon in the
/// top right corner, a wash of its colour behind it, and its name in the last
/// line where there is one. Grey desktops keep the icon's shape and the name.
struct WidgetBrand {
    let name: String
    let tint: Color
    /// The app's own touch: a drawing in the corner behind the icon, `room` in
    /// size, from what its Settings banner shows. The kit fades it out. Where the
    /// widget's own figures have the same shapes, keep it to the top 38 points.
    var flair: ((inout GraphicsContext, CGSize) -> Void)?

    static let room = CGSize(width: 150, height: 96), mark: CGFloat = 20

    /// The app's icon, put beside the widget by build.sh.
    static let icon: NSImage? = Bundle.main.url(forResource: "Brand", withExtension: "png").flatMap { NSImage(contentsOf: $0) }
}

private struct BrandKey: EnvironmentKey { static let defaultValue: String? = nil }
extension EnvironmentValues {
    /// The app's name inside a widget that has the mark in its corner.
    var widgetBrand: String? { get { self[BrandKey.self] } set { self[BrandKey.self] = newValue } }
}

extension View {
    /// Marks a widget as this app's and gives it its ground. Every widget ends with this one
    /// in place of `containerBackground`.
    func widget(of brand: WidgetBrand) -> some View { widget(of: brand) { Rectangle().fill(.fill.tertiary); WidgetWash(brand: brand) } }

    /// The same for a widget whose whole ground is its own drawing.
    func widget<G: View>(of brand: WidgetBrand, @ViewBuilder on ground: () -> G) -> some View {
        let ground = ZStack { ground() }
        return frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .overlay(alignment: .topTrailing) { WidgetMark(name: brand.name, tint: brand.tint) }
            .environment(\.widgetBrand, brand.name)
            .containerBackground(for: .widget) { ground }
            #if WIDGET_PREVIEW
            .background(ground.padding(-16))   // a picture leaves the container's own ground out
            #endif
    }
}

private struct WidgetMark: View {
    let name: String, tint: Color
    var body: some View {
        if let icon = WidgetBrand.icon {
            picture(icon).frame(width: WidgetBrand.mark, height: WidgetBrand.mark).shadow(color: tint.opacity(0.55), radius: 5)
                .offset(x: 3, y: -3).accessibilityLabel(name)
        }
    }
    @ViewBuilder private func picture(_ icon: NSImage) -> some View {
        let image = Image(nsImage: icon).resizable()
        if #available(macOS 15, *) { image.widgetAccentedRenderingMode(.fullColor) } else { image }
    }
}

struct WidgetWash: View {
    let brand: WidgetBrand
    var body: some View {
        ZStack(alignment: .topTrailing) {
            RadialGradient(colors: [brand.tint.opacity(0.26), .clear], center: .topTrailing, startRadius: 0, endRadius: 190)
            if let flair = brand.flair {
                Canvas { c, size in flair(&c, size) }
                    .frame(width: WidgetBrand.room.width, height: WidgetBrand.room.height)
                    .mask(RadialGradient(colors: [.black, .clear], center: .topTrailing, startRadius: 20, endRadius: 100))
                    .opacity(0.5)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
        .accessibilityHidden(true)
    }
}

/// The first line: the state in a word, and the time it was true, so an old
/// widget says so itself.
struct WidgetHead: View {
    let word: String
    let color: Color
    let at: Date?
    @Environment(\.widgetBrand) private var brand

    var body: some View {
        HStack(spacing: 5) {
            Circle().fill(color).frame(width: 8, height: 8)
            // Smaller before cut, and two lines before either: a device's name is the point of some.
            ViewThatFits(in: .horizontal) {
                Text(word).font(.system(size: 13, weight: .semibold)).lineLimit(1)
                Text(word).font(.system(size: 11, weight: .semibold)).lineLimit(1)
                Text(word).font(.system(size: 11, weight: .semibold)).lineLimit(2).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 2)
            if let at {
                Text(at, style: .time).font(.system(size: 10)).foregroundStyle(.secondary).monospacedDigit().fixedSize()
            }
        }
        .padding(.trailing, brand == nil ? 0 : WidgetBrand.mark + 2)
    }
}

/// The last line: whose widget it is, and what that app costs the Mac with its
/// widget counted in. The cost is absent when nobody measured it, and the name
/// where there is no room for both.
struct WidgetFoot: View {
    let cost: AppCost?
    @Environment(\.widgetBrand) private var brand

    var body: some View {
        ViewThatFits(in: .horizontal) {
            line(named: true)
            line(named: false)
        }
        .font(.system(size: 9.5))
        .foregroundStyle(.secondary)
    }

    private func line(named: Bool) -> some View {
        HStack(spacing: 4) {
            if named, let brand { Text(brand).fontWeight(.medium).fixedSize() }
            Spacer(minLength: named ? 6 : 0)
            if let c = cost {
                HStack(spacing: 4) {
                    Image(systemName: c.isHeavy ? "exclamationmark.triangle.fill" : "gauge.with.dots.needle.0percent")
                        .foregroundStyle(c.isHeavy ? Color.orange : Color.secondary)
                    Text("\(AppCost.percent(c.day)) CPU").monospacedDigit().fixedSize()
                    if c.mem > 0 { Text("\(c.mem) MB").monospacedDigit().fixedSize() }
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("This app used \(AppCost.percent(c.day)) of one core over the past day and \(c.mem) megabytes")
            }
        }
    }
}

/// Part of a widget that opens its own place. A small widget has one target
/// for all of it, so there this is only its content.
struct WidgetLink<Content: View>: View {
    let to: URL
    @ViewBuilder let content: Content

    var body: some View {
        #if WIDGET_PREVIEW
        content   // a link cannot be drawn to a picture
        #else
        Link(destination: to) { content }
        #endif
    }
}

/// A named amount, its row filled by its share of the largest.
struct WidgetRow: View {
    let name: String
    let value: String
    let share: Double
    var tint = Color.accentColor
    var symbol: String?

    var body: some View {
        HStack(spacing: 4) {
            if let symbol { Image(systemName: symbol).font(.system(size: 10, weight: .semibold)).foregroundStyle(tint).frame(width: 14) }
            Text(name).lineLimit(1)
            Spacer(minLength: 2)
            Text(value).foregroundStyle(.secondary).monospacedDigit().fixedSize()
        }
        .font(.system(size: 11, weight: .medium))
        .padding(.horizontal, 6).padding(.vertical, 2.5)
        .background(alignment: .leading) {
            GeometryReader { g in
                RoundedRectangle(cornerRadius: 4).fill(tint.opacity(0.22))
                    .frame(width: g.size.width * min(max(share, 0), 1))
            }
        }
    }
}

/// Draws widgets to image files. macOS shows a widget only once a person has
/// added it, so this is how one is looked at while it is being made.
@MainActor
enum WidgetShots {
    static let sizes: [(name: String, family: WidgetFamily, box: CGSize)] = [
        ("small", .systemSmall, CGSize(width: 170, height: 170)),
        ("medium", .systemMedium, CGSize(width: 364, height: 170)),
        ("large", .systemLarge, CGSize(width: 364, height: 382)),
    ]

    static func draw(_ name: String, _ families: [WidgetFamily], to folder: String, @ViewBuilder _ view: (WidgetFamily) -> some View) {
        for s in sizes where families.contains(s.family) {
            for dark in [true, false] {
                let r = ImageRenderer(content: view(s.family)
                    .padding(16).frame(width: s.box.width, height: s.box.height)
                    .background(dark ? Color(white: 0.16) : Color(white: 0.95))
                    .environment(\.colorScheme, dark ? .dark : .light))
                r.scale = 2
                guard let image = r.cgImage,
                      let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) else { continue }
                let file = "\(folder)/widget-\(name)-\(s.name)-\(dark ? "dark" : "light").png"
                try? png.write(to: URL(fileURLWithPath: file))
                print(file)
            }
        }
    }
}
