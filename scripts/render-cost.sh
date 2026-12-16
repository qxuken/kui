#!/bin/sh
# Optional argument compares a compatible renderer revision on the same device.
set -eu
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/render-cost}" CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
out="$CARGO_TARGET_DIR/release"
mkdir -p "$out"
cargo build --locked --release -p kui-core -p kui-wgpu -p pollster \
    --message-format=json-render-diagnostics >"$out/render-build.jsonl"
baseline=${1:-}
nu --stdin scripts/rustc-deps.nu kui_core pollster kui_wgpu <"$out/render-build.jsonl" >"$out/render.args"
set -- --edition=2024 -C opt-level=3 -C codegen-units=1
if [ -n "$baseline" ]; then
    rev=$(git rev-parse --verify "$baseline^{commit}")
    echo "baseline $rev, columns: submit_before submit_after total_before total_after (us)"
    src="$out/render-$rev"
    mkdir -p "$src"
    git archive -o "$src/source.tar" "$rev" crates/kui-wgpu/src
    tar -xf "$src/source.tar" -C "$src"
    nu --stdin scripts/rustc-deps.nu kui_core pollster bytemuck wgpu objc2 objc2_metal objc2_quartz_core windows \
        <"$out/render-build.jsonl" >"$src/deps.args"
    rustc "$@" "@$src/deps.args" --crate-type=rlib --crate-name old_renderer \
        "$src/crates/kui-wgpu/src/lib.rs" -o "$src/libold_renderer.rlib"
    set -- "$@" --cfg compare --extern old_renderer="$src/libold_renderer.rlib"
fi
rustc "$@" "@$out/render.args" scripts/render-cost.rs -o "$out/render-cost"
printf 'revision %s, %s, %s\n' "$(git rev-parse --short HEAD)" "$(rustc --version)" "$(date -u +%FT%TZ)"
for run in 1 2 3; do
    printf 'run %s\n' "$run"
    "$out/render-cost"
done
