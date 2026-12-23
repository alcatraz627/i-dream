#!/usr/bin/env bash
# Build i-dream-bar.app, the i-dream menu bar widget, from Sources/.
#
#   tools/widget2/build.sh            build into tools/widget2/build/i-dream-bar.app
#   tools/widget2/build.sh --status   what is built, installed and running, and
#                                     whether the build matches the sources
#
# Needs only the Xcode command line tools (swiftc, codesign). Installing is a
# separate step: tools/widget2/install.sh.

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_NAME="i-dream-bar"
BUNDLE_ID="dev.i-dream.bar"
VERSION="2.0.0"
BUILD_APP="$HERE/build/$APP_NAME.app"
INSTALL_APP="$HOME/Applications/$APP_NAME.app"

SOURCES=()
while IFS= read -r f; do SOURCES+=("$f"); done < <(find "$HERE/Sources" "$HERE/Vendor/ClaudeMacKit" "$HERE/Widget/NightState.swift" -name '*.swift' | sort)
# The desktop widget is its own program inside the app; build-widget.sh compiles it.
WIDGET_FILES=()
while IFS= read -r f; do WIDGET_FILES+=("$f"); done < <(find "$HERE/Widget" "$HERE/Vendor/ClaudeMacWidget" -type f -not -name '.DS_Store' | LC_ALL=C sort)
# The HTML dashboard's files ship in Contents/Resources/web/, except web/test/.
WEB_FILES=()
if [[ -d "$HERE/web" ]]; then
  while IFS= read -r f; do WEB_FILES+=("$f"); done < <(cd "$HERE" && find web -type f -not -path 'web/test/*' -not -name '.DS_Store' | LC_ALL=C sort)
fi
# Paths are hashed as well as contents, so a renamed web file reads as a change.
src_hash() {
  {
    cat "${SOURCES[@]}" "${WIDGET_FILES[@]}"
    if (( ${#WEB_FILES[@]} )); then
      printf '%s\n' "${WEB_FILES[@]}"
      (cd "$HERE" && cat "${WEB_FILES[@]}")
    fi
  } | shasum | cut -c1-10
}

if [[ "${1:-}" == "--status" ]]; then
  echo "Sources:   $(src_hash)"
  if [[ -f "$BUILD_APP/Contents/Resources/src-hash" ]]; then
    built="$(cat "$BUILD_APP/Contents/Resources/src-hash")"
    [[ "$built" == "$(src_hash)" ]] && echo "Build:     current ($BUILD_APP)" || echo "Build:     STALE ($built), run tools/widget2/build.sh"
  else
    echo "Build:     none"
  fi
  if [[ -f "$INSTALL_APP/Contents/Resources/src-hash" ]]; then
    echo "Installed: $INSTALL_APP ($(cat "$INSTALL_APP/Contents/Resources/src-hash"))"
  else
    echo "Installed: no"
  fi
  echo "Running:   $(pgrep -x "$APP_NAME" | tr '\n' ' ' || true)"
  launchctl print "gui/$(id -u)/$BUNDLE_ID" >/dev/null 2>&1 && echo "At login:  yes ($BUNDLE_ID)" || echo "At login:  no"
  exit 0
fi

# Vendor/ClaudeMacKit is a copy of the shared kit, compiled with the app's own
# sources. When the kit sits beside the repo, say so if the copy has drifted.
# A warning only: a fresh clone has no kit.
KIT_SYNC="$HOME/Code/Claude/claude-mac-kit/scripts/kit-sync.sh"
if [[ -x "$KIT_SYNC" ]]; then
  "$KIT_SYNC" --check "$HERE" >/dev/null ||
    echo "[build] WARN: Vendor/ClaudeMacKit differs from the kit; run $KIT_SYNC"
fi

echo "Building $APP_NAME $VERSION"
STAGE="$HERE/build/.stage"
mkdir -p "$HERE/build"
[[ -d "$STAGE" ]] && trash "$STAGE"
mkdir -p "$STAGE/Contents/MacOS" "$STAGE/Contents/Resources"

source "$HERE/sdk.sh"
/usr/bin/swiftc -O -swift-version 5 -target arm64-apple-macos14.0 \
  "${SOURCES[@]}" -o "$STAGE/Contents/MacOS/$APP_NAME"

COMMIT="$(git -C "$HERE" rev-parse --short HEAD 2>/dev/null || echo dev)"
src_hash > "$STAGE/Contents/Resources/src-hash"
# The app icon, made from icon.svg by make-icon.sh.
cp -f "$HERE/AppIcon.icns" "$STAGE/Contents/Resources/AppIcon.icns"
# The release notes the About page shows.
cp -f "$HERE/../../CHANGELOG.md" "$STAGE/Contents/Resources/CHANGELOG.md"
for f in ${WEB_FILES[@]+"${WEB_FILES[@]}"}; do
  mkdir -p "$STAGE/Contents/Resources/$(dirname "$f")"
  cp -f "$HERE/$f" "$STAGE/Contents/Resources/$f"
done
# The routes the page may load: every shipped web file and its content type.
# The scheme handler serves these and the data sections, and nothing else.
if (( ${#WEB_FILES[@]} )); then
  {
    printf '{"routes":{'
    sep=""
    for f in "${WEB_FILES[@]}"; do
      case "${f##*.}" in
        html) t="text/html; charset=utf-8" ;; js) t="text/javascript; charset=utf-8" ;;
        css) t="text/css; charset=utf-8" ;; json) t="application/json" ;; woff2) t="font/woff2" ;;
        png) t="image/png" ;; svg) t="image/svg+xml" ;; txt) t="text/plain; charset=utf-8" ;;
        *) t="application/octet-stream" ;;
      esac
      printf '%s"%s":"%s"' "$sep" "${f#web/}" "$t"
      sep=","
    done
    printf '}}\n'
  } > "$STAGE/Contents/Resources/web/manifest.json"
fi
cat > "$STAGE/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>i-dream</string>
  <key>CFBundleDisplayName</key><string>i-dream</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleExecutable</key><string>$APP_NAME</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$COMMIT</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF

# app_sign signs with our own certificate, so macOS keeps the app's permissions across builds. Without
# the certificate it signs ad hoc, and naming the bundle id as the requirement does the same job.
source "$HERE/Vendor/ClaudeMacWidget/sign.sh"

# The widget is signed first, with its sandbox. Signing the app with --deep would sign the
# widget again without it, and macOS then refuses to load it.
W_VERSION="$VERSION" "$HERE/Widget/build-widget.sh" "$STAGE"

app_sign "$STAGE" -r="designated => identifier \"$BUNDLE_ID\""
[[ -d "$BUILD_APP" ]] && trash "$BUILD_APP"
mv -f "$STAGE" "$BUILD_APP"
echo "  built $BUILD_APP ($(src_hash))"
