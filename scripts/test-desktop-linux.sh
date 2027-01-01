#!/usr/bin/env bash
# Run only inside a fresh Xvfb display. Drive the installed .desktop entry
# through GIO, without changing the caller's default URL handler or profiles.
set -euo pipefail
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
export XDG_DATA_HOME="$root/data with spaces" XDG_CONFIG_HOME="$root/config"
export KUI_SESSION_DIR="$root/sessions"
# Old binaries can return success with generic --help output.
printf '%s\n' '#!/bin/sh' 'echo "Usage: kui"' > "$root/old-runner"
chmod +x "$root/old-runner"
if python3 scripts/pack-desktop.py linux-x64 "$root/old-runner" --out "$root" 2>"$root/log"; then
    exit 1
fi
grep -q 'runner does not support document sessions' "$root/log"
tar -xzf "$1" -C "$root"
"$root/Kui/install.sh"
entry="$XDG_DATA_HOME/applications/dev.qxuken.kui-url.desktop"
gio launch "$entry" 'kui://127.0.0.1:43965'
# A valid private link opens the Desktop form, without enrolling or dialing.
timeout 60s xdotool search --sync --onlyvisible --name 'Kui'
test ! -e "$KUI_SESSION_DIR"
"$XDG_DATA_HOME/dev.qxuken.kui/install.sh" --uninstall
