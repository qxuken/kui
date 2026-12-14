#!/bin/sh
# From the checkout root. Build and replay in microseconds, access in nanoseconds.
set -eu
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/frame-cost}" CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
cargo build --locked -p kui-core --release
out=$CARGO_TARGET_DIR/release
rustc --edition=2024 -C opt-level=3 -L dependency="$out/deps" \
    --extern kui_core="$out/libkui_core.rlib" scripts/frame-cost.rs -o "$out/frame-cost"
printf 'revision %s, %s, %s\n' "$(git rev-parse --short HEAD)" "$(rustc --version)" "$(date -u +%FT%TZ)"
for run in 1 2 3; do
    printf 'run %s\n' "$run"
    "$out/frame-cost"
done
