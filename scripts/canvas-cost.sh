#!/bin/sh
# CPU-only comparison for the canvas design, run from the checkout root.
set -eu
out="${CARGO_TARGET_DIR:-target}/release"
mkdir -p "$out"
cargo build --locked --release --lib -p kui-lua --message-format=json-render-diagnostics > "$out/canvas-build.jsonl"
nu --stdin scripts/rustc-deps.nu kui_core kui_lua < "$out/canvas-build.jsonl" > "$out/canvas.args"
rustc --edition=2024 -O "@$out/canvas.args" scripts/canvas-cost.rs -o "$out/canvas-cost"
for run in 1 2 3; do
    printf 'run %s\n' "$run"
    "$out/canvas-cost"
done
