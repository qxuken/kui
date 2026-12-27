use crate::{common::*, platform};

const WASM: &str = "wasm32-unknown-unknown";
const WASI: &str = "wasm32-wasip1";
const PROFILE: &str = "web-release";

#[derive(clap::Args)]
pub struct Counter {
    #[arg(long, default_value_t = 8080)]
    port: u16,
    #[arg(long)]
    build_only: bool,
    #[arg(long)]
    out_dir: Option<PathBuf>,
    #[arg(long)]
    book: bool,
    #[arg(long)]
    svg: bool,
    #[arg(long)]
    devtools: bool,
    #[arg(long)]
    install_tools: bool,
}

struct Tools {
    target: PathBuf,
    optimizer: PathBuf,
    bindgen: PathBuf,
}

impl Tools {
    fn load(install: bool) -> Result<Self> {
        let target = target()?;
        let tools = target.join("web-tools");
        let lock = manifest("Cargo.lock")?;
        let version = lock["package"]
            .as_array()
            .context("lockfile packages")?
            .iter()
            .find(|p| p["name"].as_str() == Some("wasm-bindgen"))
            .and_then(|p| p["version"].as_str())
            .context("locked wasm-bindgen")?;
        if install {
            cmd("mise")
                .args(["install", "--locked", "binaryen"])
                .run()?;
            cmd("rustup").args(["target", "add", WASM, WASI]).run()?;
            cargo()
                .args(["install", "--locked", "--root"])
                .arg(&tools)
                .args(["--version", version, "wasm-bindgen-cli"])
                .run()?;
        }
        let optimizer = PathBuf::from(
            cmd("mise")
                .args(["which", "wasm-opt"])
                .text()
                .context("install Binaryen with --install-tools")?,
        );
        let actual = cmd(&optimizer).arg("--version").text()?;
        let mise = manifest("mise.toml")?;
        let pin = mise["tools"]["binaryen"]["version"]
            .as_str()
            .context("Binaryen pin")?;
        ensure!(
            actual
                .strip_prefix("wasm-opt version ")
                .and_then(|s| s.split_whitespace().next())
                == Some(pin),
            "expected Binaryen {pin}, found {actual}"
        );
        let name = executable("wasm-bindgen");
        let bindgen = std::iter::once(tools.join("bin"))
            .chain(env::split_paths(&env::var_os("PATH").unwrap_or_default()))
            .map(|dir| dir.join(&name))
            .find(|p| {
                p.is_file()
                    && cmd(p)
                        .arg("--version")
                        .text()
                        .is_ok_and(|s| s == format!("wasm-bindgen {version}"))
            })
            .with_context(|| {
                format!("wasm-bindgen {version} required. Rerun with --install-tools")
            })?;
        Ok(Self {
            target,
            optimizer,
            bindgen,
        })
    }

    fn optimize(&self, input: &Path, output: &Path) -> Result<()> {
        let parent = output.parent().context("output directory")?;
        fs::create_dir_all(parent)?;
        let tmp = tempfile::tempdir_in(parent)?;
        let wasm = tmp.path().join("module.wasm");
        cmd(&self.optimizer)
            .arg(input)
            .args(["-Oz", "--strip-debug", "--strip-producers", "-o"])
            .arg(&wasm)
            .text()?;
        fs::rename(wasm, output)?;
        Ok(())
    }

    fn bind(&self, input: &Path, out: &Path, name: &str) -> Result<()> {
        let parent = out.parent().context("site parent")?;
        fs::create_dir_all(parent)?;
        let tmp = tempfile::tempdir_in(parent)?;
        let stage = tmp.path();
        cmd(&self.bindgen)
            .args(["--target", "web", "--no-typescript", "--out-dir"])
            .arg(stage)
            .args(["--out-name", name])
            .arg(input)
            .run()?;
        let wasm = stage.join(format!("{name}_bg.wasm"));
        self.optimize(&wasm, &wasm)?;
        ensure!(
            stage.join(format!("{name}.js")).is_file(),
            "missing {name}.js"
        );
        copy(stage, out)
    }

    fn shim(&self, out: &Path) -> Result<()> {
        let tools = self.target.join("web-tools/book-lua");
        for name in ["package.json", "package-lock.json"] {
            copy_into(Path::new("examples/book-web").join(name), &tools)?;
        }
        npm()
            .args(["ci", "--ignore-scripts", "--no-audit", "--prefix"])
            .arg(&tools)
            .run()?;
        let wasi = tools.join("node_modules/@bjorn3/browser_wasi_shim");
        for file in files(wasi.join("dist"))? {
            if file.extension().is_some_and(|s| s == "js") {
                copy_into(file, out)?;
            }
        }
        for license in ["LICENSE-APACHE", "LICENSE-MIT"] {
            copy_into(wasi.join(license), out)?;
        }
        Ok(())
    }

    fn examples(&self, out: &Path, book: bool, mut features: Vec<&str>) -> Result<()> {
        let (package, selection, apps) = if book {
            for file in [
                "gallery.html",
                "gallery-effects.js",
                "gallery-audio.js",
                "gallery-popup.js",
                "OFL-KUIBookEmoji.txt",
            ] {
                copy_into(Path::new("examples/book-web").join(file), out)?;
            }
            (
                "kui-book-web",
                "--lib",
                vec![("gallery", "kui_book_web.wasm")],
            )
        } else {
            for file in ["index.html", "notes.html"] {
                copy_into(Path::new("examples/web").join(file), out)?;
            }
            (
                "kui-web",
                "--examples",
                vec![
                    ("counter", "examples/counter.wasm"),
                    ("notes", "examples/notes.wasm"),
                ],
            )
        };
        assets(out)?;
        let dir = self.target.join(WASM).join(PROFILE);
        for gpu in [false, true] {
            if gpu {
                features.push("rust-wgpu");
            }
            build(
                package,
                WASM,
                &[selection, "--features", &features.join(",")],
            )?;
            for &(app, file) in &apps {
                let source = dir.join(file);
                if gpu {
                    self.bind(&source, out, &format!("{app}-wgpu"))?;
                } else {
                    self.optimize(&source, &out.join(format!("{app}.wasm")))?;
                }
            }
        }
        Ok(())
    }

    fn runner(&self, archive: &Path, shim: Option<&Path>) -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let stage = tmp.path();
        let runtime = stage.join("kui");
        wasi("kui-web-lua")?;
        self.optimize(
            &self
                .target
                .join(WASI)
                .join(PROFILE)
                .join("kui_web_lua.wasm"),
            &runtime.join("runner.wasm"),
        )?;
        build(
            "kui-web",
            WASM,
            &[
                "--example",
                "packed_renderer",
                "--features",
                "rust-wgpu,packed-gpu",
            ],
        )?;
        self.bind(
            &self
                .target
                .join(WASM)
                .join(PROFILE)
                .join("examples/packed_renderer.wasm"),
            &runtime,
            "runner-gpu",
        )?;
        copy_into("crates/kui-web-lua/web/index.html", stage)?;
        for file in ["web-app.js", "filesystem.js", "packed-gpu.js"] {
            copy_into(Path::new("crates/kui-web-lua/web").join(file), &runtime)?;
        }
        assets(&runtime)?;
        copy("LICENSE", runtime.join("LICENSE-kui.txt"))?;
        if let Some(dir) = shim {
            copy(dir, runtime.join("wasi"))?;
        } else {
            self.shim(&runtime.join("wasi"))?;
        }
        fs::write(stage.join("runner-version.txt"), VERSION)?;
        platform::zip(stage, &["index.html", "runner-version.txt", "kui"], archive)
    }
}

fn assets(out: &Path) -> Result<()> {
    for file in [
        "examples/web/mount.js",
        "crates/kui-web/editor.js",
        "crates/kui-web/canvas.js",
        "crates/kui-web/fonts/OFL-NotoSansSymbols2.txt",
    ] {
        copy_into(file, out)?;
    }
    copy(
        "crates/kui-cli/assets/fonts/LICENSE",
        out.join("OFL-NotoSans.txt"),
    )
}

fn build(package: &str, triple: &str, args: &[&str]) -> Result<()> {
    let mut c = cargo();
    if triple == WASI
        && let Some(sdk) = env::var_os("WASI_SDK_PATH").filter(|p| !p.is_empty())
    {
        let sdk = std::path::absolute(sdk)?;
        let root = sdk.join("share/wasi-sysroot");
        c.env("CC_wasm32_wasip1", sdk.join("bin/clang"))
            .env("AR_wasm32_wasip1", sdk.join("bin/llvm-ar"))
            .env(
                "CFLAGS_wasm32_wasip1",
                format!("--sysroot={}", root.display()),
            )
            .env(
                "CARGO_TARGET_WASM32_WASIP1_RUSTFLAGS",
                format!("-Lnative={}", root.join("lib/wasm32-wasip1").display()),
            );
    }
    c.args([
        "build",
        "--locked",
        "--profile",
        PROFILE,
        "-p",
        package,
        "--target",
        triple,
    ])
    .args(args)
    .run()
}
pub fn wasi(package: &str) -> Result<()> {
    build(package, WASI, &["--lib"])
}

pub fn counter(opts: Counter) -> Result<()> {
    let tools = Tools::load(opts.install_tools)?;
    let out = std::path::absolute(
        opts.out_dir
            .unwrap_or_else(|| tools.target.join("web-counter")),
    )?;
    let mut extras = vec![];
    if opts.svg {
        extras.push("svg");
    }
    if opts.devtools {
        extras.push("devtools");
    }
    tools.examples(&out, opts.book, extras)?;
    if !opts.build_only {
        println!(
            "Open http://127.0.0.1:{}/{}",
            opts.port,
            if opts.book {
                "gallery.html"
            } else {
                "notes.html"
            }
        );
        crate::host::python()
            .args([
                "-m",
                "http.server",
                &opts.port.to_string(),
                "--bind",
                "127.0.0.1",
                "--directory",
            ])
            .arg(out)
            .run()?;
    }
    Ok(())
}

pub fn runner(install: bool, out: Option<PathBuf>, shim: Option<PathBuf>) -> Result<()> {
    let tools = Tools::load(install)?;
    tools.runner(
        &out.unwrap_or_else(|| tools.target.join(platform::web_asset())),
        shim.as_deref(),
    )
}

pub fn book(install: bool, out: PathBuf) -> Result<()> {
    let tools = Tools::load(install)?;
    let out = std::path::absolute(out)?;
    cmd("mdbook")
        .args(["build", "docs/book", "-d"])
        .arg(&out)
        .run()?;
    let live = out.join("live");
    tools.examples(&live, true, vec![])?;
    let shim = live.join("wasi");
    tools.shim(&shim)?;
    copy_into("examples/book-web/gallery-lua.js", &live)?;
    wasi("kui-book-web")?;
    tools.optimize(
        &tools
            .target
            .join(WASI)
            .join(PROFILE)
            .join("kui_book_web.wasm"),
        &live.join("gallery-lua.wasm"),
    )?;
    let runner = tools.target.join("web-tools/book-runner.zip");
    tools.runner(&runner, Some(&shim))?;
    let tasks = live.join("tasks");
    cargo()
        .args([
            "run",
            "--locked",
            "--quiet",
            "-p",
            "kui-cli",
            "--bin",
            "kui",
            "--",
            "pack",
            "examples/lua/tutorial/tasks",
            "--format",
            "web",
            "--runner",
        ])
        .arg(runner)
        .arg("--out")
        .arg(&tasks)
        .run()?;
    let runtime = live.join("runtime");
    if runtime.exists() {
        fs::remove_dir_all(&runtime)?;
    }
    fs::rename(tasks.join("kui"), &runtime)?;
    for file in [
        tasks.join("runner-version.txt"),
        "docs/book/book-tasks.js".into(),
        "docs/book/book-runtime.js".into(),
    ] {
        copy_into(file, &runtime)?;
    }
    let mut rows = vec![];
    for path in walk(&runtime)? {
        rows.push(format!(
            "{}:{}",
            path.strip_prefix(&runtime)?
                .to_string_lossy()
                .replace('\\', "/"),
            platform::sha256(&path)?
        ));
    }
    rows.sort();
    let cache = platform::digest(rows.join("\n").as_bytes())?;
    fs::write(
        runtime.join("manifest.json"),
        serde_json::json!({"version":VERSION,"cache":cache}).to_string(),
    )?;
    let index = tasks.join("index.html");
    fs::write(
        &index,
        read(&index)?.replace("./kui/web-app.js", "../runtime/book-tasks.js"),
    )?;
    copy_into("examples/book-web/playground", live)
}

pub fn test() -> Result<()> {
    let mut tools = Tools::load(false)?;
    let work = tempfile::tempdir()?;
    let dir = work.path().join("paths with spaces");
    fs::create_dir(&dir)?;
    let input = dir.join("input.wasm");
    let output = dir.join("output.wasm");
    fs::write(&input,b"\0asm\x01\0\0\0\x01\x05\x01\x60\0\x01\x7f\x03\x02\x01\0\x07\x0a\x01\x06answer\0\0\x0a\x06\x01\x04\0\x41\x2a\x0b\0\x05\x04name\0\x0b\x09producers\0")?;
    let verify = |file: &Path| {
        cmd("node")
            .args([
                "-e",
                r#"
        const assert=require('node:assert/strict'), fs=require('node:fs');
        const load=i=>new WebAssembly.Module(fs.readFileSync(process.argv[i]));
        for(const section of ['producers','name']){
            assert.equal(WebAssembly.Module.customSections(load(1),section).length,1);
            assert.equal(WebAssembly.Module.customSections(load(2),section).length,0);
        }
        assert.equal(new WebAssembly.Instance(load(2)).exports.answer(),42);
    "#,
            ])
            .arg(&input)
            .arg(file)
            .run()
    };
    tools.optimize(&input, &output)?;
    tools.optimize(&output, &output)?;
    verify(&output)?;
    let before = fs::read(&output)?;
    let bad = dir.join("bad.wasm");
    let fresh = dir.join("fresh.wasm");
    fs::write(&bad, "invalid Wasm")?;
    ensure!(tools.optimize(&bad, &output).is_err() && tools.optimize(&bad, &fresh).is_err());
    ensure!(fs::read(&output)? == before && !fresh.exists());
    let custom = dir.join("custom cargo target");
    ensure!(target_with(cargo().env("CARGO_TARGET_DIR", &custom))? == custom);
    let site = dir.join("site");
    tools.bind(&input, &site, "app")?;
    verify(&site.join("app_bg.wasm"))?;
    fs::write(site.join("app.js"), "previous JavaScript")?;
    let before = fs::read(site.join("app_bg.wasm"))?;
    tools.optimizer = dir.join("missing-optimizer");
    ensure!(tools.bind(&input, &site, "app").is_err());
    ensure!(tools.bind(&input, &dir.join("fresh"), "app").is_err());
    tools.bindgen = dir.join("missing-bindgen");
    ensure!(tools.bind(&input, &site, "app").is_err());
    ensure!(
        read(site.join("app.js"))? == "previous JavaScript"
            && fs::read(site.join("app_bg.wasm"))? == before
    );
    ensure!(
        files(dir)?
            .into_iter()
            .filter(|p| p.is_dir())
            .all(|p| p == site || p == custom)
    );
    println!("Web build checks passed");
    Ok(())
}
