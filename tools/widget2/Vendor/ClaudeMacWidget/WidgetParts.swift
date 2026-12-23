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

/// The first line: the state in a word, and the time it was true, so an old
/// widget says so itself.
struct WidgetHead: View {
    let word: String
    let color: Color
    let at: Date?

    var body: some View {
        HStack(spacing: 5) {
            Circle().fill(color).frame(width: 8, height: 8)
            Text(word).font(.system(size: 13, weight: .semibold)).lineLimit(1).minimumScaleFactor(0.75)
            Spacer(minLength: 2)
            if let at {
                Text(at, style: .time).font(.system(size: 10)).foregroundStyle(.secondary).monospacedDigit().fixedSize()
            }
        }
    }
}

/// The last line: what the app costs the Mac, its widget counted in. Absent
/// when nobody measured it.
struct WidgetFoot: View {
    let cost: AppCost?
    /// Set where the widget shows its own app's name nowhere else.
    var name: String?

    var body: some View {
        if let c = cost {
            HStack(spacing: 4) {
                if let name { Text(name).fontWeight(.medium).lineLimit(1) }
                Spacer(minLength: 0)
                Image(systemName: c.isHeavy ? "exclamationmark.triangle.fill" : "gauge.with.dots.needle.0percent")
                    .foregroundStyle(c.isHeavy ? Color.orange : Color.secondary)
                Text("\(AppCost.percent(c.day)) CPU").monospacedDigit().fixedSize()
                if c.mem > 0 { Text("\(c.mem) MB").monospacedDigit().fixedSize() }
            }
            .font(.system(size: 9.5))
            .foregroundStyle(.secondary)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("This app used \(AppCost.percent(c.day)) of one core over the past day and \(c.mem) megabytes")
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
