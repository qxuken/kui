use crate::common::*;
use std::collections::BTreeSet;

// Use the actual output paths from this build. Globbing target/deps can
// silently link an earlier build with a different feature set.
fn compiler(messages: &[Value], crates: &[&str]) -> Result<Command> {
    let mut rustc = cmd("rustc");
    rustc.arg("--edition=2024");
    let mut dirs = BTreeSet::new();
    for msg in messages {
        let name = msg["target"]["name"].as_str().context("target name")?;
        for file in msg["filenames"]
            .as_array()
            .context("artifact filenames")?
            .iter()
            .filter_map(Value::as_str)
        {
            if let Some(parent) = Path::new(file).parent() {
                dirs.insert(parent);
            }
            if crates.contains(&name) && file.ends_with(".rlib") {
                rustc.arg("--extern").arg(format!("{name}={file}"));
            }
        }
    }
    for dir in dirs {
        rustc.arg("-L").arg(format!("dependency={}", dir.display()));
    }
    Ok(rustc)
}

// Cargo 1.100 can emit hundreds of distinct dependency directories for
// one renderer. A response file keeps rustc below Windows' command limit.
fn compile(command: &Command) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("probe.args");
    let mut args = String::new();
    for arg in command.get_args() {
        let arg = arg.to_str().context("non-UTF8 compiler argument")?;
        ensure!(!arg.contains(['\r', '\n']), "newline in compiler argument");
        args.push_str(arg);
        args.push('\n');
    }
    fs::write(&file, args)?;
    cmd(command.get_program())
        .arg(format!("@{}", file.display()))
        .run()
}

pub fn portable() -> Result<()> {
    let dir = Path::new("target/portable-core-smoke");
    fs::create_dir_all(dir)?;
    let native = dir.join(executable("smoke"));
    let wasm = dir.join("smoke.wasm");
    for (file, flags) in [
        (&native, &[][..]),
        (&wasm, &["--target", "wasm32-unknown-unknown"][..]),
    ] {
        let msgs = artifacts(
            cargo()
                .args(["build", "--locked", "-p", "kui-core", "--lib"])
                .args(flags),
        )?;
        let mut rustc = compiler(&msgs, &["kui_core"])?;
        if file == &wasm {
            rustc.args(["--crate-type", "cdylib"]);
        }
        compile(
            rustc
                .args(flags)
                .arg("scripts/portable-core-smoke.rs")
                .arg("-o")
                .arg(file),
        )?;
    }
    let expected = cmd(native).text()?;
    let actual = cmd("node")
        .args([
            "-e",
            r#"
        const m = new WebAssembly.Module(require('fs').readFileSync(process.argv[1]));
        console.log(new WebAssembly.Instance(m).exports.portable_core_smoke());
    "#,
        ])
        .arg(wasm)
        .text()?;
    ensure!(
        expected == actual,
        "native {expected} differs from Wasm {actual}"
    );
    println!("Portable core produced {actual} on both targets");
    Ok(())
}

pub fn cost(name: &str, args: &[String]) -> Result<()> {
    let (packages, crates, runs): (&[_], &[_], _) = match name {
        "canvas" => (&["kui-lua"], &["kui_core", "kui_lua"], 3),
        "render" => (
            &["kui-core", "kui-wgpu", "pollster"],
            &["kui_core", "kui_wgpu", "pollster"],
            3,
        ),
        "startup" => (&["kui-native"], &["kui_native"], 10),
        "frame" => (&["kui-core"], &["kui_core"], 3),
        "audit" => (&["kui-core"], &["kui_core"], 5),
        _ => bail!("unknown probe {name}"),
    };
    let root = if name == "canvas" {
        target()?
    } else {
        env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(format!("target/{name}-cost")))
    };
    let dir = std::path::absolute(root)?.join("release");
    let mut build = cargo();
    build
        .args(["build", "--locked", "--release", "--lib", "--target-dir"])
        .arg(dir.parent().unwrap());
    for &p in packages {
        build.args(["-p", p]);
    }
    if name == "startup" {
        build.arg("--no-default-features");
    } else if name != "canvas" {
        build.env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1");
    }
    let msgs = artifacts(&mut build)?;
    let mut rustc = compiler(&msgs, crates)?;
    rustc.arg("-O");
    if name == "render" {
        rustc.args(["-C", "codegen-units=1"]);
        if let Some(reference) = args.first() {
            let rev = cmd("git")
                .args([
                    "rev-parse",
                    "--verify",
                    "--end-of-options",
                    &format!("{reference}^{{commit}}"),
                ])
                .text()?;
            println!(
                "baseline {rev}, columns: submit_before submit_after total_before total_after (us)"
            );
            let src = dir.join(format!("render-{rev}"));
            fs::create_dir_all(&src)?;
            let tar = src.join("source.tar");
            cmd("git")
                .args(["archive", "-o"])
                .arg(&tar)
                .args([&rev, "crates/kui-wgpu/src"])
                .run()?;
            cmd("tar").arg("-xf").arg(tar).arg("-C").arg(&src).run()?;
            let rlib = src.join("libold_renderer.rlib");
            compile(
                compiler(
                    &msgs,
                    &[
                        "kui_core",
                        "pollster",
                        "bytemuck",
                        "wgpu",
                        "objc2",
                        "objc2_metal",
                        "objc2_quartz_core",
                        "windows",
                    ],
                )?
                .args([
                    "-O",
                    "-C",
                    "codegen-units=1",
                    "--crate-type=rlib",
                    "--crate-name",
                    "old_renderer",
                ])
                .arg(src.join("crates/kui-wgpu/src/lib.rs"))
                .arg("-o")
                .arg(&rlib),
            )?;
            rustc
                .args(["--cfg", "compare", "--extern"])
                .arg(format!("old_renderer={}", rlib.display()));
        }
    }
    let exe = dir.join(executable(&format!("{name}-cost")));
    compile(
        rustc
            .arg(format!("scripts/{name}-cost.rs"))
            .arg("-o")
            .arg(&exe),
    )?;
    println!(
        "revision {}, {}, {}",
        cmd("git")
            .args(["describe", "--always", "--dirty", "--exclude", "*"])
            .text()?,
        cmd("rustc").arg("--version").text()?,
        time::OffsetDateTime::now_utc()
    );
    if name == "startup" {
        println!("session_us core_us bundle_us frame_us total_us added_faces families quads");
    }
    for i in 1..=runs {
        let mut c = cmd(&exe);
        if name == "startup" {
            c.args(args);
        } else {
            println!("run {i}");
        }
        c.run()?;
    }
    Ok(())
}

pub fn shots(samples: Vec<String>, kui: Option<PathBuf>, out: Option<PathBuf>) -> Result<()> {
    let root = Path::new("addons/kit/samples");
    let bin = match kui {
        Some(b) => b,
        None => target()?.join("debug").join(executable("kui")),
    };
    let dirs = if samples.is_empty() {
        files(root)?
            .into_iter()
            .filter(|d| d.join("test/shots.json").is_file())
            .collect::<Vec<_>>()
    } else {
        samples.iter().map(|s| root.join(s)).collect()
    };
    let mut failed = false;
    for dir in dirs {
        let dest = out.clone().unwrap_or_else(|| dir.join("shots"));
        fs::create_dir_all(&dest)?;
        let shots: Vec<Value> = serde_json::from_str(&read(dir.join("test/shots.json"))?)?;
        for shot in shots {
            let name = shot["name"].as_str().context("shot name")?;
            let png = dest.join(format!("{name}.png"));
            let output = cmd(&bin)
                .arg("run")
                .arg(dir.join("fixtures/shot.lua"))
                .arg("--shot")
                .arg(&png)
                .args([
                    "--after",
                    &shot["after"].to_string(),
                    "--size",
                    shot["size"].as_str().context("size")?,
                    "--appearance",
                    shot["appearance"].as_str().unwrap_or("dark"),
                    "--",
                ])
                .args(
                    shot["args"]
                        .as_array()
                        .context("shot arguments")?
                        .iter()
                        .filter_map(Value::as_str),
                )
                .output()?;
            let log = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            if !output.status.success() || log.lines().any(|l| !l.starts_with("kui: wrote")) {
                eprintln!("{name}: {}\n{log}", output.status);
                failed = true;
            } else {
                println!("{}", png.display());
            }
        }
    }
    ensure!(!failed, "sample shots failed");
    Ok(())
}
