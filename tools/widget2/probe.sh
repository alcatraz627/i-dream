#!/usr/bin/env bash
# Render every widget surface from the live machine's data, dark and light.
#
#   tools/widget2/probe.sh <out-dir> [path/to/i-dream]
#
# Captures `status --json`, `reader --json` and `verify --json` once, back to back, so both
# documents describe the same moment, then runs the app's headless probe on
# that pair in each appearance. Exit status is the number of FAIL lines.

set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT="${1:?usage: probe.sh <out-dir> [i-dream binary]}"
BIN="${2:-$HOME/.local/bin/i-dream}"
APP="$HERE/build/i-dream-bar.app/Contents/MacOS/i-dream-bar"
mkdir -p "$OUT"
"$BIN" status --json > "$OUT/status.json"
"$BIN" reader --json > "$OUT/reader.json"
# verify exits 1 when a row fails; the document is still the point.
"$BIN" verify --json > "$OUT/verify.json" || true
"$BIN" index --json > "$OUT/index.json"
# Read only: Settings on the page is drawn from this report; every command it would run goes to a recorder.
"$BIN" config --json > "$OUT/config.json"
fails=0
for ap in dark light; do
  "$APP" --probe "$OUT" --appearance "$ap" --fixture "$OUT/status.json" "$OUT/reader.json" --verify "$OUT/verify.json" --index "$OUT/index.json" --demo-states > /dev/null || fails=$((fails + $?))
done
# Every pane is on the page, so its term screens are drawn from the same
# capture in headless Chrome (checks/frames/terms.txt).
PORTED="flow ledger patterns reader landing changes settings proposals hints intentions insights sessions evidence gates runs"
"$APP" --probe "$OUT" --export-fixture --fixture "$OUT/status.json" "$OUT/reader.json" --verify "$OUT/verify.json" --index "$OUT/index.json" --config "$OUT/config.json" > /dev/null || fails=$((fails + 1))
bash "$HERE/checks/web-frames.sh" "$OUT" terms > "$OUT/terms-frames.txt" || fails=$((fails + $?))
# One OCR read, at most 90 s. mac-ocr has hung for 45 minutes on a frame; once
# one read times out, the rest are marked UNCONFIRMED rather than waited for.
unconfirmed=0
ocr_dead=0
txt=""
# Sets txt to the frame's text on one line; returns 124 when OCR did not answer.
# Called directly, never in $(...), so ocr_dead outlives the call.
ocr() {
  txt=""
  if [ "$ocr_dead" = 1 ]; then return 124; fi
  local out rc=0
  out="$(timeout 90 lm see "$1" --ocr < /dev/null)" || rc=$?
  if [ "$rc" = 124 ]; then ocr_dead=1; return 124; fi
  txt="$(printf '%s' "$out" | tr '\n' ' ' | tr -s ' ')"
}
# First look: a local vision model ($0, on this Mac) reads each dropdown as a
# newcomer would. Its answer must agree with the dropdown's own You section:
# "nothing waits on you" means a newcomer should conclude there is nothing to
# do. A red row that reads as a chore for the owner fails here.
if command -v lm >/dev/null; then
  for shot in dropdown-dark dropdown-light dropdown-inprogress-dark dropdown-inprogress-light; do
    ap="$shot"
    img="$OUT/$shot.png"
    expect="ACTION"
    if timeout 90 lm see "$img" --ocr < /dev/null | tr '\n' ' ' | tr -s ' ' | rg -qi "nothing waits on you"; then expect="NOTHING"; fi
    # Three reads, majority wins: one small-model read flips on the same image.
    votes_nothing=0
    answer=""
    for _ in 1 2 3; do
      a="$(timeout 120 lm see "$img" "You are seeing this menu for the first time. Is there anything YOU (the person reading) must do right now? Answer in one line starting with NOTHING or ACTION: <what>.")"; a="${a%%$'\n'*}"
      answer="$answer | $a"
      # A small model sometimes writes "ACTION: nothing"; that is a NOTHING.
      if printf '%s' "$a" | rg -qi '^(NOTHING|ACTION:\s*(nothing|none)\b)'; then votes_nothing=$((votes_nothing + 1)); fi
    done
    got="ACTION"
    if [ "$votes_nothing" -ge 2 ]; then got="NOTHING"; fi
    if [ "$got" = "$expect" ]; then
      echo "PASS first-look-$ap: expected $expect, read \"$answer\"" | tee -a "$OUT/first-look.txt"
    else
      echo "FAIL first-look-$ap: expected $expect, read \"$answer\"" | tee -a "$OUT/first-look.txt"
      fails=$((fails + 1))
    fi
  done
else
  echo "SKIP first-look: lm not installed" | tee -a "$OUT/first-look.txt"
fi
# Verdict: the check above only asks whether the screen agrees with its own You
# text. This one asks the model something the screen does not answer for it,
# "healthy or broken?", and holds the answer against verify.json, the
# system's real state. A glance that misleads while the You text is
# self-consistent passes the first check and fails this one.
vfail=0
bash "$HERE/checks/verdict.sh" "$OUT/verify.json" "$OUT/dropdown-dark.png" "$OUT/dropdown-light.png" "$OUT/dropdown-inprogress-dark.png" "$OUT/dropdown-inprogress-light.png" | tee -a "$OUT/first-look.txt" || vfail=$?
fails=$((fails + vfail))
# Meaning: on each pane with its term list open, the screen's exact text (read
# without a model) must carry each named term's definition. A small vision
# model was tried first and answered "not shown" while the definition sat on
# screen, so the check reads the text, not a model's opinion of it.
if command -v lm >/dev/null; then
  while IFS='|' read -r pane term phrase; do
    [ -z "$pane" ] && continue
    for ap in dark light; do
      img="$OUT/terms-$pane-$ap.png"
      # On the page each term is read from its own frame, scrolled to the top of the
      # term card (checks/frames/terms.txt), since a card can hold more than fits.
      slug="$(printf '%s' "$term" | tr '[:upper:] ' '[:lower:]-')"
      case " $PORTED " in *" $pane "*) img="$OUT/web-terms-$pane-$slug-$ap.png" ;; esac
      if ! ocr "$img"; then
        echo "UNCONFIRMED meaning-$pane-$ap: OCR did not answer in 90 s ($(basename "$img"))" | tee -a "$OUT/first-look.txt"
        unconfirmed=$((unconfirmed + 1))
        continue
      fi
      if printf '%s' "$txt" | rg -qiF "$phrase"; then
        echo "PASS meaning-$pane-$ap: '$term' is explained on screen" | tee -a "$OUT/first-look.txt"
      else
        echo "FAIL meaning-$pane-$ap: '$term' has no explanation on screen (looked for: $phrase)" | tee -a "$OUT/first-look.txt"
        fails=$((fails + 1))
      fi
    done
  done <<'TERMS'
flow|productive|extracted at least one pattern
flow|recon|join of every signal stream
ledger|stale|its consumer is behind
ledger|EVENTS|28-day window
ledger|dead|a queue older than its limit
patterns|valence|good (positive) or a problem
patterns|drawn|strongest patterns and the ones they link to
reader|join key|What the rows in a cluster share
reader|noise|not worth your time
landing|slug|A mistake type from the atone log
landing|gate candidate|needs a hook, not more text
landing|shadow|only being counted
settings|usage guard|account-wide usage gate is missing
changes|went live|either because you approved it
hints|cited|no scan has judged it
gates|armed gate|Unlike a hint, it acts
TERMS
fi
# Folded: an opened item offers the Open in Claude prompt behind "show
# command" and never prints it until asked.
if command -v lm >/dev/null; then
  # Each opened item is on the page: a hint, a Ledger source, the strongest pattern, a search card (checks/frames/terms.txt).
  for shot in web-detail-patterns web-detail-ledger web-detail-hint web-search-detail; do
    for ap in dark light; do
      if ! ocr "$OUT/$shot-$ap.png"; then
        echo "UNCONFIRMED folded-$shot-$ap: OCR did not answer in 90 s" | tee -a "$OUT/first-look.txt"
        unconfirmed=$((unconfirmed + 1))
        continue
      fi
      if printf '%s' "$txt" | rg -qiF "show command" && ! printf '%s' "$txt" | rg -qiF "Look into this"; then
        echo "PASS folded-$shot-$ap: Open in Claude shows 'show command', not the prompt" | tee -a "$OUT/first-look.txt"
      else
        echo "FAIL folded-$shot-$ap: the prompt is printed, or 'show command' is missing" | tee -a "$OUT/first-look.txt"
        fails=$((fails + 1))
      fi
    done
  done
fi
# Prose set in monospace reads as a blob; every monospace use is on a reviewed list.
bash "$HERE/checks/readability.sh" | tee -a "$OUT/first-look.txt" || fails=$((fails + 1))
# A check that did not run is not a pass: UNCONFIRMED lines count against the exit status too.
echo "probe: $fails FAIL lines, $unconfirmed UNCONFIRMED; see $OUT/drive-dark.txt, $OUT/drive-light.txt and $OUT/first-look.txt"
exit $((fails + unconfirmed))
