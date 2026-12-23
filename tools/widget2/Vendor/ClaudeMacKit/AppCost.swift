import Foundation

/// What one app costs the Mac: its share of a processor core and its memory,
/// with its desktop widget and helpers counted in.
///
/// sys-monitor measures it once a minute, for every app in the owner's own
/// Applications folder, and leaves it in one small file. An app reads its own
/// line from there and shows it. Without sys-monitor there is no file, and the
/// app falls back to what it can measure about itself.
///
/// Compiled into apps and into their widgets, so it uses Foundation alone.
public struct AppCost: Codable, Equatable, Sendable, Identifiable {
    /// One hour of use. `c` and `w` are seconds of CPU, for everything and for
    /// the widget alone; `s` is how many seconds the app was there to be read.
    public struct Hour: Codable, Equatable, Sendable {
        public var h: Int, c: Double, w: Double, s: Double
        public init(h: Int, c: Double, w: Double, s: Double) { (self.h, self.c, self.w, self.s) = (h, c, w, s) }
    }
    public var id: String, name: String
    /// Share of one core over the last minute, and memory now in megabytes.
    public var cpu: Double, mem: Int
    /// The last day, oldest first. An hour when the app did not run is missing.
    public var hours: [Hour]

    public init(id: String, name: String, cpu: Double, mem: Int, hours: [Hour]) {
        (self.id, self.name, self.cpu, self.mem, self.hours) = (id, name, cpu, mem, hours)
    }

    /// Share of one core over the past day, while it was running.
    public var day: Double { share(\.c) }
    /// The widget's part of that.
    public var widget: Double { share(\.w) }
    private func share(_ part: KeyPath<Hour, Double>) -> Double {
        let there = hours.reduce(0) { $0 + $1.s }
        return there > 0 ? hours.reduce(0) { $0 + $1[keyPath: part] } / there : 0
    }

    /// More than a small app should average over a day: 3% of a core. Not said
    /// before an hour of running, when one look at its window decides the figure.
    public var isHeavy: Bool { day >= 0.03 && hours.reduce(0) { $0 + $1.s } >= 3600 }

    /// Each of the last 24 hours as a share of a core, nil where it did not run.
    public func bars(now: Date = Date()) -> [Double?] {
        let last = Int(now.timeIntervalSince1970) / 3600
        let known = Dictionary(hours.map { ($0.h, $0) }, uniquingKeysWith: { a, _ in a })
        return (last - 23...last).map { h in known[h].flatMap { $0.s > 0 ? $0.c / $0.s : nil } }
    }

    /// "0.3%", with a second digit only below a tenth of a percent.
    public static func percent(_ share: Double) -> String {
        let p = share * 100
        return p > 0 && p < 0.095 ? (p < 0.005 ? "<0.01%" : String(format: "%.2f%%", p)) : p < 9.95 ? String(format: "%.1f%%", p) : String(format: "%.0f%%", p.rounded())
    }

    // MARK: The shared file

    public struct Sheet: Codable, Equatable, Sendable {
        /// When it was written, in seconds since 1970.
        public var at: Int
        public var apps: [AppCost]
        public init(at: Int, apps: [AppCost]) { (self.at, self.apps) = (at, apps) }

        /// The file as it stands, or nil when sys-monitor is not there or has
        /// stopped writing. An old figure is never handed out as a new one.
        public static func read(from folder: URL = AppCost.folder, now: Date = Date(), freshFor: TimeInterval = 240) -> Sheet? {
            guard let data = try? Data(contentsOf: folder.appendingPathComponent("cost.json")),
                  let sheet = try? JSONDecoder().decode(Sheet.self, from: data),
                  abs(now.timeIntervalSince1970 - Double(sheet.at)) < freshFor else { return nil }
            return sheet
        }
        public subscript(id: String) -> AppCost? { apps.first { $0.id == id } }
    }

    /// Inside a widget's sandbox "home" is a private folder, so the real one
    /// comes from the user record.
    public static var folder: URL {
        let home = getpwuid(getuid()).map { String(cString: $0.pointee.pw_dir) } ?? NSHomeDirectory()
        return URL(fileURLWithPath: home).appendingPathComponent("Library/Application Support/sys-monitor/shared", isDirectory: true)
    }
}
