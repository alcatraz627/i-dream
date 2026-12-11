#!/usr/bin/env bash
# Draw every web-* frame a slice lists, in headless Chrome, from the fixture.
#
#   tools/widget2/checks/web-frames.sh <out> <slice>
#
# <out>/fixture/ comes from `i-dream-bar --probe <out> --export-fixture`; the
# native-* frames the list names come from `--probe <out> --web`. Exit status is
# the number of listed frames, web or native, that are missing, empty or blank
# (checks/frame-blank.py).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT="${1:?usage: web-frames.sh <out> <slice>}"
SLICE="${2:?usage: web-frames.sh <out> <slice>}"
CHROME="${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}"
PAGE="$(cd "$HERE/../web" && pwd)/index.html"
[[ -f "$OUT/fixture/record.js" ]] || { echo "FAIL no fixture in $OUT/fixture: run --export-fixture first"; exit 1; }
PROFILE="$(mktemp -d)"
missing=0
while IFS='|' read -r name state size; do
  [[ -z "$name" || "$name" == \#* ]] && continue
  file="$OUT/$name.png"
  if [[ "$state" != native ]]; then
    # A frame left from an earlier run must not pass for this one.
    [[ -e "$file" ]] && trash "$file"
    # 12 s of virtual time: at 6 s a long scrolling pane could be captured with one raster tile unpainted.
    "$CHROME" --headless=new --hide-scrollbars --disable-gpu --allow-file-access-from-files \
      --user-data-dir="$PROFILE" --window-size="${size/x/,}" \
      --virtual-time-budget=12000 --screenshot="$file" "file://$PAGE#fixture=$OUT/fixture&still=1&$state" >/dev/null 2>&1 || true
  fi
  if [[ ! -s "$file" ]]; then
    echo "FAIL frame $name: missing or empty"; missing=$((missing + 1))
  elif ! blank="$(python3 "$HERE/frame-blank.py" "$file")"; then
    # A page whose script failed paints its background and nothing else.
    echo "FAIL frame $name: blank (${blank#* })"; missing=$((missing + 1))
  else
    echo "PASS frame $name"
  fi
done < "$HERE/frames/$SLICE.txt"
trash "$PROFILE" 2>/dev/null || true
echo "frames: $missing missing or blank"
exit "$missing"
