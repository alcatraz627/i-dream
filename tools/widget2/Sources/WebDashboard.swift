import AppKit
import Combine
import SwiftUI
import WebKit

/// The dashboard window. It shows the HTML dashboard for the panes the page
/// draws, and today's native view for every other pane, one at a time.
///
/// The page is served from the bundle's `web/` folder through the
/// `idream://app/` scheme, under a fixed content security policy, and talks
/// to Swift through a reply-capable message bridge that only the main frame
/// may use, through an allow-list of actions. A native cover sits over the
/// page until it says `ready`, and turns into "did not load, Retry" on a
/// failed load or a crashed page. Closing the window releases the web view,
/// its content process, the native view and every pending scheme task; the
/// owner's place on the page survives in memory. Design: SPEC.md §2.1-2.4.
@MainActor
final class WebDashboard: NSObject, NSWindowDelegate, WKNavigationDelegate, WKUIDelegate,
    WKScriptMessageHandlerWithReply, WKURLSchemeHandler {

    static let scheme = "idream"
    static let csp = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; "
        + "img-src 'self' data:; font-src 'self'; connect-src 'self'"

    /// The folder whose files are served at `idream://app/`.
    let root: URL
    let model: AppModel?
    /// An offscreen window is never shown on a screen and never activates the app.
    let offscreen: Bool
    let size: NSSize

    private(set) var window: NSWindow?
    private(set) var web: WKWebView?
    private var container: NSView?
    private var webBox: NSView?
    private var cover: Cover?
    private var nativeView: NSView?
    private(set) var doc: WindowDoc?
    private(set) var showingNative = false
    private(set) var ready = false
    private var manifestSent = false
    /// Files the bundle ships, by path under `web/`, with their content type.
    private var routes: [String: String] = [:]
    /// The owner's place on the page, as the page last posted it. In memory only.
    private(set) var snapshot: Any?
    private var pending: [Dive] = []
    private var paneSub: AnyCancellable?
    private var routing = false
    /// The pane the page last said it shows.
    private(set) var lastPane = "flow"

    /// Called on every open, and after the window has closed.
    var onShow: (() -> Void)?
    var onClose: (() -> Void)?

    // Side effects. The probe swaps each for a recorder.
    var openURL: (URL) -> Void = { NSWorkspace.shared.open($0) }
    var copyText: (String) -> Void = { s in
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(s, forType: .string)
    }
    /// The Dock switch: joins the Dock and app switcher while a window is open.
    var setDock: (Bool) -> Void = { on in MainActor.assumeIsolated { DockPresence.showsInSwitcher = on } }
    /// Forget my last look: what counts as new starts again from now.
    var forgetLook: ((AppModel) -> Void) = { m in
        m.defaults.removeObject(forKey: AppModel.lookKey)
        m.refresh()
    }
    private var appearanceWatch: NSKeyValueObservation?

    // Probe hooks. Each is off by default and changes nothing in a normal run.
    /// Answer the next data request with a 500.
    var failNextData = false
    /// Hold a data section's answer back this many seconds.
    var slowData: [String: TimeInterval] = [:]
    /// A different CSP for one route (the frame-host fixture).
    var cspOverride: [String: String] = [:]
    /// Sub-frame loads to let through navigation (the frame-host fixture).
    var allowSubframes: Set<String> = []
    /// Serves `/test/*` from this folder of the source tree. Never set in the app.
    var testRoot: URL?
    /// Sections served beside the record's, for probe fixtures.
    var extraSections: [String: (bytes: Data, seq: Int)] = [:]
    /// Where the pattern map's cached layouts live; the probe points it at its own folder.
    var layoutDir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("i-dream-bar/layout")
    /// How many layout files to keep, newest first.
    static let layoutsKept = 8

    /// What happened, for the probe.
    private(set) var events: [String] = []
    private(set) var readyCount = 0
    private(set) var liveTasks: [ObjectIdentifier: WKURLSchemeTask] = [:]
    private(set) var stoppedByWebKit = 0
    private(set) var stoppedByClose = 0
    private(set) var stopCalls = 0
    private(set) var skippedAfterStop = 0
    private(set) var diveReplies: [[String: Any]] = []
    /// How many times the raw index went to the page.
    private(set) var indexServed = 0
    private(set) var openMs: Int?
    private(set) var pageTimes: [String: Double] = [:]
    private var showAt: Date?
    weak var weakWeb: WKWebView?
    weak var weakHost: NSView?
    weak var weakNative: NSView?

    init(model: AppModel?, root: URL, offscreen: Bool = false, size: NSSize = NSSize(width: 1240, height: 820)) {
        self.model = model
        self.root = root.standardizedFileURL
        self.offscreen = offscreen
        self.size = size
        super.init()
        loadRoutes()
    }

    private func loadRoutes() {
        guard let data = try? Data(contentsOf: root.appendingPathComponent("manifest.json")),
              let o = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let r = o["routes"] as? [String: String] else { return }
        routes = r
    }

    var coverShowsRetry: Bool { cover.map { !$0.isHidden && !$0.retry.isHidden } ?? false }
    var coverHidden: Bool { cover?.isHidden ?? true }
    var coverText: String { cover?.label.stringValue ?? "" }
    var retryButton: NSButton? { cover?.retry }
    var nativeHost: NSView? { nativeView }

    // MARK: Window

    /// Opens the window where the owner left it: no dive (the Dock's reopen).
    func show() {
        if window == nil { makeWindow() }
        if web == nil { makeWeb() }
        onShow?()
        if offscreen { return }
        DockPresence.windowOpened()
        window?.makeKeyAndOrderFront(nil)
    }

    /// Opens the window on a pane the page draws, with the dive's scope applied.
    /// `viaBack` is a return through Back: the page's own Back stack is already right.
    func open(_ d: Dive, viaBack: Bool = false) {
        routing = true
        model?.pane = d.pane
        routing = false
        // Coming forward from a native pane: the page's Back must step out to it first.
        let fromNative = showingNative && !viaBack
        showWebContent()
        if web != nil, ready { send(d, fromNative: fromNative) } else { pending.append(d) }
        show()
    }

    /// Opens the window on today's native view, which the model has already pointed.
    func openNative() {
        show()
        showNativeContent()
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
            w = NSWindow(contentRect: rect, styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                         backing: .buffered, defer: false)
            w.title = "i-dream"
            w.titlebarAppearsTransparent = true
            // The native panes keep their translucent backdrop until they are ported.
            w.isOpaque = false
            w.backgroundColor = .clear
            DockPresence.decorate(w)
            w.contentMinSize = NSSize(width: 1000, height: 600)
            w.center()
            w.setFrameAutosaveName("i-dream-dashboard")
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

        let rect = window?.contentView?.bounds ?? NSRect(origin: .zero, size: size)
        let box = NSView(frame: rect)
        box.autoresizingMask = [.width, .height]
        let page = NSView(frame: rect)
        page.autoresizingMask = [.width, .height]
        let wv = WKWebView(frame: rect, configuration: config)
        wv.autoresizingMask = [.width, .height]
        wv.allowsMagnification = false
        wv.navigationDelegate = self
        wv.uiDelegate = self
        let c = Cover(frame: rect)
        c.retry.target = self
        c.retry.action = #selector(retryLoad)
        c.loading()
        page.addSubview(wv)
        page.addSubview(c)
        box.addSubview(page)
        window?.contentView = box

        web = wv
        container = box
        webBox = page
        cover = c
        weakWeb = wv
        weakHost = box
        ready = false
        manifestSent = false
        showingNative = false
        showAt = Date()
        if let model {
            // The page searches the index's own bytes; they are kept only while it is open.
            model.keepIndexBytes = true
            let d = WindowDoc(model: model)
            d.onChange = { [weak self] changed in self?.push(changed) }
            d.start()
            doc = d
            paneSub = model.$pane.dropFirst().sink { [weak self] p in
                MainActor.assumeIsolated {
                    // A native sidebar click on a pane the page draws hands the window back to the page.
                    guard let self, !self.routing, self.showingNative, WebPanes.ported.contains(p) else { return }
                    let viaBack = model.restoring
                    DispatchQueue.main.async { MainActor.assumeIsolated { self.open(Dive(pane: p), viaBack: viaBack) } }
                }
            }
        }
        // While Appearance follows the system, a system change recolours the page and the window.
        appearanceWatch = NSApp.observe(\.effectiveAppearance, options: [.new]) { [weak self] _, _ in
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.appearanceChanged() } }
        }
        applyWindowAppearance()
        note("open")
        wv.load(URLRequest(url: URL(string: "\(Self.scheme)://app/index.html")!))
    }

    /// The scheme the page's palette is drawn in, as the window's own appearance, so its title bar and controls match.
    var windowScheme: String { window?.appearance?.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? "dark" : "light" }

    private func applyWindowAppearance() {
        let dark = NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        window?.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
    }

    private func appearanceChanged() {
        guard web != nil else { return }
        applyWindowAppearance()
        note("appearance \(windowScheme)")
        refreshDoc()
    }

    private func showNativeContent() {
        guard let container, let model else { return }
        if nativeView == nil {
            let h = NSHostingView(rootView: DashboardView(model: model))
            h.sizingOptions = [.minSize]
            h.frame = container.bounds
            h.autoresizingMask = [.width, .height]
            container.addSubview(h)
            nativeView = h
            weakNative = h
        }
        webBox?.isHidden = true
        showingNative = true
        note("content: native \(model.pane.rawValue)")
        window?.makeFirstResponder(nativeView)
    }

    private func showWebContent() {
        guard showingNative || nativeView != nil else { return }
        nativeView?.removeFromSuperview()
        nativeView = nil
        webBox?.isHidden = false
        showingNative = false
        note("content: web")
        if let web, ready { window?.makeFirstResponder(web) }
    }

    @objc func retryLoad() {
        note("retry")
        cover?.loading()
        ready = false
        manifestSent = false
        showAt = Date()
        web?.load(URLRequest(url: URL(string: "\(Self.scheme)://app/index.html")!))
    }

    /// Closes after the page has handed over its final snapshot, or after 150 ms.
    func requestClose() {
        note("close requested")
        guard let web, ready else { closeWindow(); return }
        var done = false
        let finish = { [weak self] in
            guard !done else { return }
            done = true
            self?.note("closing")
            self?.closeWindow()
        }
        web.callAsyncJavaScript("return app.snapshot()", arguments: [:], in: nil, in: .page) { [weak self] r in
            if case .success(let v) = r, !(v is NSNull) { self?.snapshot = v }
            finish()
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { finish() }
    }

    /// A shown window closes the AppKit way. The probe's offscreen window is never
    /// ordered in, and AppKit announces the close of such a window only once, so it
    /// runs the same close handler directly.
    func closeWindow() {
        guard let w = window else { return }
        if offscreen {
            windowWillClose(Notification(name: NSWindow.willCloseNotification, object: w))
        } else {
            w.close()
        }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        guard web != nil, ready else { return true }
        requestClose()
        return false
    }

    func windowWillClose(_ n: Notification) {
        teardown()
        model?.markLooked()
        onClose?()
        if !offscreen { DockPresence.windowClosed() }
    }

    /// Releases the page, the native view and everything they hold; the window
    /// itself is kept for the next open.
    private func teardown() {
        stoppedByClose += liveTasks.count
        // WebKit sends no stop for a pending task when the web view goes away (seen in
        // the spike), so a close stops them here, and a late answer is never sent.
        liveTasks.removeAll()
        if let wv = web {
            wv.stopLoading()
            wv.configuration.userContentController.removeScriptMessageHandler(forName: "idream", contentWorld: .page)
            wv.navigationDelegate = nil
            wv.uiDelegate = nil
            wv.removeFromSuperview()
        }
        nativeView?.removeFromSuperview()
        window?.contentView = nil
        doc?.stop()
        doc = nil
        paneSub = nil
        appearanceWatch = nil
        model?.keepIndexBytes = false
        web = nil
        container = nil
        webBox = nil
        cover = nil
        nativeView = nil
        ready = false
        manifestSent = false
        showingNative = false
        pending = []
        note("closed")
    }

    private func note(_ s: String) {
        events.append(s)
        if events.count > 400 { events.removeFirst(100) }
    }

    private func showFailed(_ why: String) {
        note("failed: \(why)")
        ready = false
        cover?.failed()
    }

    // MARK: Page calls

    /// A menu command, by name, for the page: `pane:flow`, `back`, `search`, `zoomIn`.
    func command(_ name: String) {
        web?.callAsyncJavaScript("app.command(n)", arguments: ["n": name], in: nil, in: .page) { _ in }
    }

    private func send(_ d: Dive, fromNative: Bool = false) {
        var dict = WindowDoc.diveDict(d)
        if fromNative { dict["fromNative"] = true }
        web?.callAsyncJavaScript("return await app.dive(d)", arguments: ["d": dict], in: nil, in: .page) { [weak self] r in
            if case .success(let v) = r, let o = v as? [String: Any] {
                self?.diveReplies.append(o)
            } else {
                self?.diveReplies.append(["error": "\(r)"])
            }
        }
    }

    private func push(_ changed: [String: Int]) {
        guard manifestSent, let web else { return }
        web.callAsyncJavaScript("app.changed(v)", arguments: ["v": changed], in: nil, in: .page) { _ in }
    }

    /// Rebuilds the sections now and tells the page, for changes the model does not publish.
    func refreshDoc() {
        guard let doc else { return }
        let changed = doc.rebuild()
        if !changed.isEmpty { push(changed) }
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
        let args = body["args"]
        let a = args as? [String: Any] ?? [:]
        let ok: [String: Any] = ["ok": true]

        switch action {
        case "manifest":
            manifestSent = true
            let dive: Any = pending.isEmpty ? NSNull() : WindowDoc.diveDict(pending.removeFirst())
            // Any later dive waits for the page to be ready, then goes in order.
            replyHandler(["versions": doc?.versions.merging(extraSections.mapValues(\.seq)) { x, _ in x } ?? extraSections.mapValues(\.seq),
                          "snapshot": snapshot ?? NSNull(), "dive": dive], nil)
        case "ready":
            readyCount += 1
            ready = true
            if let at = showAt { openMs = Int(Date().timeIntervalSince(at) * 1000) }
            pageTimes = ["t0": a["t0"] as? Double ?? -1, "firstData": a["firstData"] as? Double ?? -1]
            note("ready in \(openMs ?? -1) ms")
            cover?.isHidden = true
            if let wv = web, !showingNative { window?.makeFirstResponder(wv) }
            replyHandler(ok, nil)
            let queued = pending
            pending = []
            queued.forEach { send($0) }
        case "loadFailed":
            showFailed("data \(a["status"] as? Int ?? 0)")
            replyHandler(ok, nil)
        case "nav.pane":
            guard let p = a["pane"] as? String, let pane = Pane(rawValue: p) else { return refuse("nav.pane \(a)", replyHandler) }
            lastPane = p
            // The model follows the page, so a step to a native pane records the right place for Back.
            if WebPanes.ported.contains(pane), model?.pane != pane {
                routing = true
                model?.pane = pane
                routing = false
            }
            replyHandler(ok, nil)
        case "nav.state":
            guard let s = args, JSONSerialization.isValidJSONObject(s),
                  let bytes = try? JSONSerialization.data(withJSONObject: s), bytes.count <= 64 * 1024 else {
                return refuse("nav.state too large or not JSON", replyHandler)
            }
            snapshot = s
            replyHandler(ok, nil)
        case "nav.native":
            guard let d = WindowDoc.dive(from: args), !WebPanes.ported.contains(d.pane), let model else {
                return refuse("nav.native \(a)", replyHandler)
            }
            note("native dive \(d.pane.rawValue)")
            model.open(d)
            replyHandler(ok, nil)
        case "nav.backOut":
            guard let model else { return refuse("nav.backOut", replyHandler) }
            model.goBack()
            if !WebPanes.ported.contains(model.pane) { showNativeContent() }
            replyHandler(ok, nil)
        case "index.want":
            // Search wants the index: read it if it is old or its bytes were let go at the last close.
            guard let model else { return refuse("index.want", replyHandler) }
            if !model.indexLoading { model.loadIndex(force: model.index != nil && model.indexBytes == nil) }
            refreshDoc()
            replyHandler(ok, nil)
        case "openURL":
            guard let s = a["url"] as? String, let u = URL(string: s), ["http", "https"].contains(u.scheme ?? ""),
                  knownURLs().contains(u.absoluteString) else { return refuse("openURL \(a)", replyHandler) }
            openURL(u)
            replyHandler(ok, nil)
        case "copy":
            guard let s = a["text"] as? String, s.utf8.count <= 64 * 1024 else { return refuse("copy", replyHandler) }
            copyText(s)
            replyHandler(ok, nil)
        case "refresh":
            model?.refresh()
            replyHandler(ok, nil)
        case "verifyRetry":
            model?.refreshVerifyIfDue(force: true)
            replyHandler(ok, nil)
        case "indexReload":
            model?.loadIndex(force: true)
            replyHandler(ok, nil)
        case "setFlowRange":
            guard let r = model?.record else { return refuse("setFlowRange: no record", replyHandler) }
            if args == nil || args is NSNull {
                return replyHandler(["stages": WindowDoc.stages(r, range: nil), "rangeText": NSNull()], nil)
            }
            let win = WindowDoc.flowWindow(r)
            guard let from = a["from"] as? Double, let to = a["to"] as? Double, from <= to else {
                return refuse("setFlowRange \(a)", replyHandler)
            }
            let rg = Date(timeIntervalSince1970: from / 1000)...Date(timeIntervalSince1970: to / 1000)
            guard win.contains(rg.lowerBound), win.contains(rg.upperBound) else { return refuse("setFlowRange outside the window", replyHandler) }
            replyHandler(["stages": WindowDoc.stages(r, range: rg), "rangeText": WindowDoc.rangeText(rg)], nil)
        case "layout.save":
            guard let key = a["key"] as? String, key.range(of: "^[0-9a-f]{12}$", options: .regularExpression) != nil,
                  let pos = a["positions"] as? [String: Any], pos.count <= 5000,
                  pos.values.allSatisfy({ ($0 as? [Any]).map { $0.count == 2 && $0.allSatisfy { $0 is NSNumber } } ?? false }),
                  let bytes = try? JSONSerialization.data(withJSONObject: pos), bytes.count <= 256 * 1024 else {
                return refuse("layout.save", replyHandler)
            }
            saveLayout(key, bytes)
            replyHandler(ok, nil)
        case "openInClaude":
            // The kind and id must name an item the record holds; the command is built here, never on the page.
            guard let id = a["id"] as? String, let kind = a["kind"] as? String, let r = model?.record else { return refuse("openInClaude \(a)", replyHandler) }
            var cmd: String?
            switch kind {
            case "pattern": cmd = r.patterns.first { $0.id == id }.map { OpenInClaude.command(kind: "pattern", id: $0.id, title: $0.text) }
            case "source": cmd = (r.sources + r.retired).first { $0.id == id }.map { OpenInClaude.command(kind: "source", id: $0.id, title: $0.reason) }
            case "finding": cmd = r.findings.first { $0.cluster == id }.map { OpenInClaude.command(kind: "finding", id: $0.cluster, title: $0.title) }
            case "slug": cmd = r.effects.first { $0.slug == id }.map { OpenInClaude.command(kind: "slug", id: $0.slug, title: "\($0.total) atone events, \($0.last7) in the last 7 days") }
            default: break
            }
            // An item the record does not carry (the search's detail card) is named by its index entry, as `DetailCard` does.
            if cmd == nil, let e = model?.index?.entries.first(where: { $0.kind == kind && $0.id == id }) {
                cmd = OpenInClaude.command(kind: e.kind, id: e.id, title: e.title)
            }
            guard let cmd else { return refuse("openInClaude \(a)", replyHandler) }
            replyHandler(["command": cmd], nil)
        case "openId":
            // Swift resolves the id with its own index, in today's order (`AppModel.openId`), and routes
            // it: a home the page draws gets a dive, a native home opens natively, a kind with no home
            // comes back as a card for the page's search to show, and an unknown id as a search for it.
            guard let id = a["id"] as? String, !id.isEmpty, id.count <= 200, let model else { return refuse("openId \(a)", replyHandler) }
            guard let doc = model.index, let e = AppModel.resolve(id, in: doc) else {
                model.loadIndex()
                return replyHandler(["ok": true, "found": false, "search": id], nil)
            }
            if let d = model.home(e) {
                model.open(d)
                replyHandler(["ok": true, "found": true], nil)
            } else {
                replyHandler(["ok": true, "found": true, "card": ["kind": e.kind, "id": e.id]], nil)
            }
        case "flip":
            // Promote or demote a hint or nudge Swift's index knows, through `i-dream promotions`
            // (argv, never a shell). A click while one is running for that id starts nothing.
            guard let model, let id = a["id"] as? String, let promote = a["promote"] as? Bool, let doc = model.index,
                  doc.entries.contains(where: { ($0.kind == "hint" || $0.kind == "nudge") && $0.id == id }) else {
                return refuse("flip \(a)", replyHandler)
            }
            let started = !model.flipBusy.contains(id)
            model.flipIntervention(id, promote: promote)
            note("flip \(promote ? "promote" : "demote") \(id)\(started ? "" : " (already running)")")
            replyHandler(["ok": true, "started": started], nil)
        case "ui.set" where (a["key"] as? String) == AppModel.savedQueryKey:
            // The last search is the one free-text setting: kept until cleared, at most 200 characters.
            guard let model, let value = a["value"] as? String, value.count <= 200 else { return refuse("ui.set \(a)", replyHandler) }
            model.setSearchQuery(value)
            refreshDoc()
            replyHandler(ok, nil)
        case "ui.set":
            guard let model, let key = a["key"] as? String, let value = a["value"] as? String,
                  let allowed = Self.uiValues[key], allowed.contains(value) else { return refuse("ui.set \(a)", replyHandler) }
            if key == DockPresence.switcherKey {
                // Stored as a Bool, the type DockPresence reads.
                setDock(value == "true")
            } else {
                model.defaults.set(value, forKey: key)
            }
            if key == "ui.appearance" { applyAppearance(value); applyWindowAppearance() }
            if key == "ui.scale" { model.scaleToken += 1 }
            note("ui.set \(key) \(value)")
            refreshDoc()
            replyHandler(ok, nil)
        case "lastLook.forget":
            guard let model else { return refuse("lastLook.forget", replyHandler) }
            forgetLook(model)
            refreshDoc()
            replyHandler(ok, nil)
        case "settings.load":
            guard let model else { return refuse("settings.load", replyHandler) }
            model.settings.load()
            replyHandler(ok, nil)
        case "settings.set":
            // A key the report says can be set, with a value of its type: the CLI gets argv, never a shell.
            guard let s = model?.settings, let key = a["key"] as? String, let value = a["value"] as? String, value.count <= 32,
                  let d = s.doc, SettingsExport.valid(key, value, in: d), s.binary() != nil else { return refuse("settings.set \(a)", replyHandler) }
            s.set(key, value)
            replyHandler(ok, nil)
        case "settings.usageGuard":
            // One switch, two writes; the reply waits for both and names any that failed.
            guard let s = model?.settings, let on = a["on"] as? Bool, s.doc != nil, !s.accountGate(), s.binary() != nil else {
                return refuse("settings.usageGuard \(a)", replyHandler)
            }
            s.setUsageGuard(on) { failed in MainActor.assumeIsolated { replyHandler(["ok": failed.isEmpty, "failed": failed], nil) } }
        case "settings.schedule":
            guard let s = model?.settings, let name = a["name"] as? String, let on = a["on"] as? Bool,
                  let sc = s.doc?.schedules.first(where: { $0.name == name }), sc.registered, s.scheduleToolPath() != nil else {
                return refuse("settings.schedule \(a)", replyHandler)
            }
            s.setSchedule(name, on: on)
            replyHandler(ok, nil)
        case "settings.restartDaemon":
            guard let s = model?.settings, !s.pendingRestart.isEmpty, s.busy == nil, s.binary() != nil else { return refuse("settings.restartDaemon", replyHandler) }
            s.restartDaemon()
            replyHandler(ok, nil)
        default:
            refuse("unknown action \(action)", replyHandler)
        }
    }

    /// Every setting the page may write, and the values each may take.
    static var uiValues: [String: Set<String>] {
        var v: [String: Set<String>] = [
            "ui.scale": ["S", "M", "L"], "ui.appearance": ["system", "dark", "light"], "ui.settingsTab": ["controls", "all"],
            Looks.themeKey: Set(Looks.built.keys), DockPresence.switcherKey: ["true", "false"],
        ]
        v.merge(Looks.paletteValues) { a, _ in a }
        return v
    }

    /// Writes one layout by its key and keeps only the newest few.
    private func saveLayout(_ key: String, _ bytes: Data) {
        let fm = FileManager.default
        try? fm.createDirectory(at: layoutDir, withIntermediateDirectories: true)
        try? bytes.write(to: layoutDir.appendingPathComponent("\(key).json"), options: .atomic)
        note("layout saved \(key)")
        let files = ((try? fm.contentsOfDirectory(at: layoutDir, includingPropertiesForKeys: [.contentModificationDateKey])) ?? [])
            .filter { $0.pathExtension == "json" }
            .sorted { (mtime($0) ?? .distantPast) > (mtime($1) ?? .distantPast) }
        for old in files.dropFirst(Self.layoutsKept) { try? fm.removeItem(at: old) }
    }

    private func mtime(_ u: URL) -> Date? { (try? u.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate }

    /// A saved layout by key, or the newest one for `latest`, so a changed record starts from the last positions.
    private func layoutBytes(_ name: String) -> Data? {
        if name == "latest" {
            let files = ((try? FileManager.default.contentsOfDirectory(at: layoutDir, includingPropertiesForKeys: [.contentModificationDateKey])) ?? [])
                .filter { $0.pathExtension == "json" }
            guard let newest = files.max(by: { (mtime($0) ?? .distantPast) < (mtime($1) ?? .distantPast) }) else { return nil }
            return try? Data(contentsOf: newest)
        }
        guard name.range(of: "^[0-9a-f]{12}$", options: .regularExpression) != nil else { return nil }
        return try? Data(contentsOf: layoutDir.appendingPathComponent("\(name).json"))
    }

    /// Every outside page the record names: the only links the page may open.
    private func knownURLs() -> Set<String> {
        guard let r = model?.record else { return [] }
        var s = Set(r.runs.compactMap(\.page_url))
        s.formUnion(r.awaitingPages.compactMap { $0.url?.absoluteString })
        s.formUnion(r.findings.compactMap { $0.pageURL?.absoluteString })
        return s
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
        if rel.hasPrefix("test/"), let testRoot {
            return serveFile(task, root: testRoot, rel: String(rel.dropFirst(5)), path: path)
        }
        // Only the files the build listed, so nothing else in Resources is reachable.
        guard routes.isEmpty || routes[rel] != nil else { return respond(task, 404, "text/plain", Data("not found".utf8)) }
        serveFile(task, root: root, rel: rel, path: path)
    }

    private func serveFile(_ task: WKURLSchemeTask, root: URL, rel: String, path: String) {
        let base = root.standardizedFileURL
        let file = base.appendingPathComponent(rel).standardizedFileURL
        guard !rel.isEmpty, file.path.hasPrefix(base.path + "/"), let bytes = try? Data(contentsOf: file) else {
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
        if url.path.hasPrefix("/data/layout/") {
            guard let bytes = layoutBytes(name) else { return respond(task, 404, "text/plain", Data("no layout".utf8)) }
            note("layout served \(name)")
            return respond(task, 200, "application/json", bytes)
        }
        let query = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        if name == "index" {
            // The raw index, only at the version the page was told; any other is gone.
            guard let v = query.first(where: { $0.name == "v" })?.value, v == model?.indexVersion,
                  let bytes = model?.indexBytes else { return respond(task, 404, "text/plain", Data("stale or no index".utf8)) }
            indexServed += 1
            note("index served \(v) \(bytes.count) bytes")
            return respond(task, 200, "application/json", bytes)
        }
        let seq = query.first { $0.name == "seq" }?.value.flatMap(Int.init)
        if failNextData {
            failNextData = false
            return respond(task, 500, "text/plain", Data("forced failure".utf8))
        }
        let s: (bytes: Data, seq: Int)? = extraSections[name] ?? doc?.sections[name].map { ($0.bytes, $0.seq) }
        guard let s, seq == s.seq else {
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

    /// Sends one complete answer, unless WebKit or a close has stopped the task.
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
        case "txt": return "text/plain; charset=utf-8"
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
            label.stringValue = "Loading"
            retry.isHidden = true
        }

        func failed() {
            isHidden = false
            label.stringValue = "The dashboard view did not load."
            retry.isHidden = false
        }
    }
}
