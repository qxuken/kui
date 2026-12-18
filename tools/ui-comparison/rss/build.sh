#!/bin/bash
# Compile diagnostic copies against the existing release artifacts on macOS.
# Run from tools/ui-comparison. Pass a fresh temporary path as the argument.
set -eu
out=${1:?Pass a new temporary directory}
mkdir -p "$out"
cp scene.rs samples.rs "$out/"
cc -O2 -c rss/pages.c -o "$out/pages.o"
for app in kui gpui; do
    mkdir -p "$out/$app/src"
    sed '/^fn main() .*{/a\
    unsafe extern "C" { fn begin_profile(); }\
    unsafe { begin_profile(); }
' "$app/src/main.rs" > "$out/$app/src/main.rs"
    grep -q 'fn begin_profile()' "$out/$app/src/main.rs"
    lib="$app/target/release/build"
    args=()
    for dep in "$lib"/*/*/out; do
        args+=("-L" "dependency=$dep")
    done
    if [ "$app" = kui ]; then
        packages=(kui_native)
    else
        packages=(gpui gpui_platform)
    fi
    for crate in "${packages[@]}"; do
        name="$crate"
        if [ "$name" = kui_native ]; then name=kui-native; fi
        latest=$(ls -t "$lib"/"$name"/*/out/lib"$crate"-*.rlib | head -1)
        test -f "$latest"
        args+=("--extern" "$crate=$latest")
    done
    rustc --edition 2024 -C opt-level=3 --crate-name "probe_$app" "${args[@]}" \
        -C "link-arg=$out/pages.o" -o "$out/probe-$app" "$out/$app/src/main.rs"
done
