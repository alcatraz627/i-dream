import AppKit

// Entry point. `--probe <dir>` renders every surface to PNGs and exits
// (with `--web` it drives the HTML dashboard offscreen instead, and with
// `--export-fixture` it writes the browser fixture); any other launch runs
// the menu bar app.

let args = CommandLine.arguments
if let i = args.firstIndex(of: "--probe"), i + 1 < args.count {
    let rest = Array(args[(i + 1)...])
    if rest.contains("--web") || rest.contains("--export-fixture") {
        exit(MainActor.assumeIsolated { WebProbe.run(args: rest) })
    }
    exit(Probe.run(args: rest))
}

let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.accessory)
app.run()
