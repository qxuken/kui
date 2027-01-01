#!/bin/sh
# Per-user install. Run from the extracted release directory.
set -eu
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
app=$data/dev.qxuken.kui
entry=$data/applications/dev.qxuken.kui.desktop
link=$data/applications/dev.qxuken.kui-url.desktop
types=$data/mime/packages/dev.qxuken.kui.xml
icon=$data/icons/hicolor/256x256/apps/dev.qxuken.kui.png

case "${1:-}" in
  --uninstall)
    rm -f "$app/kui-desktop" "$app/install.sh" "$entry" "$link" "$types" "$icon"
    rmdir "$app" 2>/dev/null || true
    ;;
  "")
    cd "$(dirname "$0")"
    mkdir -p "$app" "$(dirname "$entry")" "$(dirname "$types")" "$(dirname "$icon")"
    install -m 755 kui-desktop "$app/kui-desktop"
    install -m 644 kui.png "$icon"
    install -m 644 kui.xml "$types"
    # Inside a quoted Exec argument the desktop parser unescapes twice.
    exe=$(printf '%s' "$app/kui-desktop" | sed 's/[\\"$`]/\\&/g;s/\\/\\\\/g;s/%/%%/g')
    cat > "$entry" <<EOF
[Desktop Entry]
Type=Application
Name=Kui
Comment=Inspect performance traces and launch Kui apps
Exec="$exe" %f
Icon=dev.qxuken.kui
Terminal=false
Categories=Development;Profiling;
MimeType=application/x-kuitrace;application/x-kui;
EOF
    # Keep local file opens on %f. The scheme handler accepts one URL only.
    cat > "$link" <<EOF
[Desktop Entry]
Type=Application
Name=Kui
NoDisplay=true
Exec="$exe" --open-url %u
Icon=dev.qxuken.kui
Terminal=false
MimeType=x-scheme-handler/kui;
EOF
    install -m 755 install.sh "$app/install.sh"
    echo "Installed Kui. To remove, run \"$app/install.sh\" --uninstall"
    ;;
  *) echo "usage: install.sh [--uninstall]" >&2; exit 2 ;;
esac
if command -v update-mime-database >/dev/null; then update-mime-database "$data/mime"; fi
if command -v update-desktop-database >/dev/null; then update-desktop-database "$data/applications"; fi
