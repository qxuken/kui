#!/bin/bash
# Run from tools/ui-comparison after building the standard release Kui probe.
# AppKit needs a main thread, not the usual Rust test worker thread.
set -euo pipefail
out=${1:?Pass a temporary directory}
mkdir -p "$out"
cat ../../crates/kui-native/src/macos_menu.rs menu/check.rs > "$out/menu.rs"
lib=${2:-kui/target/release}/build
args=()
for dep in "$lib"/*/*/out; do
    args+=("-L" "dependency=$dep")
done
for dep in kui-core winit objc2 objc2-app-kit objc2-foundation; do
    name=${dep//-/_}
    # winit and Kui may require different versions of the objc2 crates.
    for archive in $(ls -t "$lib/$dep"/*/out/lib"${name}"-*.rlib); do
        case "$dep" in
            objc2) grep -q '/objc2-0\.6\.' "$(dirname "$archive")"/objc2-*.d || continue ;;
            objc2-*) grep -q "/$dep-0\.3\." "$(dirname "$archive")"/"$name"-*.d || continue ;;
        esac
        args+=("--extern" "$name=$archive")
        break
    done
done
rustc --edition 2024 -O "${args[@]}" -o "$out/menu-check" "$out/menu.rs"
"$out/menu-check"
