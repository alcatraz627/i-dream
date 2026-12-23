#!/bin/bash
# Sign an app so macOS knows it as the same app after an update, and keeps the
# permissions a person gave it. Source this in an app's build.sh, build the
# widget, then: app_sign "<path to .app>" [codesign options for the ad hoc case]
#
# Uses our own certificate (the kit's scripts/signing-cert.sh makes it). On a Mac
# without it the app is signed ad hoc, which runs the same but asks again.

APP_IDENTITY_NAME="Alcatraz627 Apps"
# By its fingerprint, and without -v: a self-made certificate is not "valid" to
# macOS until someone marks it trusted, and signing does not need that.
APP_IDENTITY="$(security find-identity -p codesigning 2>/dev/null |
    awk -v name="\"${APP_IDENTITY_NAME}\"" 'index($0, name) { print $2; exit }')"
APP_IDENTITY="${APP_IDENTITY:--}"
export W_SIGN="${APP_IDENTITY}"   # the widget inside is signed the same way

app_sign() {
    local app="$1"
    shift
    if [[ "${APP_IDENTITY}" == "-" ]]; then
        codesign --force --sign - "$@" "${app}" || return 1
        echo "[sign] ad hoc: macOS will ask for permissions again after this build"
    else
        codesign --force --sign "${APP_IDENTITY}" "${app}" || return 1
        echo "[sign] signed as ${APP_IDENTITY_NAME}"
    fi
}
