//! Translate the built-in shaders once. Embed DXBC where fxc is available.
//! Cross builds and hosts without the SDK can defer compilation to Windows.
#[path = "src/hlsl.rs"]
mod hlsl;
use std::{env, path::PathBuf, process::Command};

fn compiler() -> PathBuf {
    if let Some(path) = env::var_os("KUI_DX11_FXC") {
        return path.into();
    }
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let exe = PathBuf::from(arch).join("fxc.exe");
    if let Some(root) = env::var_os("WindowsSdkVerBinPath") {
        let path = PathBuf::from(root).join(&exe);
        if path.is_file() {
            return path;
        }
    }
    let sdk = env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .map(|root| root.join("Windows Kits/10/bin"));
    sdk.and_then(|root| std::fs::read_dir(root).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|d| d.path().join(&exe))
        .filter(|p| p.is_file())
        .max()
        .unwrap_or_else(|| "fxc.exe".into())
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(kui_runtime_hlsl)");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/hlsl.rs");
    for key in ["KUI_DX11_FXC", "WindowsSdkVerBinPath", "ProgramFiles(x86)"] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let fxc = compiler();
    let mut runtime = false;
    for (prefix, wgsl) in [
        ("quads", kui_core::gpu::shader(true)),
        ("blur", kui_core::gpu::backdrop::SHADER.to_owned()),
        ("ground", kui_core::gpu::GROUND_SHADER.to_owned()),
    ] {
        let shader = hlsl::translate(&wgsl).expect("translate Kui shader");
        let path = dir.join(format!("{prefix}.hlsl"));
        std::fs::write(&path, shader.text).unwrap();
        for (entry, name) in shader.entries {
            if entry == "fs_blit" {
                continue;
            } // D3D11 copies the region directly from the back buffer.
            let profile = if entry.starts_with("vs") {
                "vs_5_0"
            } else {
                "ps_5_0"
            };
            let id = format!("{prefix}_{entry}");
            println!("cargo:rustc-env=KUI_HLSL_{id}={name}");
            if runtime {
                continue;
            }
            let status = Command::new(&fxc)
                .args(["/nologo", "/O3", "/T", profile, "/E", &name, "/Fo"])
                .arg(dir.join(format!("{id}.cso")))
                .arg(&path)
                .status();
            match status {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    runtime = true;
                    println!("cargo:rustc-cfg=kui_runtime_hlsl");
                    println!("cargo:warning=fxc.exe not found, compiling D3D11 shaders at runtime");
                }
                Ok(status) if status.success() => {}
                result => panic!("failed to compile {id} using {}: {result:?}", fxc.display()),
            }
        }
    }
}
