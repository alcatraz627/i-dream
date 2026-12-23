import AppKit
import Darwin
import WidgetKit

/// The app's side of its desktop widgets: hands them something to show, asks
/// macOS to redraw them when that changed, hears their buttons, and keeps them
/// alive across an update.
///
/// A widget's own program is run by macOS and outlives an update of the app.
/// macOS then finds that its version is not the one on disk, throws every
/// drawing away and leaves the widget blank. `start` ends an outdated one, and
/// macOS starts the new one by itself.
///
/// A widget draws itself again about every quarter of an hour. The app asks for
/// more only when the headline changes, held here to one in half a minute and
/// forty a day, so no caller can overspend what macOS allows.
@MainActor
public final class WidgetHost {
    public static let gap: TimeInterval = 30, perDay = 40

    private let file: URL
    private var last: Data?, headline: String?
    private var drawnAt = Date.distantPast, waiting: DispatchWorkItem?
    private var heard: [NSObjectProtocol] = [], gone: NSObjectProtocol?

    /// `folder` is the app's own folder under Application Support.
    public init(folder: String) {
        file = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("\(folder)/widget/state.json")
    }
    deinit { heard.forEach { DistributedNotificationCenter.default().removeObserver($0) } }

    /// Call once, when the app has started.
    public func start() {
        // Drawn once more as the app leaves, so a widget can say it is not running.
        gone = NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: .main) { _ in
            WidgetCenter.shared.reloadAllTimelines()
        }
        let queue = DispatchQueue.global(qos: .utility)
        queue.async { [weak self] in
            guard Self.endOutdated() else { return }
            // Asked for once the old ones have gone, or macOS would ask one of them.
            queue.asyncAfter(deadline: .now() + 1.5) {
                LSRegisterURL(Bundle.main.bundleURL as CFURL, true)
                DispatchQueue.main.async { MainActor.assumeIsolated { self?.redraw() } }
            }
        }
    }

    /// What the widgets show from their next redraw on. `headline` is the one
    /// word or line a person would act on; when it changes they redraw at once.
    /// The file is written only when something in it changed.
    public func publish<State: Encodable>(_ state: State, headline: String) {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        guard let data = try? encoder.encode(state), data != last else { return }
        do {
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try data.write(to: file, options: .atomic)
        } catch { return }
        let changed = self.headline != headline
        (last, self.headline) = (data, headline)
        if changed { redraw() }
    }

    /// Run `act` when a widget's button with this name is pressed. Anything on
    /// the Mac can send the same word, so an action has to be harmless: never
    /// one that quits, deletes, unmounts or sends something.
    public func on(_ name: String, _ act: @escaping @MainActor () -> Void) {
        let word = Notification.Name("\(Bundle.main.bundleIdentifier ?? "").widget.\(name)")
        heard.append(DistributedNotificationCenter.default().addObserver(forName: word, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { act() }
        })
    }

    /// The kinds of widget a person has on the desktop or in Notification
    /// Centre, so an app does no work for one nobody added. `done` is not called
    /// when macOS cannot say, so what was known before still holds.
    public static func placed(_ done: @escaping @Sendable (Set<String>) -> Void) {
        WidgetCenter.shared.getCurrentConfigurations { found in
            if let known = kinds(found, \.kind) { done(known) }
        }
    }
    nonisolated static func kinds<Info>(_ found: Result<[Info], Error>, _ kind: (Info) -> String) -> Set<String>? {
        (try? found.get()).map { Set($0.map(kind)) }
    }

    /// Draw every widget of this app again, as soon as the budget allows.
    public func redraw() {
        let since = Date().timeIntervalSince(drawnAt)
        if since < Self.gap {
            guard waiting == nil else { return }
            let later = DispatchWorkItem { [weak self] in self?.waiting = nil; self?.redraw() }
            waiting = later
            DispatchQueue.main.asyncAfter(deadline: .now() + Self.gap - since, execute: later)
            return
        }
        guard Self.spend() else { return }
        drawnAt = Date()
        WidgetCenter.shared.reloadAllTimelines()
    }

    /// Counts today's redraws where a restart cannot forget them.
    private static func spend() -> Bool {
        let d = UserDefaults.standard, day = Int(Date().timeIntervalSince1970 / 86_400)
        let used = d.integer(forKey: "widget.day") == day ? d.integer(forKey: "widget.redraws") : 0
        guard used < perDay else { return false }
        d.set(day, forKey: "widget.day")
        d.set(used + 1, forKey: "widget.redraws")
        return true
    }

    /// Ends the running widget programs of this app that started before the file
    /// they were started from was last replaced. True when there was one.
    nonisolated private static func endOutdated(in app: Bundle = .main) -> Bool {
        guard let folder = app.builtInPlugInsURL,
              let inside = try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil) else { return false }
        let made = Dictionary(inside.filter { $0.pathExtension == "appex" }.compactMap { url -> (String, Date)? in
            guard let run = Bundle(url: url)?.executableURL,
                  let date = (try? FileManager.default.attributesOfItem(atPath: run.path))?[.modificationDate] as? Date else { return nil }
            return (run.path, date)
        }, uniquingKeysWith: { a, _ in a })
        guard !made.isEmpty else { return false }
        var pids = [pid_t](repeating: 0, count: Int(proc_listpids(UInt32(PROC_UID_ONLY), getuid(), nil, 0)) / MemoryLayout<pid_t>.size + 32)
        let bytes = proc_listpids(UInt32(PROC_UID_ONLY), getuid(), &pids, Int32(pids.count * MemoryLayout<pid_t>.size))
        var ended = false
        // Each is ended as soon as it is known, before its number can go to another program.
        for pid in pids.prefix(max(0, Int(bytes)) / MemoryLayout<pid_t>.size) where isOutdated(pid, made) {
            kill(pid, SIGTERM)
            ended = true
        }
        return ended
    }

    /// `made` has the date of each program file, by its path.
    nonisolated static func isOutdated(_ pid: pid_t, _ made: [String: Date]) -> Bool {
        var path = [CChar](repeating: 0, count: Int(MAXPATHLEN) * 4)
        guard pid > 1, proc_pidpath(pid, &path, UInt32(path.count)) > 0, let date = made[String(cString: path)], let began = started(pid) else { return false }
        return began < date
    }

    /// When a program was started, to the microsecond.
    nonisolated static func started(_ pid: pid_t) -> Date? {
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.size)
        guard proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size else { return nil }
        return Date(timeIntervalSince1970: TimeInterval(info.pbi_start_tvsec) + TimeInterval(info.pbi_start_tvusec) / 1e6)
    }
}
