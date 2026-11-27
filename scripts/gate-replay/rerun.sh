#!/usr/bin/env bash
# rerun.sh: replay today's Stop gates over the same corrected replies and clean
# turns as the 23 Nov 2026 replay, and refresh the summary `i-dream verify` reads.
#
# Run it after changing a Stop gate, or when the gate-replay row says the replay
# is stale. It runs only local gate scripts (no model calls, nothing sent), and
# skips the gates that act on live state. Inputs:
#   ~/.claude/i-dream/gate-replay/cases.md            the corrections, as ids only
#   ~/.claude/i-dream/gate-replay/second-labels.json  which cases a second reader judged real
# The clean sessions below are the eight the first replay used as controls.
set -euo pipefail
DIR="$HOME/.claude/i-dream/gate-replay"
HERE="$(cd "$(dirname "$0")" && pwd)"
CLEAN="06990a98,1f16da8a,54a30410,cbb31170,da9f47ce,dc40d202,de51025f,e4035d22"
for f in "$DIR/cases.md" "$DIR/second-labels.json"; do
  [ -s "$f" ] || { echo "rerun: missing input $f" >&2; exit 2; }
done
exec python3 "$HERE/replay_cases.py" --cases "$DIR/cases.md" --clean "$CLEAN" --labels "$DIR/second-labels.json" "$@"
