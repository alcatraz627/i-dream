import Foundation

/// Runs one command and waits for it, never past a limit.
///
/// Output of any length is read as it comes. A command that ignores being asked
/// to stop is made to, and one that leaves something running behind it still
/// counts as finished. Do not call it on the main thread for anything slow.
public enum KitCommand {
    public struct Answer: Sendable {
        public var started = true, timedOut = false
        public var status: Int32 = -1
        public var out = Data(), err = Data()
        /// Why it could not start.
        public var problem = ""
        /// It ran to its end and reported success.
        public var ok: Bool { started && !timedOut && status == 0 }
        public var text: String { String(decoding: out, as: UTF8.self) }
        public var complaint: String { String(decoding: err, as: UTF8.self) }
    }

    public static func run(_ exe: String, _ args: [String], limit: TimeInterval, environment: [String: String]? = nil,
                           in folder: String? = nil, input: Data? = nil) -> Answer {
        var a = Answer()
        let p = Process(), pipes = [Pipe(), Pipe()], source = Pipe(), ended = DispatchSemaphore(value: 0)
        p.executableURL = URL(fileURLWithPath: exe)
        p.arguments = args
        if let environment { p.environment = environment }
        if let folder { p.currentDirectoryURL = URL(fileURLWithPath: folder) }
        p.standardOutput = pipes[0]
        p.standardError = pipes[1]
        p.standardInput = input == nil ? FileHandle.nullDevice : source
        p.terminationHandler = { _ in ended.signal() }
        do { try p.run() } catch { a.started = false; a.problem = error.localizedDescription; return a }

        // Everything is read and written here, a piece at a time, so one that never
        // stops talking still meets the limit. The clock is the one nobody can set.
        let fds = pipes.map { $0.fileHandleForReading.fileDescriptor }, feed = source.fileHandleForWriting.fileDescriptor
        for fd in fds + [feed] { _ = fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK) }
        // A command that ends before reading it all must not take the app with it.
        _ = fcntl(feed, F_SETNOSIGPIPE, 1)
        var given = input.map { [UInt8]($0) } ?? [], sent = 0, feeding = input != nil
        func stopFeeding() { if feeding { feeding = false; given = []; try? source.fileHandleForWriting.close() } }
        func now() -> TimeInterval { ProcessInfo.processInfo.systemUptime }
        var open = [true, true], gone = false, buffer = [UInt8](repeating: 0, count: 65_536)
        let deadline = now() + limit
        var until = deadline
        // One that has closed its output may still be reading.
        while open.contains(true) || feeding {
            let left = until - now()
            if left <= 0 { break }
            var waits = fds.indices.filter { open[$0] }.map { pollfd(fd: fds[$0], events: Int16(POLLIN), revents: 0) }
            if feeding { waits.append(pollfd(fd: feed, events: Int16(POLLOUT), revents: 0)) }
            poll(&waits, nfds_t(waits.count), Int32(min(left * 1000 + 1, 100)))
            for w in waits where w.revents != 0 {
                if feeding, w.fd == feed {
                    let n = given[sent...].withUnsafeBytes { write(feed, $0.baseAddress, min($0.count, 65_536)) }
                    if n > 0 { sent += n }
                    if sent == given.count || (n < 0 && errno != EAGAIN && errno != EINTR) { stopFeeding() }
                } else if let i = fds.firstIndex(of: w.fd) {
                    let n = read(w.fd, &buffer, buffer.count)
                    if n > 0 { if i == 0 { a.out.append(buffer, count: n) } else { a.err.append(buffer, count: n) } }
                    else if n == 0 || (errno != EAGAIN && errno != EINTR) { open[i] = false }
                }
            }
            // Something it started can hold its output open for good, so once it has
            // ended the rest gets a moment only.
            if !gone, ended.wait(timeout: .now()) == .success { gone = true; stopFeeding(); until = min(deadline, now() + 0.5) }
        }
        stopFeeding()
        if !gone { gone = ended.wait(timeout: .now() + max(0, deadline - now())) == .success }
        if gone { a.status = p.terminationStatus; return a }
        a.timedOut = true
        p.terminate()
        // Only while it is still ours: the number of one that has ended can be given
        // to another program.
        if ended.wait(timeout: .now() + 0.5) == .timedOut, p.isRunning {
            kill(p.processIdentifier, SIGKILL)
            _ = ended.wait(timeout: .now() + 0.5)
        }
        return a
    }
}
