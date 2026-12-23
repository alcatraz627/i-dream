import AppKit

/// Keeps one copy of an app running. Opening it again shows the copy already
/// there instead of adding a second icon.
///
/// Call `claim` before the app builds anything, and quit when it says no. Call
/// `whenAsked` once the app can show itself. A run that only prints or draws
/// something (`--self-test`, `--snapshot`) calls neither.
public enum SingleInstance {
    /// Held until the app ends, however it ends.
    private nonisolated(unsafe) static var held: Int32 = -1

    /// True when this is the only copy. False when another is running, which has
    /// then been asked to show itself.
    ///
    /// `folder` is the app's own folder in Application Support. The lock is named for
    /// `id`, so a dev copy that shares the folder still runs beside the real app. When
    /// it cannot be opened at all the app runs, because two copies beat none.
    public static func claim(in folder: URL, id: String = bundleID) -> Bool {
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        switch lock(folder.appendingPathComponent(id + ".lock").path) {
        case .mine(let fd): held = fd; return true
        case .unreadable: return true
        case .taken:
            DistributedNotificationCenter.default().postNotificationName(notice(id), object: nil, userInfo: nil, deliverImmediately: true)
            return false
        }
    }

    /// Runs `show` each time a second copy was opened.
    public static func whenAsked(id: String = bundleID, show: @escaping @MainActor () -> Void) {
        DistributedNotificationCenter.default().addObserver(forName: notice(id), object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { show() }
        }
    }

    public static var bundleID: String { Bundle.main.bundleIdentifier ?? ProcessInfo.processInfo.processName }

    static func notice(_ id: String) -> Notification.Name { .init(id + ".show") }

    /// What the end of the app does, for the tests.
    static func release() { if held >= 0 { close(held); held = -1 } }

    enum Lock { case mine(Int32), taken, unreadable }

    static func lock(_ path: String) -> Lock {
        // Closed in whatever the app starts: a helper that outlived the app would
        // otherwise hold the lock, and the app could not be opened again.
        let fd = open(path, O_CREAT | O_RDWR | O_CLOEXEC, 0o600)
        guard fd >= 0 else { return .unreadable }
        if flock(fd, LOCK_EX | LOCK_NB) == 0 { return .mine(fd) }
        let busy = errno == EWOULDBLOCK
        close(fd)
        return busy ? .taken : .unreadable
    }
}
