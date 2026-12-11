#!/bin/bash
# The page's monospace, held to the same rule as the native one (readability.sh):
# monospace is for what a person copies or lines up (ids, paths, commands, log
# lines, number columns, keys) and for the look's inked stamps. Prose in
# monospace reads as a blob.
#
# Every CSS line under web/ that sets a monospace face (var(--mono) or a
# monospace family) must be listed in mono-allowed-web.txt as
# "<file>: <trimmed line>". A new use fails until someone decides it belongs;
# a reworded listed line fails too, so the list is re-read when its lines
# change. Exit status is the number of unlisted uses, or 1 if the check
# cannot run.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
web="${1:-$here/../web}"
allowed="$here/mono-allowed-web.txt"
if ! command -v rg >/dev/null; then
    echo "FAIL web monospace: rg is not installed, so the check cannot run"
    exit 1
fi
if [ ! -f "$allowed" ]; then
    echo "FAIL web monospace: $allowed is missing"
    exit 1
fi
bad=0
n=0
while IFS= read -r hit; do
    file="${hit%%:*}"
    rest="${hit#*:}"
    rest="${rest#*:}"
    line="$(echo "$rest" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')"
    # The face's own definition (--mono: ...) names the family; it is not a use.
    case "$line" in *"--mono:"*) continue ;; esac
    n=$((n + 1))
    key="${file#"$web"/}: $line"
    if ! grep -Fxq -- "$key" "$allowed"; then
        echo "FAIL web monospace: unlisted use: $key"
        bad=$((bad + 1))
    fi
done < <(rg -n --no-heading 'var\(--mono\)|monospace' "$web" --glob '*.css' --glob '!test/**')
if [ "$bad" -eq 0 ]; then
    echo "PASS web monospace: all $n uses are ids, paths, commands, log lines, number columns, keys or stamps on the list"
fi
exit "$bad"
