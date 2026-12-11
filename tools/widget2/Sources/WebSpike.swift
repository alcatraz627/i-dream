import AppKit
import WebKit

/// The WebKit spike: proves the shipped bundle can carry the HTML dashboard
/// before any pane is built on it.
///
///   i-dream-bar --web-spike <out-dir>
///
/// Runs every check in an offscreen, borderless window that never activates
/// the app, writes PASS, FAIL, INFO and UNCONFIRMED lines to
/// `<out>/spike.log` and a snapshot PNG beside it. Exit status is the number
/// of FAIL lines. SPEC.md §5(a) step 1.
@MainActor
enum WebSpike {
    static func run(out: URL) -> Int32 {
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        _ = NSApplication.shared
        NSApp.setActivationPolicy(.accessory)

        var lines: [String] = []
        func check(_ ok: Bool, _ name: String, _ detail: String = "") {
            lines.append("\(ok ? "PASS" : "FAIL") \(name)\(detail.isEmpty ? "" : ": \(detail)")")
        }
        func info(_ s: String) { lines.append("INFO \(s)") }

        guard let res = Bundle.main.resourceURL?.appendingPathComponent("web/spike"),
              FileManager.default.fileExists(atPath: res.appendingPathComponent("index.html").path) else {
            check(false, "bundle ships web/spike", "run from build/i-dream-bar.app/Contents/MacOS")
            return finish(lines, out)
        }
        info("bundle web root \(res.path)")
        let shipsTest = FileManager.default.fileExists(atPath: res.deletingLastPathComponent().appendingPathComponent("test").path)
        check(!shipsTest, "bundle leaves out web/test")

        let meta = Data(#"{"spike":true,"readAt":"2026-12-11T20:00:00Z"}"#.utf8)
        var dash: WebDashboard? = WebDashboard(root: res, offscreen: true, size: NSSize(width: 900, height: 600))
        dash!.sections = ["meta": (meta, 1), "slow": (Data(#"{"slow":true}"#.utf8), 1)]
        dash!.slowData = ["slow": 1.5]
        dash!.failNextData = true
        var pid: pid_t?

        // Top-level code has no autorelease pool of its own; NSApp.run drains one per event.
        // Each phase gets a pool so what WebKit autoreleases is freed, as it is in the app.
        autoreleasepool {
        // 1. Load, forced 500 on the first data fetch, Retry cover.
        let t0 = Date()
        dash!.show()
        let failed = waitUntil(10) { dash!.coverShowsRetry }
        check(failed && dash!.coverText.contains("did not load"), "forced 500 on first data fetch shows the Retry cover",
              "cover '\(dash!.coverText)', events \(dash!.events)")
        let first = js(dash!.web, "return window.__spike || null") as? [String: Any]
        check((first?["firstFetchStatus"] as? Int) == 500, "page saw the 500", "status \(first?["firstFetchStatus"] ?? "none")")

        // 2. Retry through the cover's own button, then everything a good load proves.
        dash!.retryButton?.performClick(nil)
        let ready = waitUntil(10) { dash!.readyCount >= 1 }
        info("ready after retry \(Int(Date().timeIntervalSince(t0) * 1000)) ms from first show (includes the failed load)")
        check(ready && dash!.coverHidden, "Retry succeeds: page reports ready and the cover is gone", "events \(dash!.events)")
        _ = waitUntil(3) { (js(dash!.web, "return !!(window.__spike && window.__spike.done)") as? Bool) == true }
        let s = js(dash!.web, "return window.__spike || null") as? [String: Any] ?? [:]
        if let errs = s["errors"] as? [String], !errs.isEmpty { info("page errors \(errs)") }

        check((s["module"] as? String) == "module-graph-ok", "module script loads and imports ./dep.js under the CSP",
              "module=\(s["module"] ?? "none")")
        let inline = js(dash!.web, "return window.__inlineRan === true") as? Bool
        check(inline == false, "CSP header is enforced: the inline script did not run",
              "violations \(s["cspViolations"] ?? [])")
        let fontOK = (s["fontCheck"] as? Bool) == true && (s["fontLoaded"] as? Bool) == true
        check(fontOK, "document.fonts.check(\"12px 'IBM Plex Mono'\") after fonts.ready, and the bundled face is loaded",
              "check=\(s["fontCheck"] ?? "nil") faces=\(s["fontFaces"] ?? [])")
        check((s["meta"] as? String) == String(data: meta, encoding: .utf8), "fetch data/meta.json?seq=1 returns the bytes",
              "got \(s["meta"] ?? "nil")")
        let manifest = s["manifest"] as? [String: Any]
        let versions = manifest?["versions"] as? [String: Any]
        check((versions?["meta"] as? Int) == 1, "postMessage manifest resolves with a reply", "reply \(manifest ?? [:])")
        check(((s["unknown"] as? [String: Any])?["error"] as? String) == "refused", "bridge refuses an unknown action")
        check((s["mainPageFrameRan"] as? Bool) == false, "an iframe in the page cannot load under the CSP",
              "violations \(s["cspViolations"] ?? [])")

        // 3. Content process pid, read through a private key (probe only).
        pid = contentPid(dash!.web)
        if let pid { info("content process pid \(pid)") }
        check(pid.map { kill($0, 0) == 0 } ?? false, "content-process pid attributed and alive while open")

        // 4. Snapshot offscreen.
        snapshot(dash!, out: out, lines: &lines)

        // 5. Sub-frame refusal, on the frame-host fixture.
        dash!.cspOverride["/frame-host.html"] = WebDashboard.csp + "; frame-src 'self'"
        dash!.allowSubframes = ["/sub.html"]
        dash!.web?.load(URLRequest(url: URL(string: "idream://app/frame-host.html")!))
        _ = waitUntil(5) { (js(dash!.web, "return window.__subReply || null") as? [String: Any]) != nil }
        let sub = js(dash!.web, "return window.__subReply || null") as? [String: Any]
        check((sub?["error"] as? String) == "refused" && dash!.events.contains("refused: subframe"),
              "a message from a sub-frame is refused", "reply \(sub ?? [:])")
        dash!.allowSubframes = []

        // 6. Close during an in-flight fetch.
        dash!.web?.load(URLRequest(url: URL(string: "idream://app/index.html")!))
        _ = waitUntil(5) { dash!.readyCount >= 2 }
        _ = js(dash!.web, "fetch('data/slow.json?seq=1').then(r => r.text()).then(t => window.__slow = t); return true")
        let inFlight = waitUntil(3) { dash!.liveTasks.count >= 1 }
        check(inFlight, "a slow data fetch is in flight before close", "live tasks \(dash!.liveTasks.count)")
        dash!.window?.close()
        }
        _ = waitUntil(2.5) { false }   // past the slow answer's 1.5 s delay, plus the spec's 1 s spin
        check(dash!.liveTasks.isEmpty && dash!.skippedAfterStop >= 1,
              "close during in-flight fetch: no callback after stop",
              "live \(dash!.liveTasks.count), skipped after stop \(dash!.skippedAfterStop), stopped by close \(dash!.stoppedByClose), by WebKit \(dash!.stoppedByWebKit), WebKit stop calls \(dash!.stopCalls)")
        if let w = dash!.weakWeb {
            info("diag web retain \(CFGetRetainCount(w)) superview \(w.superview.map { "\(type(of: $0))" } ?? "nil") "
                 + "window \(w.window == nil ? "nil" : "set") firstResponder \(dash!.window?.firstResponder.map { "\(type(of: $0))" } ?? "nil") "
                 + "contentView \(dash!.window?.contentView == nil ? "nil" : "set")")
        }
        if let h = dash!.weakHost { info("diag host retain \(CFGetRetainCount(h)) superview \(h.superview.map { "\(type(of: $0))" } ?? "nil")") }
        check(dash!.weakWeb == nil && dash!.weakHost == nil, "web view and host deallocated after close (weak refs nil)",
              "web \(dash!.weakWeb == nil ? "nil" : "alive"), host \(dash!.weakHost == nil ? "nil" : "alive")")
        if let pid {
            let gone = waitUntil(10) { kill(pid, 0) != 0 }
            check(gone, "content process \(pid) gone within 10 s of close")
        }

        // 7. Reopen once: a new pid or the same one is reported, not assumed.
        autoreleasepool {
            dash!.show()
            _ = waitUntil(10) { dash!.readyCount >= 3 }
            let pid2 = contentPid(dash!.web)
            info("reopen: ready=\(dash!.readyCount >= 3) content pid \(pid2.map(String.init) ?? "unknown")"
                 + (pid2 == pid ? " (reused)" : " (new)"))
            dash!.window?.close()
        }
        _ = waitUntil(1) { false }
        dash = nil
        return finish(lines, out)
    }

    // MARK: Helpers

    private static func finish(_ lines: [String], _ out: URL) -> Int32 {
        let fails = lines.filter { $0.hasPrefix("FAIL") }.count
        let text = lines.joined(separator: "\n") + "\n\(fails == 0 ? "all passed" : "\(fails) failed")\n"
        try? text.write(to: out.appendingPathComponent("spike.log"), atomically: true, encoding: .utf8)
        print(text, terminator: "")
        return Int32(fails)
    }

    /// Spins the run loop until the condition holds or the time is up.
    private static func waitUntil(_ seconds: TimeInterval, _ cond: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(seconds)
        while Date() < end {
            if cond() { return true }
            autoreleasepool { _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.05)) }
        }
        return cond()
    }

    /// Runs a function body in the page and waits for its value.
    private static func js(_ web: WKWebView?, _ body: String) -> Any? {
        guard let web else { return nil }
        var done = false
        var value: Any?
        web.callAsyncJavaScript(body, arguments: [:], in: nil, in: .page) { result in
            if case .success(let v) = result { value = v }
            done = true
        }
        _ = waitUntil(5) { done }
        return value
    }

    private static func contentPid(_ web: WKWebView?) -> pid_t? {
        guard let web, web.responds(to: NSSelectorFromString("_webProcessIdentifier")) else { return nil }
        let n = (web.value(forKey: "_webProcessIdentifier") as? NSNumber)?.int32Value ?? 0
        return n > 0 ? n : nil
    }

    /// takeSnapshot in the offscreen window, read back pixel by pixel: the frame is full when
    /// its size matches the view and both corner markers are drawn.
    private static func snapshot(_ dash: WebDashboard, out: URL, lines: inout [String]) {
        guard let web = dash.web else { lines.append("FAIL takeSnapshot: no web view"); return }
        var image: NSImage?
        var err: Error?
        var done = false
        web.takeSnapshot(with: nil) { i, e in image = i; err = e; done = true }
        _ = waitUntil(10) { done }
        let file = out.appendingPathComponent("native-spike-offscreen.png")
        guard let img = image, let tiff = img.tiffRepresentation, let rep = NSBitmapImageRep(data: tiff),
              let png = rep.representation(using: .png, properties: [:]) else {
            lines.append("FAIL takeSnapshot returns an image offscreen: \(err.map { "\($0)" } ?? "no image")")
            return
        }
        try? png.write(to: file)
        let b = web.bounds.size
        let sx = Double(rep.pixelsWide) / b.width, sy = Double(rep.pixelsHigh) / b.height
        func magenta(_ x: Int, _ y: Int) -> Bool {
            // The snapshot comes back in calibrated RGB, which has no sRGB conversion; read it as is.
            guard let c = rep.colorAt(x: x, y: y), c.type == .componentBased, c.numberOfComponents >= 3 else { return false }
            return c.redComponent > 0.85 && c.greenComponent < 0.2 && c.blueComponent > 0.5
        }
        let tl = magenta(Int(4 * sx), Int(4 * sy))
        let br = magenta(rep.pixelsWide - Int(4 * sx), rep.pixelsHigh - Int(4 * sy))
        let full = abs(sx - sy) < 0.01 && sx >= 1 && tl && br
        lines.append("\(full ? "PASS" : "FAIL") takeSnapshot returns a full frame offscreen: "
                     + "\(rep.pixelsWide)x\(rep.pixelsHigh) px for \(Int(b.width))x\(Int(b.height)) pt, "
                     + "corner markers tl=\(tl) br=\(br), saved \(file.path)")
    }
}
