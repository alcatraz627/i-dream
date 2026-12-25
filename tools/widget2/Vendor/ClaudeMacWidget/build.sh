#!/bin/bash
# Build an app's desktop widgets with the command line tools alone, no Xcode.
#
# A widget is an app extension: a small sandboxed program in the app's PlugIns
# folder that macOS runs on its own schedule. An app's Widget/build-widget.sh
# sets the variables below and then sources this file:
#
#   source .../Vendor/ClaudeMacWidget/build.sh
#   widget_build "<path to .app>"           put the extension into the bundle
#   widget_preview "<folder>" <file.swift>  draw the widgets to images instead
#
#   W_MODULE    the Swift module and the program's name   SysMonitorWidget
#   W_ID        the extension's bundle id, which must start with the app's
#   W_NAME      the name people see in the widget gallery
#   W_VERSION   the same version as the app
#   W_WORK      a folder for build products
#   W_SOURCES   the Swift files, with the kit's WidgetParts.swift and AppCost.swift
#   W_READS     folders it may read, from the home folder: "/Library/.../"
#   W_ICON      the app's icon for the mark in the corner, .icns or .png; needed only for
#               the images and for an app that has none in its Resources yet
#   W_INTENTS   its buttons, "TypeName|Title", or empty
#
# Sign the app after this, because the bundle changes.

widget_swiftc() {
    swiftc -parse-as-library -module-name "${W_MODULE}" -target arm64-apple-macos14.0 \
        -sdk "${SDKROOT:-$(xcrun --show-sdk-path)}" "$@"
}

# The app's icon, small, as the picture WidgetBrand shows: widget_brand <folder> <icon...>
widget_brand() {
    local into="$1" icon; shift
    for icon in "$@"; do
        [[ -f "${icon}" ]] || continue
        sips -s format png -z 72 72 "${icon}" --out "${into}/Brand.png" >/dev/null && return 0
    done
    echo "[widget] no icon found, so nothing marks whose widget this is" >&2
    return 1
}

widget_preview() {
    mkdir -p "$1" "${W_WORK}"
    widget_brand "${W_WORK}" "${W_ICON:-}" || true
    widget_swiftc -Onone -D WIDGET_PREVIEW "${W_SOURCES[@]}" "$2" -o "${W_WORK}/widget-preview" || return 1
    "${W_WORK}/widget-preview" "$1"
}

widget_build() {
    # Made beside the app and put in once it is whole, so a failure leaves the app as it was.
    local appex="${W_WORK}/${W_MODULE}.appex" into="$1/Contents/PlugIns" c
    c="${appex}/Contents"
    rm -rf "${appex}"
    mkdir -p "${c}/MacOS" "${c}/Resources" "${W_WORK}"
    widget_brand "${c}/Resources" "$1/Contents/Resources/AppIcon.icns" "${W_ICON:-}" || return 1
    widget_plist > "${c}/Info.plist"
    widget_entitlements > "${W_WORK}/widget.entitlements"
    # Restricted to what an extension may call. The entry point hands control
    # to WidgetKit.
    widget_swiftc -O -application-extension -Xlinker -e -Xlinker _NSExtensionMain \
        "${W_SOURCES[@]}" -o "${c}/MacOS/${W_MODULE}" || return 1
    if [[ -n "${W_INTENTS[*]:-}" ]]; then widget_intents "${c}/Resources/Metadata.appintents" || return 1; fi
    plutil -lint -s "${c}/Info.plist" || return 1
    # macOS only loads a widget that is sandboxed.
    codesign --force --sign "${W_SIGN:--}" --entitlements "${W_WORK}/widget.entitlements" "${appex}" || return 1
    rm -rf "${into}/${W_MODULE}.appex"
    mkdir -p "${into}"
    cp -R "${appex}" "${into}/" || { rm -rf "${into}/${W_MODULE}.appex"; return 1; }
    # Left here it would be a second widget of the same name to macOS.
    rm -rf "${appex}"
    echo "[widget] built -> ${into}/${W_MODULE}.appex"
}

widget_plist() {
    cat <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>${W_ID}</string>
<key>CFBundleName</key><string>${W_MODULE}</string>
<key>CFBundleDisplayName</key><string>${W_NAME}</string>
<key>CFBundleExecutable</key><string>${W_MODULE}</string>
<key>CFBundlePackageType</key><string>XPC!</string>
<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
<key>CFBundleShortVersionString</key><string>${W_VERSION}</string>
<key>CFBundleVersion</key><string>${W_VERSION}</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>NSExtension</key><dict><key>NSExtensionPointIdentifier</key><string>com.apple.widgetkit-extension</string></dict>
</dict></plist>
EOF
}

widget_entitlements() {
    echo '<?xml version="1.0" encoding="UTF-8"?>'
    echo '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
    echo '<plist version="1.0"><dict><key>com.apple.security.app-sandbox</key><true/>'
    echo '<key>com.apple.security.temporary-exception.files.home-relative-path.read-only</key><array>'
    local r
    for r in "${W_READS[@]}"; do echo "<string>${r}</string>"; done
    echo '</array></dict></plist>'
}

# A button in a widget runs an App Intent, and macOS finds intents through a
# description Xcode writes while it builds. It is plain JSON, one record each.
widget_intents() {
    mkdir -p "$1"
    echo '{"toolsVersion":"27B52","version":"3.0"}' > "$1/version.json"
    {
        printf '{"actions":{'
        local i type title mangled sep=""
        for i in "${W_INTENTS[@]}"; do
            type="${i%%|*}"; title="${i#*|}"
            mangled="${#W_MODULE}${W_MODULE}${#type}${type}V"
            printf '%s"%s":{"assistantDefinedSchemaTraits":[],"assistantDefinedSchemas":[],"authenticationPolicy":0,' "${sep}" "${type}"
            printf '"availabilityAnnotations":{"LNPlatformNameMACOS":{"introducedVersion":"14.0"},"LNPlatformNameWildcard":{"introducedVersion":"*"}},'
            printf '"effectiveBundleIdentifiers":[],"fullyQualifiedTypeName":"%s.%s","identifier":"%s",' "${W_MODULE}" "${type}" "${type}"
            printf '"isAuthPolExplicit":false,"isDiscoverable":false,"mangledTypeName":"%s","mangledTypeNameByBundleIdentifier":{},' "${mangled}"
            printf '"mangledTypeNameByBundleIdentifierV2":{},"mangledTypeNameV2":"%s","openAppWhenRun":false,"outputFlags":0,"parameters":[],' "${mangled}"
            printf '"presentationStyle":0,"requiredCapabilities":[],"supportedModes":1,"systemProtocolMetadata":[],"systemProtocolMetadataV2":[],'
            printf '"systemProtocols":[],"title":{"alternatives":[],"key":"%s"},"typeSpecificMetadata":[],' "${title}"
            printf '"visibilityMetadata":{"assistantOnly":false,"isDiscoverable":false}}'
            sep=","
        done
        printf '},"assistantEntities":[],"assistantIntentNegativePhrases":[],"assistantIntents":[],"autoShortcuts":[],"entities":{},"enums":[],'
        printf '"generator":{"name":"xcode-tools","version":"27B52"},"negativePhrases":[],"queries":{},"shortcutTileColor":14,"version":1}\n'
    } > "$1/extract.actionsdata"
    plutil -convert json -o /dev/null "$1/extract.actionsdata"
}
