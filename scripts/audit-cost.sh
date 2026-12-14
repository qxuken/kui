#!/bin/sh
set -eu
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/audit-cost}" CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
cargo build --locked --release -p kui-core
out=$CARGO_TARGET_DIR/release
rustc --edition=2024 -C opt-level=3 -L dependency="$out/deps" \
    --extern kui_core="$out/libkui_core.rlib" scripts/audit-cost.rs -o "$out/audit-cost"
printf 'revision %s, %s, %s\n' "$(git rev-parse --short HEAD)" "$(rustc --version)" "$(date -u +%FT%TZ)"
for run in 1 2 3 4 5; do
    printf 'run %s\n' "$run"
    "$out/audit-cost"
done
