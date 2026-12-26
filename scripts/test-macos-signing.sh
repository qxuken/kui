#!/usr/bin/env bash
# Exercise both signing submissions without a Rust build or a release.
set -euo pipefail
work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/kui-probe.XXXXXX")
mount="$work/mounted"
cleanup() {
    if [[ -d "$mount/Kui.app" ]]; then
        hdiutil detach "$mount" || return 1
    fi
    rm -rf "$work"
}
trap cleanup EXIT
app="$work/volume/Kui.app"
mkdir -p "$app/Contents/MacOS"
printf 'int main(void) { return 0; }\n' | clang -x c - -o "$work/kui"
cp "$work/kui" "$app/Contents/MacOS/kui-desktop"
cat > "$app/Contents/Info.plist" <<'PLIST'
<plist version="1.0"><dict>
    <key>CFBundleIdentifier</key><string>dev.qxuken.kui.desktop.probe</string>
    <key>CFBundleExecutable</key><string>kui-desktop</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleVersion</key><string>1</string>
</dict></plist>
PLIST

dmg="$work/Kui.dmg"
bash "$(dirname "$0")/sign-macos-runner.sh" "$work/kui" "$work/volume" "$dmg" "$@"
"$work/kui"
hdiutil attach -readonly -nobrowse -mountpoint "$mount" "$dmg"
codesign --verify --strict "$mount/Kui.app"
codesign --display --entitlements - --xml "$mount/Kui.app" > "$work/entitlements.plist"
[[ $(/usr/libexec/PlistBuddy -c 'Print :com.apple.security.device.audio-input' "$work/entitlements.plist") == true ]]
if [[ ${1:-} != --ad-hoc ]]; then
    xcrun stapler validate "$mount/Kui.app"
    xcrun stapler validate "$dmg"
fi
"$mount/Kui.app/Contents/MacOS/kui-desktop"
