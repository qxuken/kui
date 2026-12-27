use super::*;
use crate::platform;
use regex_lite::Regex;

pub(super) fn pack(opts: Options) -> Result<()> {
    let mut built = false;
    let mut image = None;
    fs::create_dir_all(PACK)?;
    for &p in opts.platforms.selected()? {
        let native = Some(p) == Platform::host();
        if !native {
            if p == DarwinArm64 {
                eprintln!("skip darwin-arm64: requires Apple SDK on a Mac");
                continue;
            }
            if p == Win32X64 && !opts.accept_msvc_license {
                eprintln!("skip win32-x64: requires --accept-msvc-license");
                continue;
            }
            if cmd("docker").arg("info").text().is_err() {
                eprintln!("skip {}: needs Docker", p.name());
                continue;
            }
            if image.is_none() {
                image = Some(build_image()?);
            }
        }
        let zig = matches!(p, LinuxX64 | LinuxArm64) && (!native || opts.zig);
        let triple = p.triple();
        let target_arg = p.build_target(zig);
        let mut build = if native {
            if zig { cmd("cargo-zigbuild") } else { cargo() }
        } else {
            let mut docker = container()?;
            docker
                .arg("-v")
                .arg(format!("{}:/src:ro", env::current_dir()?.display()))
                .args([
                    "-v",
                    "kui-pack-xwin:/xwin",
                    "-e",
                    "CARGO_TARGET_DIR=/target",
                    "-e",
                    "CARGO_PROFILE_RELEASE_STRIP=debuginfo",
                    "-e",
                    "XWIN_CACHE_DIR=/xwin",
                    "-e",
                    "CARGO_BUILD_JOBS=4",
                ]);
            if zig {
                let arch = triple.replace("-unknown", "");
                for pair in ["PKG_CONFIG_PATH", "PKG_CONFIG_LIBDIR"] {
                    docker
                        .arg("-e")
                        .arg(format!("{pair}=/usr/lib/{arch}/pkgconfig"));
                }
                docker.args(["-e", "PKG_CONFIG_ALLOW_CROSS=1"]);
            }
            docker.args(["-w", "/src", image.as_ref().unwrap()]);
            if zig {
                docker.arg("cargo-zigbuild");
            } else {
                docker.args(["cargo", "xwin"]);
            }
            docker
        };
        println!("Building {target_arg}");
        build.env("CARGO_PROFILE_RELEASE_STRIP", "debuginfo").args([
            "rustc",
            "-p",
            "kui-ffi",
            "--lib",
            "--release",
            "--locked",
            "--target",
            &target_arg,
        ]);
        if opts.no_runner {
            build.args(["--no-default-features", "--features", "access"]);
        }
        let output = build
            .args([
                "--crate-type",
                "cdylib,staticlib",
                "--",
                "--print",
                "native-static-libs",
            ])
            .output()?;
        let log = String::from_utf8_lossy(&output.stderr);
        ensure!(output.status.success(), "build failed for {triple}:\n{log}");
        let log = Regex::new(r"\x1b\[[0-9;]*m")?.replace_all(&log, "");
        let link = log
            .lines()
            .find_map(|l| l.split_once("native-static-libs:"))
            .map_or("", |(_, s)| s.trim());
        let tmp = tempfile::tempdir_in(PACK)?;
        let dir = tmp.path().join("lib");
        fs::create_dir(&dir)?;
        let how = if native {
            let release = target()?.join(triple).join("release");
            for lib in libraries(p) {
                copy_into(release.join(lib), &dir)?;
            }
            if p == Win32X64 {
                imports(link, &dir)?;
            }
            if zig {
                "native, cargo-zigbuild"
            } else {
                "native, cargo"
            }
        } else {
            extract(image.as_ref().unwrap(), p, link, &dir)?;
            if zig {
                "docker, zigbuild"
            } else {
                "docker, xwin"
            }
        };
        let toolchain = if native {
            cmd("rustc").arg("--version").text()?
        } else {
            cmd("docker")
                .args(["run", "--rm", image.as_ref().unwrap(), "rustc", "--version"])
                .text()?
        };
        let include = tmp.path().join("include");
        fs::create_dir(&include)?;
        for file in ["kui.h", "kui_glfw.h", "kui_sdl3.h", "kui_wgpu.h"] {
            fs::write(
                include.join(file),
                read(format!("crates/kui-ffi/include/{file}"))?.replace("\r\n", "\n"),
            )?;
        }
        let header = read(include.join("kui.h"))?;
        let abi = Regex::new(r"#define KUI_ABI_VERSION ([0-9]+)u")?
            .captures(&header)
            .context("KUI_ABI_VERSION")?;
        let features = if opts.no_runner {
            "access (no runner)"
        } else {
            "default features (with the runner)"
        };
        let mut info = format!(
            "kui-ffi {VERSION}, {}\ntarget: {triple}\nbuilt: {how}\nfeatures: {features}\ntoolchain: {toolchain}\nABI: {}; a host checks kui_abi_version against it\n",
            p.name(),
            &abi[1]
        );
        if dir.join("libkui_ffi.so").exists()
            && let Ok(symbols) = cmd("objdump")
                .arg("-T")
                .arg(dir.join("libkui_ffi.so"))
                .text()
            && let Some(version) = Regex::new(r"GLIBC_([0-9.]+)")?
                .captures_iter(&symbols)
                .map(|m| m[1].to_string())
                .max_by_key(|v| {
                    v.split('.')
                        .filter_map(|n| n.parse::<u32>().ok())
                        .collect::<Vec<_>>()
                })
        {
            info += &format!("glibc: {version} or newer\n");
        }
        fs::write(tmp.path().join("BUILD.txt"), info)?;
        fs::write(
            tmp.path().join("link.txt"),
            format!(
                "# Native libraries required by {}. Bundled Windows import libraries are in lib/.\n{link}\n",
                libraries(p).last().unwrap()
            ),
        )?;
        let name = p.ffi_pack(opts.no_runner);
        let dest = Path::new(PACK).join(&name);
        if dest.exists() {
            fs::remove_dir_all(&dest)?;
        }
        fs::rename(tmp.path(), dest)?;
        platform::archive(
            Path::new(PACK),
            &[&name],
            &Path::new(PACK).join(format!("{name}.tar.gz")),
        )?;
        built = true;
    }
    ensure!(built, "nothing to build");
    platform::sums(Path::new(PACK), &format!("kui-pack-{VERSION}-"))
}

fn import_files(link: &str) -> impl Iterator<Item = &str> {
    link.split_whitespace().filter(|s| {
        s.strip_prefix("windows.")
            .and_then(|suffix| suffix.strip_suffix(".lib"))
            .is_some_and(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '.'))
    })
}

fn versions() -> Result<Vec<String>> {
    Ok(manifest("Cargo.lock")?["package"]
        .as_array()
        .context("lockfile packages")?
        .iter()
        .filter(|p| p["name"].as_str() == Some("windows_x86_64_msvc"))
        .filter_map(|p| p["version"].as_str().map(String::from))
        .collect())
}

fn imports(link: &str, dir: &Path) -> Result<()> {
    let cargo_home = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|h| h.join(".cargo")))
        .context("cargo home")?;
    let roots = files(cargo_home.join("registry/src"))?;
    let versions = versions()?;
    for name in import_files(link) {
        let src = roots
            .iter()
            .flat_map(|root| {
                versions
                    .iter()
                    .map(move |v| root.join(format!("windows_x86_64_msvc-{v}/lib/{name}")))
            })
            .find(|p| p.is_file())
            .with_context(|| format!("missing pinned {name}"))?;
        copy_into(src, dir)?;
    }
    Ok(())
}

fn build_image() -> Result<String> {
    let rust = cmd("rustc").arg("--version").text()?;
    let rust = rust.split_whitespace().nth(1).context("rustc version")?;
    let mise = manifest("mise.toml")?;
    let zb = mise["tools"]["cargo-zigbuild"]
        .as_str()
        .context("cargo-zigbuild pin")?;
    let zig = mise["tools"]["zig"].as_str().context("zig pin")?;
    let xwin = "0.23.1";
    let image = format!("kui-pack-ffi:zb{zb}-zig{zig}-xwin{xwin}-rust{rust}");
    if cmd("docker")
        .args(["image", "inspect", &image])
        .text()
        .is_err()
    {
        let mut docker = cmd("docker");
        docker.args(["build", "--pull", "-t", &image]);
        for (key, val) in [
            ("RUST_VERSION", rust),
            ("CARGO_ZIGBUILD_VERSION", zb),
            ("ZIGLANG_VERSION", zig),
            ("CARGO_XWIN_VERSION", xwin),
        ] {
            docker.arg("--build-arg").arg(format!("{key}={val}"));
        }
        docker.arg("xtask/templates").run()?;
    }
    Ok(image)
}

fn container() -> Result<Command> {
    let id = platform::digest(env::current_dir()?.to_string_lossy().as_bytes())?;
    let mut c = cmd("docker");
    c.args([
        "run",
        "--rm",
        "-v",
        &format!("kui-pack-target-{}:/target", &id[..10]),
        "-v",
        "kui-pack-registry:/usr/local/cargo/registry",
    ]);
    Ok(c)
}

fn extract(image: &str, p: Platform, link: &str, dir: &Path) -> Result<()> {
    let mut script = String::new();
    for file in libraries(p) {
        script += &format!("cp /target/{}/release/{file} /out/ && ", p.triple());
    }
    for name in import_files(link) {
        let sources = versions()?
            .iter()
            .map(|v| {
                format!(
                    "cp /usr/local/cargo/registry/src/*/windows_x86_64_msvc-{v}/lib/{name} /out/"
                )
            })
            .collect::<Vec<_>>();
        ensure!(!sources.is_empty(), "missing pinned {name}");
        script += &format!("( {} ) && ", sources.join(" || "));
    }
    script += "true";
    if !cfg!(windows) {
        script += &format!(
            " && chown -R {}:{} /out",
            cmd("id").arg("-u").text()?,
            cmd("id").arg("-g").text()?
        );
    }
    container()?
        .arg("-v")
        .arg(format!("{}:/out", std::path::absolute(dir)?.display()))
        .args([image, "sh", "-c", &script])
        .run()
}
