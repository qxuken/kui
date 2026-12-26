#!/usr/bin/env bash
# Sign the runner and app, then build and sign the image containing the stapled app.
# Credentials live only in a temporary keychain, removed on success or failure.
set -euo pipefail
set +x
trap 'echo "Signing failed at line $LINENO (exit $?)." >&2' ERR

if [[ $# != 3 && !( $# == 4 && $4 == --ad-hoc ) ]]; then
    echo 'usage: sign-macos-runner.sh RUNNER VOLUME OUTPUT.dmg [--ad-hoc]' >&2
    exit 2
fi
binary=$1
volume=$2
app="$volume/Kui.app"
dmg=$3
entitlements="$(dirname "$0")/../packaging/desktop/audio-input.plist"
[[ -f "$binary" && -d "$app" ]] || { echo "Missing runner or Kui.app" >&2; exit 1; }

create_image() {
    codesign --verify --strict --verbose=2 "$app"
    hdiutil create -format UDZO -volname Kui -srcfolder "$volume" "$dmg"
}

# Only an explicit local build may skip Developer ID and notarization.
if [[ ${4:-} == --ad-hoc ]]; then
    codesign --force --sign - --entitlements "$entitlements" "$app"
    create_image
    hdiutil verify "$dmg"
    exit 0
fi

for name in MACOS_CERTIFICATE_P12 MACOS_CERTIFICATE_PASSWORD \
    MACOS_SIGN_IDENTITY APPLE_ID APPLE_TEAM_ID APPLE_APP_PASSWORD; do
    if [[ -z "${!name:-}" ]]; then
        echo "Missing required secret: $name" >&2
        exit 1
    fi
done
if [[ "$MACOS_SIGN_IDENTITY" != "Developer ID Application: "* ]]; then
    echo 'MACOS_SIGN_IDENTITY must name a Developer ID Application certificate.' >&2
    exit 1
fi
: "${RUNNER_TEMP:?RUNNER_TEMP must name the runner temporary directory}"
umask 077
work_dir=$(mktemp -d "$RUNNER_TEMP/kui-signing.XXXXXX")
keychain="$work_dir/signing.keychain-db"
original_keychains=()
while IFS= read -r path; do
    original_keychains+=("$path")
done < <(security list-keychains -d user | sed -E 's/^[[:space:]]*"//; s/"[[:space:]]*$//')
cleanup() {
    security list-keychains -d user -s "${original_keychains[@]}" >/dev/null 2>&1 || true
    security delete-keychain "$keychain" >/dev/null 2>&1 || true
    rm -rf "$work_dir"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
keychain_password=$(openssl rand -hex 32)
printf '%s' "$MACOS_CERTIFICATE_P12" | base64 --decode > "$work_dir/certificate.p12"
security create-keychain -p "$keychain_password" "$keychain"
security set-keychain-settings -lut 10800 "$keychain"
security unlock-keychain -p "$keychain_password" "$keychain"
security import "$work_dir/certificate.p12" -k "$keychain" \
    -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign >/dev/null
security set-key-partition-list -S apple-tool:,apple:,codesign: -s \
    -k "$keychain_password" "$keychain" >/dev/null
rm "$work_dir/certificate.p12"

# codesign's identity/key lookup still needs the keychain in the user search
# list, even with --keychain. Keep the defaults for certificate-chain lookup.
security list-keychains -d user -s "$keychain" "${original_keychains[@]}"
sign=(codesign --force --sign "$MACOS_SIGN_IDENTITY" --keychain "$keychain" --timestamp)
"${sign[@]}" --identifier dev.qxuken.kui --options runtime --entitlements "$entitlements" "$binary"
"${sign[@]}" --options runtime --entitlements "$entitlements" "$app"
codesign --verify --strict --verbose=2 "$binary"
codesign --verify --strict --verbose=2 "$app"

# Store Apple's credentials in the disposable keychain, not the login keychain.
xcrun notarytool store-credentials kui-release --keychain "$keychain" \
    --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
    --password "$APPLE_APP_PASSWORD"
diagnostics="$RUNNER_TEMP/kui-notarization"
mkdir -p "$diagnostics"
notarize() {
    local file=$1 prefix=$2 submit_exit=0 submission_id
    local response="$diagnostics/$prefix-submission.json"
    local credentials=(--keychain "$keychain" --keychain-profile kui-release)
    xcrun notarytool submit "$file" "${credentials[@]}" --wait --timeout 60m \
        --output-format json > "$response" || submit_exit=$?
    cat "$response"
    # Fetch the corresponding log on rejection, or after a timeout with an ID.
    if submission_id=$(python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])' < "$response"); then
        xcrun notarytool log "$submission_id" "${credentials[@]}" "$diagnostics/$prefix-log.json" || true
    fi
    if [[ "$submit_exit" != 0 ]]; then
        return "$submit_exit"
    fi
    python3 - "$response" <<'PYTHON'
import json
import sys

with open(sys.argv[1]) as response:
    status = json.load(response).get("status")
if status != "Accepted":
    sys.exit(f"Notarization was not accepted: {status}; see {sys.argv[1]}")
PYTHON
}

# The CLI ships separately in release and npm archives. Its ticket stays
# online. Staple the app before creating the read-only distribution image.
mkdir "$work_dir/submission"
cp "$binary" "$work_dir/submission/kui"
ditto "$app" "$work_dir/submission/Kui.app"
ditto -c -k "$work_dir/submission" "$work_dir/kui.zip"
notarize "$work_dir/kui.zip" runner-app
xcrun stapler staple "$app"
xcrun stapler validate "$app"
create_image
"${sign[@]}" --identifier dev.qxuken.kui.desktop.dmg "$dmg"
notarize "$dmg" dmg
xcrun stapler staple "$dmg"
xcrun stapler validate "$dmg"
codesign --verify --strict --verbose=2 "$dmg"
hdiutil verify "$dmg"
spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
