import AppKit
import WebKit

/// The dashboard window whose content is an HTML page shipped inside the app.
///
/// One window and at most one web view. The page is served from the bundle's
/// `web/` folder through the `idream://app/` scheme, under a fixed content
/// security policy, and talks to Swift through a reply-capable message bridge
/// that only the main frame may use. A native cover sits over the page until it
/// says `ready`, and turns into "did not load, Retry" on a failed load or a
/// crashed page. Closing the window releases the web view, its content process
/// and every pending scheme task. Design: the i-dream round SPEC.md §2.1.
@MainActor
final class WebDashboard: NSObject, NSWindowDelegate, WKNavigationDelegate, WKUIDelegate,
    WKScriptMessageHandlerWithReply, WKURLSchemeHandler {

    static let scheme = "idream"
    static let csp = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; "
        + "img-src 'self' data:; font-src 'self'; connect-src 'self'"

    /// The folder whose files are served at `idream://app/`.
    let root: URL
    /// An offscreen window is never shown on a screen and never activates the app.
    let offscreen: Bool
    let size: NSSize

    private(set) var window: NSWindow?
    private(set) var web: WKWebView?
    private var host: NSView?
    private var cover: Cover?

    /// Data sections the page may fetch at `data/<name>.json?seq=N`.
    var sections: [String: (bytes: Data, seq: Int)] = [:]

    // Probe hooks. Each is off by default and changes nothing in a normal run.
    /// Answer the next data request with a 500.
    var failNextData = false
    /// Hold a data section's answer back this many seconds.
    var slowData: [String: TimeInterval] = [:]
    /// A different CSP for one route (the frame-host fixture).
    var cspOverride: [String: String] = [:]
    /// Sub-frame loads to let through navigation (the frame-host fixture).
    var allowSubframes: Set<String> = []

    /// What happened, for the probe.
    private(set) var events: [String] = []
    private(set) var readyCount = 0
    private(set) var liveTasks: [ObjectIdentifier: WKURLSchemeTask] = [:]
    private(set) var stoppedByWebKit = 0
    private(set) var stoppedByClose = 0
    /// Every stop WebKit sent, including for tasks a close had already stopped.
    private(set) var stopCalls = 0
    /// Answers that were ready after their task had stopped, and so were not sent.
    private(set) var skippedAfterStop = 0
    weak var weakWeb: WKWebView?
    weak var weakHost: NSView?

    init(root: URL, offscreen: Bool = false, size: NSSize = NSSize(width: 1240, height: 820)) {
        self.root = root.standardizedFileURL
        self.offscreen = offscreen
        self.size = size
        super.init()
    }

    var coverShowsRetry: Bool { cover.map { !$0.isHidden && !$0.retry.isHidden } ?? false }
    var coverHidden: Bool { cover?.isHidden ?? true }
    var coverText: String { cover?.label.stringValue ?? "" }
    var retryButton: NSButton? { cover?.retry }

    // MARK: Window

    func show() {
        if window == nil { makeWindow() }
        if web == nil { makeWeb() }
        if offscreen { return }
        DockPresence.windowOpened()
        window?.makeKeyAndOrderFront(nil)
    }

    private func makeWindow() {
        let rect = NSRect(origin: .zero, size: size)
        let w: NSWindow
        if offscreen {
            // Borderless and far off every screen: it can never become key or take focus.
            w = NSWindow(contentRect: rect, styleMask: [.borderless], backing: .buffered, defer: false)
            w.setFrameOrigin(NSPoint(x: -20000, y: -20000))
            w.ignoresMouseEvents = true
        } else {
            w = NSWindow(contentRect: rect, styleMask: [.titled, .closable, .resizable, .miniaturizable],
                         backing: .buffered, defer: false)
            w.title = "i-dream"
            w.center()
            DockPresence.decorate(w)
        }
        w.isReleasedWhenClosed = false
        w.delegate = self
        window = w
    }

    private func makeWeb() {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.setURLSchemeHandler(self, forURLScheme: Self.scheme)
        config.userContentController.addScriptMessageHandler(self, contentWorld: .page, name: "idream")
        config.preferences.isElementFullscreenEnabled = false

        let rect = NSRect(origin: .zero, size: size)
        let box = NSView(frame: rect)
        box.autoresizingMask = [.width, .height]
        let wv = WKWebView(frame: rect, configuration: config)
        wv.autoresizingMask = [.width, .height]
        wv.allowsMagnification = false
        wv.navigationDelegate = self
        wv.uiDelegate = self
        let c = Cover(frame: rect)
        c.retry.target = self
        c.retry.action = #selector(retryLoad)
        c.loading()
        box.addSubview(wv)
        box.addSubview(c)
        window?.contentView = box

        web = wv
        host = box
        cover = c
        weakWeb = wv
        weakHost = box
        note("open")
        wv.load(URLRequest(url: URL(string: "\(Self.scheme)://app/index.html")!))
    }

    @objc func retryLoad() {
        note("retry")
        cover?.loading()
        web?.load(URLRequest(url: URL(string: "\(Self.scheme)://app/index.html")!))
    }

    func windowWillClose(_ n: Notification) { teardown() }

    /// Releases the page and everything it holds; the window itself is kept for the next open.
    private func teardown() {
        stoppedByClose += liveTasks.count
        // WebKit sends no stop for a pending task when the web view goes away (seen in the spike),
        // so a close stops them here, and a late answer is never sent.
        liveTasks.removeAll()
        if let wv = web {
            wv.stopLoading()
            wv.configuration.userContentController.removeScriptMessageHandler(forName: "idream", contentWorld: .page)
            wv.navigationDelegate = nil
            wv.uiDelegate = nil
            wv.removeFromSuperview()
        }
        window?.contentView = nil
        web = nil
        host = nil
        cover = nil
        note("closed")
        if !offscreen { DockPresence.windowClosed() }
    }

    private func note(_ s: String) { events.append(s) }

    private func showFailed(_ why: String) {
        note("failed: \(why)")
        cover?.failed()
    }

    // MARK: Navigation

    func webView(_ wv: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
        let url = action.request.url
        let ours = url?.scheme == Self.scheme && url?.host == "app"
        let main = action.targetFrame?.isMainFrame ?? false
        if ours && (main || allowSubframes.contains(url?.path ?? "")) {
            decisionHandler(.allow)
        } else {
            // Cancelled and never opened: outside links go through the openURL action.
            note("navigation cancelled: \(url?.absoluteString ?? "nil") main=\(main)")
            decisionHandler(.cancel)
        }
    }

    func webView(_ wv: WKWebView, createWebViewWith _: WKWebViewConfiguration, for _: WKNavigationAction,
                 windowFeatures _: WKWindowFeatures) -> WKWebView? { nil }

    func webView(_ wv: WKWebView, didFail _: WKNavigation!, withError error: Error) {
        showFailed("didFail \((error as NSError).code)")
    }

    func webView(_ wv: WKWebView, didFailProvisionalNavigation _: WKNavigation!, withError error: Error) {
        showFailed("didFailProvisional \((error as NSError).code)")
    }

    func webViewWebContentProcessDidTerminate(_ wv: WKWebView) { showFailed("content process ended") }

    // MARK: Bridge

    func userContentController(_ ucc: WKUserContentController, didReceive message: WKScriptMessage,
                               replyHandler: @escaping @MainActor (Any?, String?) -> Void) {
        let origin = message.frameInfo.securityOrigin
        guard message.webView === web else { return refuse("not the current web view", replyHandler) }
        guard message.frameInfo.isMainFrame else { return refuse("subframe", replyHandler) }
        guard origin.protocol == Self.scheme, origin.host == "app" else {
            return refuse("origin \(origin.protocol)://\(origin.host)", replyHandler)
        }
        let body = message.body as? [String: Any] ?? [:]
        let action = body["action"] as? String ?? ""
        switch action {
        case "manifest":
            replyHandler(["versions": sections.mapValues { $0.seq }, "snapshot": NSNull(), "dive": NSNull()], nil)
        case "ready":
            readyCount += 1
            note("ready")
            cover?.isHidden = true
            if let wv = web { window?.makeFirstResponder(wv) }
            replyHandler(["ok": true], nil)
        case "loadFailed":
            let status = (body["args"] as? [String: Any])?["status"] as? Int ?? 0
            showFailed("data \(status)")
            replyHandler(["ok": true], nil)
        default:
            refuse("unknown action \(action)", replyHandler)
        }
    }

    private func refuse(_ why: String, _ reply: @MainActor (Any?, String?) -> Void) {
        note("refused: \(why)")
        reply(["error": "refused"], nil)
    }

    // MARK: Scheme

    func webView(_ wv: WKWebView, start task: WKURLSchemeTask) {
        liveTasks[ObjectIdentifier(task)] = task
        guard let url = task.request.url, url.host == "app" else {
            return respond(task, 404, "text/plain", Data("not found".utf8))
        }
        let path = url.path
        if path.hasPrefix("/data/") { return serveData(task, url) }

        let rel = String(path.dropFirst())
        let file = root.appendingPathComponent(rel).standardizedFileURL
        guard !rel.isEmpty, file.path.hasPrefix(root.path + "/"),
              let bytes = try? Data(contentsOf: file) else {
            return respond(task, 404, "text/plain", Data("not found".utf8))
        }
        var headers: [String: String] = [:]
        if file.pathExtension == "html" { headers["Content-Security-Policy"] = cspOverride[path] ?? Self.csp }
        respond(task, 200, Self.contentType(file.pathExtension), bytes, headers)
    }

    func webView(_ wv: WKWebView, stop task: WKURLSchemeTask) {
        stopCalls += 1
        if liveTasks.removeValue(forKey: ObjectIdentifier(task)) != nil { stoppedByWebKit += 1 }
    }

    private func serveData(_ task: WKURLSchemeTask, _ url: URL) {
        let name = url.deletingPathExtension().lastPathComponent
        let seq = URLComponents(url: url, resolvingAgainstBaseURL: false)?
            .queryItems?.first { $0.name == "seq" }?.value.flatMap(Int.init)
        if failNextData {
            failNextData = false
            return respond(task, 500, "text/plain", Data("forced failure".utf8))
        }
        guard let s = sections[name], seq == s.seq else {
            return respond(task, 404, "text/plain", Data("stale or unknown section".utf8))
        }
        if let delay = slowData[name] {
            DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
                MainActor.assumeIsolated { self?.respond(task, 200, "application/json", s.bytes) }
            }
            return
        }
        respond(task, 200, "application/json", s.bytes)
    }

    /// Sends one complete answer, unless WebKit or a close has stopped the task:
    /// a callback after stop raises inside WebKit.
    private func respond(_ task: WKURLSchemeTask, _ status: Int, _ type: String, _ body: Data,
                         _ extra: [String: String] = [:]) {
        guard liveTasks.removeValue(forKey: ObjectIdentifier(task)) != nil, let url = task.request.url else {
            skippedAfterStop += 1
            return
        }
        var headers = extra
        headers["Content-Type"] = type
        headers["Content-Length"] = String(body.count)
        headers["Cache-Control"] = "no-store"
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers)!
        task.didReceive(response)
        task.didReceive(body)
        task.didFinish()
    }

    static func contentType(_ ext: String) -> String {
        switch ext {
        case "html": return "text/html; charset=utf-8"
        case "js": return "text/javascript; charset=utf-8"
        case "css": return "text/css; charset=utf-8"
        case "json": return "application/json"
        case "woff2": return "font/woff2"
        case "png": return "image/png"
        case "svg": return "image/svg+xml"
        default: return "application/octet-stream"
        }
    }

    // MARK: Cover

    /// The native layer over the page: a loading line, or the failure line with Retry.
    final class Cover: NSView {
        let label = NSTextField(labelWithString: "")
        let retry = NSButton(title: "Retry", target: nil, action: nil)

        override init(frame: NSRect) {
            super.init(frame: frame)
            wantsLayer = true
            layer?.backgroundColor = NSColor.windowBackgroundColor.cgColor
            autoresizingMask = [.width, .height]
            label.textColor = .secondaryLabelColor
            label.alignment = .center
            let stack = NSStackView(views: [label, retry])
            stack.orientation = .vertical
            stack.spacing = 12
            stack.translatesAutoresizingMaskIntoConstraints = false
            addSubview(stack)
            NSLayoutConstraint.activate([
                stack.centerXAnchor.constraint(equalTo: centerXAnchor),
                stack.centerYAnchor.constraint(equalTo: centerYAnchor),
            ])
        }

        required init?(coder: NSCoder) { nil }

        func loading() {
            isHidden = false
            label.stringValue = "Loading the dashboard"
            retry.isHidden = true
        }

        func failed() {
            isHidden = false
            label.stringValue = "The dashboard view did not load."
            retry.isHidden = false
        }
    }
}
