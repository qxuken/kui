#!/bin/sh
# Optional argument compares a compatible renderer revision on the same device.
set -eu
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/render-cost}" CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
out="$CARGO_TARGET_DIR/release"
mkdir -p "$out"
cargo build --locked --release -p kui-core -p kui-wgpu -p pollster \
    --message-format=json-render-diagnostics >"$out/render-build.jsonl"
baseline=${1:-}
set -- --edition=2024 -C opt-level=3 -C codegen-units=1 -L dependency="$out/deps" \
    --extern kui_core="$out/libkui_core.rlib" --extern pollster="$out/libpollster.rlib"
if [ -n "$baseline" ]; then
    rev=$(git rev-parse --verify "$baseline^{commit}")
    echo "baseline $rev, columns: submit_before submit_after total_before total_after (us)"
    src="$out/render-$rev"
    mkdir -p "$src"
    git archive -o "$src/source.tar" "$rev" crates/kui-wgpu/src
    tar -xf "$src/source.tar" -C "$src"
    # Select the artifacts Cargo actually used, even after feature changes.
    python3 - "$out/render-build.jsonl" >"$src/deps.args" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    artifact = json.loads(line)
    if artifact["reason"] != "compiler-artifact":
        continue
    name = artifact["target"]["name"]
    if name in {"bytemuck", "wgpu", "objc2", "objc2_metal", "objc2_quartz_core", "windows"}:
        for path in artifact["filenames"]:
            if path.endswith(".rlib"):
                print(f"--extern={name}={path}")
PY
    rustc "$@" "@$src/deps.args" --crate-type=rlib --crate-name old_renderer \
        "$src/crates/kui-wgpu/src/lib.rs" -o "$src/libold_renderer.rlib"
    set -- "$@" --cfg compare --extern old_renderer="$src/libold_renderer.rlib"
fi
rustc "$@" --extern kui_wgpu="$out/libkui_wgpu.rlib" scripts/render-cost.rs -o "$out/render-cost"
printf 'revision %s, %s, %s\n' "$(git rev-parse --short HEAD)" "$(rustc --version)" "$(date -u +%FT%TZ)"
for run in 1 2 3; do
    printf 'run %s\n' "$run"
    "$out/render-cost"
done
