#!/bin/sh
# Usage from the checkout root: sh scripts/startup-cost.sh [font-dir [family]]
set -eu
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/startup-cost}"
out="$CARGO_TARGET_DIR/release"
mkdir -p "$out"
cargo build --locked --release --no-default-features -p kui-native --message-format=json-render-diagnostics >"$out/startup-build.jsonl"
nu --stdin scripts/rustc-deps.nu kui_native <"$out/startup-build.jsonl" >"$out/startup.args"
rustc --edition=2024 -C opt-level=3 "@$out/startup.args" scripts/startup-cost.rs -o "$out/startup-cost"
printf 'revision %s, %s, %s\n' "$(git describe --always --dirty --exclude "*")" "$(rustc --version)" "$(date -u +%FT%TZ)"
echo 'session_us core_us bundle_us frame_us total_us added_faces families quads'
for run in 1 2 3 4 5 6 7 8 9 10; do
    "$out/startup-cost" "$@"
done
