# Picks an SDK the installed compiler can build SwiftUI with. Sourced, not run.
#
# The macOS 27.2 SDK needs SwiftUI's macro plugin, which ships with full Xcode
# and not with the command line tools. Without it every `@State` fails to
# compile, so the build uses the macOS 26 SDK beside it, which needs no plugin.
# A shell often has SDKROOT set to the tools' own default; that is not a choice,
# so only a different SDKROOT is left alone.
_dev="$(xcode-select -p 2>/dev/null || true)"
_old="$_dev/SDKs/MacOSX26.sdk"
if [[ "$_dev" == */CommandLineTools && -d "$_old" && ! -e "$_dev/usr/lib/swift/host/plugins/libSwiftUIMacros.dylib" ]] \
  && [[ -z "${SDKROOT:-}" || "$SDKROOT" == "$_dev/SDKs/MacOSX.sdk" ]]; then
  export SDKROOT="$_old"
fi
unset _dev _old
