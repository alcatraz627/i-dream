#!/bin/bash
# Build the desktop widget into an app bundle, or draw it to pictures.
#
#   Widget/build-widget.sh <path to .app>
#   Widget/build-widget.sh --preview <folder>
#
# Run it before the app is signed, set W_SIGN to the app's own signing
# identity, and never sign the app with --deep: that drops the widget's sandbox
# and macOS then refuses to load it.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
KIT="${WIDGET_KIT:-${ROOT}/Vendor/ClaudeMacWidget}"
COST="${WIDGET_COST:-${ROOT}/Vendor/ClaudeMacKit/AppCost.swift}"
source "${ROOT}/sdk.sh"
source "${KIT}/build.sh"

W_MODULE=IDreamWidget
W_ID=dev.i-dream.bar.widget
W_NAME="i-dream"
W_VERSION="${W_VERSION:-1.0}"
W_WORK="${W_WORK:-${TMPDIR:-/tmp}/i-dream-widget}"
W_ICON="${ROOT}/AppIcon.icns"
W_READS=("/Library/Application Support/i-dream/widget/" "/Library/Application Support/sys-monitor/shared/")
W_INTENTS=()
W_SOURCES=("${ROOT}/Widget/NightWidget.swift" "${ROOT}/Widget/NightState.swift" "${KIT}/WidgetParts.swift" "${COST}")

if [[ "${1:-}" == "--preview" ]]; then
    widget_preview "${2:?a folder}" "${ROOT}/Widget/Preview.swift"
else
    widget_build "${1:?the path to an .app}"
fi
