use std::{env, fs, path::PathBuf};

fn main() {
    napi_build::setup();

    // napi-rs derives the TypeScript signature of every `#[napi]` item from
    // the Rust one and writes it out — but only when NAPI_TYPE_DEF_TMP_FOLDER
    // names a directory (`@napi-rs/cli` normally sets it; this repo has no
    // CLI, only cargo). Ordinary builds write to a known location for
    // npm run gen. xtask uses a fresh directory shared with gen-types.mjs
    // because napi appends and other builds can write at the same time.
    println!("cargo::rerun-if-env-changed=KUI_NAPI_DEFS");
    let dir = env::var_os("KUI_NAPI_DEFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
                .join("../../target/napi-type-defs")
        });
    fs::create_dir_all(&dir).expect("failed to create the napi type-def directory");
    let dir = fs::canonicalize(&dir).unwrap_or(dir);
    println!(
        "cargo::rustc-env=NAPI_TYPE_DEF_TMP_FOLDER={}",
        dir.display()
    );
}
