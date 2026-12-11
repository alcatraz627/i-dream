# i-dream-bar agent guide

Reader: an agent about to change the i-dream menu bar widget.

`i-dream-bar` is a SwiftUI menu bar app. Its icon shows whether i-dream is
alive. A click opens a popover with what moved and what waits on the owner, and
the dashboard window holds everything else. It reads i-dream's status contract
and never the daemon's internals; `docs/36-reading-the-widget.md` explains each
row.

## Layout

| Part | Code | Job |
|---|---|---|
| App | `Sources/App.swift`, `Sources/main.swift` | Status item, popover, dashboard window, app menu, Dock presence |
| Views | `Sources/*View.swift` | The popover and dashboard panes |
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
2. Install, then open the popover and the dashboard on the real screen, in dark
   and light.

## Constraints

- The widget reads the status contract only. A new field goes into the contract
  first.
- It follows the shared Mac app standard:
  `~/.claude/features/macos-menubar-widget.md` §15, and keeps `LSUIElement`.
- The app menu, Dock presence and `VisualEffect` come from the shared kit,
  vendored in `Vendor/ClaudeMacKit/` and compiled with `Sources/` by `build.sh`.
  Do not edit that copy: edit the kit (`~/Code/Claude/claude-mac-kit`) and run
  its `scripts/kit-sync.sh`. `App.swift` adds only the File > Refresh item.
