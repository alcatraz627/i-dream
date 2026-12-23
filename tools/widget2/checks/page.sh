#!/usr/bin/env bash
# Use every page of the dashboard in headless Chrome, on a capture of the live record.
#
#   tools/widget2/checks/page.sh [path/to/i-dream]
#
# Needs a built app (build.sh). Prints the PASS and FAIL lines of web-drive.sh,
# whose exit status it passes on.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN="${1:-$HOME/.local/bin/i-dream}"
APP="$HERE/../build/i-dream-bar.app/Contents/MacOS/i-dream-bar"
OUT="$(mktemp -d)"
for part in status reader index config; do
  "$BIN" "$part" --json > "$OUT/$part.json"
done
# verify exits 1 when a row fails; the document is still the point.
"$BIN" verify --json > "$OUT/verify.json" || true
"$APP" --probe "$OUT" --export-fixture --fixture "$OUT/status.json" "$OUT/reader.json" --verify "$OUT/verify.json" --index "$OUT/index.json" --config "$OUT/config.json" > /dev/null
bash "$HERE/web-drive.sh" "$OUT" flow patterns ledger reader landing search changes switch camera controls settings lists bootthrow
