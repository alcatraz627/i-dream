# i-dream-bar agent guide

Reader: an agent about to change the i-dream menu bar widget.

`i-dream-bar` is a SwiftUI menu bar app. Its icon shows whether i-dream is
alive. A click opens a panel with what moved and what waits on the owner, and
the dashboard window holds everything else. It reads i-dream's status contract
and never the daemon's internals; `docs/36-reading-the-widget.md` explains each
row.

## Layout

| Part | Code | Job |
|---|---|---|
| App | `Sources/App.swift`, `Sources/main.swift` | Status item, dashboard window, app menu, Dock presence |
| Panel | `Sources/AnchoredPanel.swift` | The flush panel under the icon, its keys, and the hover card |
| Menu | `Sources/Dropdown.swift` | What the panel shows |
| Settings | `Sources/SettingsWindow.swift`, `Sources/Settings.swift` | The Settings window, and the controls it shares with the dashboard's Settings page |
| Dashboard | `Sources/WebDashboard.swift`, `web/` | The window and its page. In `web/`: `engine/search.js` ranks results, `engine/sizes.js` holds the text sizes, `themes/<look>/palettes/` the colours, one file for dark and one for light |
| Desktop widget | `Widget/`, `Sources/WidgetFeed.swift` | The night card for the desktop, and what the app hands it: the headline, the next run, the week |
| Probe | `Sources/Probe.swift`, `probe.sh` | Headless checks of the reading logic |
| Checks | `checks/` | Readability and verdict checks |
| Icon | `icon.svg`, `make-icon.sh`, `AppIcon.icns` | The app icon source and the `.icns` builder |

## Build, run, test

```bash
tools/widget2/build.sh            # build tools/widget2/build/i-dream-bar.app
tools/widget2/build.sh --status   # built, installed, running, and whether they match
tools/widget2/install.sh          # build, copy to ~/Applications, start at login
bash tools/widget2/probe.sh <out-dir>   # every surface from live data, dark and light
bash tools/widget2/make-icon.sh   # rebuild AppIcon.icns after editing icon.svg
```

## Before calling a change done

1. `probe.sh` and the scripts in `checks/` pass.
2. Install, then run `uv run tools/widget2/checks/real-screen.py <out-dir>`
   inside an `s4s` screen turn and read its pictures. It uses the installed app
   with a real mouse and keys. The off-screen checks cannot see hover, focus or
   ⌘H: on 2026-12-22 all of them passed while the hover card never opened.

## Constraints

- The widget reads the status contract only. A new field goes into the contract
  first.
- It follows the shared Mac app standard:
  `~/.claude/features/macos-menubar-widget.md` §15, and keeps `LSUIElement`.
- The app menu, Dock presence and `VisualEffect` come from the shared kit,
  vendored in `Vendor/ClaudeMacKit/` and compiled with `Sources/` by `build.sh`.
  Do not edit that copy: edit the kit (`~/Code/Claude/claude-mac-kit`) and run
  its `scripts/kit-sync.sh`. `App.swift` adds only the File > Refresh item.

## Performance limits

Measured on 2026-12-12 by the offscreen WebKit lane (build `d5a95a3cf9`, the four looks one process each, saved captures of the live record, no window on screen). A figure below is a limit: a change that exceeds one needs a reason in its PR. Design: `.claude/output/20261211-idream-round/SPEC.md` §4.

Run it (each look in its own process and folder; it never touches the live store or the installed app):

```bash
tools/widget2/build/i-dream-bar.app/Contents/MacOS/i-dream-bar --probe <out> --web --perf-only --look <librarium|star-atlas|survey|culture> --idle 300 \
  --fixture status.json reader.json --verify verify.json --index index.json --config config.json
# ... --perf-stress runs only the 2560x1440, 20 filter and 20 look changes
```

| State | Limit | Measured (worst of the four looks) | Today's SwiftUI window |
|---|---|---|---|
| Closed, idle 300 s | app CPU under 0.1%, wakeups 1/s or fewer, WebContent gone, web view and host nil | 0.01%, 0.0 wakeups/s, gone in under 10 s, both nil | 0.3%, never freed |
| Closed, app footprint | at most 98 MB | 57 to 59 MB | 98 to 100 MB |
| Open, Flow still 60 s | WebContent CPU under 0.1%, app CPU under 2%, frames and draws flat | 0.07% and 0.17%, flat | 0.0 to 0.8% |
| Open, Flow, memory | app + WebContent under 250 MB | app 69 MB + WebContent 61 to 74 MB | 59 to 65 MB (app only) |
| Patterns, index loaded, still 60 s | app + WebContent at most 250 MB, WebContent at most 150 MB, app CPU under 2% | 203 MB at most (app 92 + WebContent 111), WebContent 109 to 114 MB, CPU 0.17% | 96 to 97 MB (app only) |
| Patterns hover sweep 10 s | main layer draws unchanged, at most one overlay draw per move | main 5 -> 5, overlay +26 to +27 for 171 to 181 moves; WebContent CPU 2.3 to 2.6% | about 23% |
| Index (6.07 MB, 11,182 entries) | one fetch per content version; a second read of the same version transfers nothing | fetch 2 to 3 ms, parse 9 ms, prep 10 to 12 ms, first search 2 ms, open to results 256 to 261 ms (includes Swift's re-read); WebContent +24 to +52 MB while loading, settles to 109 to 114 MB | none |
| Open time | cold ready within 600 ms, reopen within 400 ms | cold 241 to 279 ms, reopen 167 to 215 ms, reopen after idle 186 to 233 ms | none |
| Canvas backing stores | at most 72 MB | 15 to 16 MB at the default size, 62 to 64 MB at 2560x1440 | none |
| 20 look changes at 2560x1440 | one set of panes, nodes and watches flat; WebContent grows at most 60 MB from the 4th to the 20th | flat at 5,058 nodes, 2 canvases, 15 panes, 1 watch; 341 to 447 MB total, 521 -> 447 MB across the run | none |
| Hidden pane (Patterns behind Flow) | no draws, no animations, no frames over 5 s and a refresh | 0 | none |

Rules these limits rest on:

- A destroyed Patterns map gives its canvas pixels back at once (`engine/patterns.js`, `destroy`). Without it a look change left about 55 MB of canvas per change until the garbage collector ran: 1.26 GB of WebContent after 20 changes, 380 MB after the fix.
- The probe's idle lets the run loop sleep a second at a time; wakeups are read from `top`'s `idlew`, which is a running count, over 10 s.
- The offscreen document is hidden, so animations finish at once and nothing is composited. Visible-window CPU, GPU share and entrance animation cost are not measured here and need the foreground lane (owner's go).

Menu and pane switches, measured on 2026-12-22 with `--menu-perf` and `--perf-switch` (off screen, saved captures, medians). Compare a change against the installed build in the same run: the Mac's load moves every figure.

| Action | Before | Now |
|---|---|---|
| Hover a menu row | 10.1 ms | 1.7 ms |
| Build the menu again | 50 ms | 43 ms |
| Flow to Evidence, Runs, Insights | 23 to 26 ms | 11 to 14 ms |
| Flow to Sessions, Proposals | 25 to 28 ms | 14 to 16 ms |
| Flow to Landing | 30 ms | 25 ms |
| Refresh with new data | 26 ms | 15 ms |

The lists lay out all of their first 200 rows, which costs 2 to 8 ms a switch. Skipping the rows below the fold (`content-visibility`) made the arrow keys lose the selected row and a click deep in a list jump.
