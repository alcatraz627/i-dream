#!/usr/bin/env bash
# Drive a pane's journey in headless Chrome from the fixture and print the
# PASS and FAIL lines web/test/drive.js wrote into the page.
#
#   tools/widget2/checks/web-drive.sh <out> <pane> [pane ...]
#
# Runs with the demo chain, so every landing state has a row. DRIVE_ARGS adds hash
# parameters to the page (for example DRIVE_ARGS='&theme=star-atlas'), and VT sets the
# virtual time budget in ms (default 30000). Writes
# <out>/drive-web-<pane>.txt. Exit status is the number of FAIL lines, plus
# one for a pane whose drive printed nothing.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT="${1:?usage: web-drive.sh <out> <pane> [pane ...]}"
shift
CHROME="${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}"
PAGE="$(cd "$HERE/../web" && pwd)/index.html"
PROFILE="$(mktemp -d)"
fails=0
for pane in "$@"; do
  extra=""
  # A start that throws: the drive's cue is Swift's loadFailed, which the fixture bridge answers by running it.
  [[ "$pane" == "bootthrow" ]] && extra="&fail=throw"
  dom="$("$CHROME" --headless=new --disable-gpu --allow-file-access-from-files --user-data-dir="$PROFILE" --enable-precise-memory-info --js-flags=--expose-gc \
    --window-size=1240,820 --virtual-time-budget="${VT:-30000}" --dump-dom \
    "file://$PAGE#fixture=$OUT/fixture&t=dark&demo=chain&drive=$pane$extra${DRIVE_ARGS:-}" 2>/dev/null || true)"
  lines="$(printf '%s\n' "$dom" | sed -n '/<pre id="drive-log">/,/<\/pre>/p' | sed -e 's/<pre id="drive-log">//' -e 's/<\/pre>.*//' \
    -e 's/&gt;/>/g' -e 's/&lt;/</g' -e 's/&quot;/"/g' -e "s/&#39;/'/g" -e 's/&amp;/\&/g')"
  printf '%s\n' "$lines" > "$OUT/drive-web-$pane.txt"
  printf '%s\n' "$lines"
  if [[ -z "$lines" ]]; then echo "FAIL drive $pane printed nothing"; fails=$((fails + 1)); fi
  fails=$((fails + $(printf '%s\n' "$lines" | grep -c '^FAIL' || true)))
done
trash "$PROFILE" 2>/dev/null || true
echo "drive: $fails FAIL lines"
exit "$fails"
