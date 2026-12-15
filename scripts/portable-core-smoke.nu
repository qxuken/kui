#!/usr/bin/env nu
# Requires the pinned Rust toolchain, its wasm32-unknown-unknown target, and Node.

const ROOT = (path self | path dirname | path dirname)

use rustc-deps.nu

def build-core [target_args: list<string>] {
    ^cargo build --locked -p kui-core --lib ...$target_args --message-format=json-render-diagnostics
        | rustc-deps kui_core | lines
}

def main [] {
    cd $ROOT
    let target = "wasm32-unknown-unknown"
    let work = "target/portable-core-smoke"
    let native = if $nu.os-info.name == "windows" { $"($work)/smoke.exe" } else { $"($work)/smoke" }
    let wasm = $"($work)/smoke.wasm"
    mkdir $work

    let native_deps = (build-core [])
    ^rustc --edition=2024 ...$native_deps scripts/portable-core-smoke.rs -o $native
    let expected = (^$native | str trim)

    let wasm_deps = (build-core ["--target" $target])
    ^rustc --edition=2024 --target $target --crate-type cdylib ...$wasm_deps scripts/portable-core-smoke.rs -o $wasm
    let actual = (^node -e 'const fs = require("node:fs"); const mod = new WebAssembly.Module(fs.readFileSync(process.argv[1])); console.log(new WebAssembly.Instance(mod).exports.portable_core_smoke());' $wasm | str trim)

    if $expected != $actual {
        error make {msg: $"Native output ($expected) differs from Wasm output ($actual)"}
    }
    print $"Portable core produced ($actual) on both targets"
}
