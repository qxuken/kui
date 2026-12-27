use crate::common::*;

#[derive(clap::Subcommand)]
pub enum Task {
    /// Wire wgpu-native and Odin for bindings checks.
    Bindings {
        #[arg(long)]
        github_env: Option<PathBuf>,
    },
    /// Install the pinned nightly for the fuzz workspace.
    Fuzz {
        #[arg(long)]
        github_env: Option<PathBuf>,
    },
}

pub fn bindings() -> Result<Vec<(&'static str, PathBuf)>> {
    let find = |name: &str| cmd("mise").args(["where", name]).text().map(PathBuf::from);
    let wgpu = find("wgpu-native")?;
    let odin = find("odin")?;
    // Odin's vendor:wgpu looks up the static library relative to its own
    // package. The Linux and macOS archives omit it.
    if cfg!(any(target_os = "linux", target_os = "macos")) {
        copy(
            wgpu.join("lib"),
            odin.join(format!(
                "vendor/wgpu/lib/wgpu-{}-{}-release/lib",
                env::consts::OS,
                env::consts::ARCH
            )),
        )?;
    }
    Ok(vec![
        ("WGPU_NATIVE_DIR", wgpu),
        ("ODIN", odin.join(executable("odin"))),
        ("ODIN_ROOT", odin),
    ])
}

pub fn nightly() -> Result<String> {
    Ok(
        manifest("fuzz/rust-toolchain.toml")?["toolchain"]["channel"]
            .as_str()
            .context("nightly pin")?
            .to_owned(),
    )
}

pub fn run(task: Task) -> Result<()> {
    match task {
        Task::Bindings { github_env } => {
            let vars = bindings()?;
            for (key, value) in &vars {
                let line = format!("{key}={}", value.display());
                if let Some(path) = &github_env {
                    append(path, &line)?;
                }
                println!("{line}");
            }
            let (_, odin) = vars
                .iter()
                .find(|(key, _)| *key == "ODIN")
                .context("Odin path")?;
            cmd(odin).envs(vars.iter().cloned()).arg("version").run()
        }
        Task::Fuzz { github_env } => {
            let pin = nightly()?;
            cmd("rustup")
                .args([
                    "toolchain",
                    "install",
                    &pin,
                    "--profile",
                    "minimal",
                    "--no-self-update",
                ])
                .run()?;
            if let Some(path) = github_env {
                append(&path, &format!("KUI_FUZZ_TOOLCHAIN={pin}"))?;
            }
            Ok(())
        }
    }
}

pub fn prune() -> Result<()> {
    let root = Path::new("target");
    if !root.exists() {
        return Ok(());
    }
    // Windows locks the running xtask.exe, so it must survive its own clean.
    let mut selection = vec!["--workspace".to_owned()];
    if cfg!(windows) {
        selection.clear();
        let meta = metadata()?;
        for package in meta["packages"].as_array().context("workspace packages")? {
            let name = package["name"].as_str().context("package name")?;
            if name != "xtask" {
                selection.extend(["-p".to_owned(), name.to_owned()]);
            }
        }
        ensure!(!selection.is_empty(), "no workspace packages to clean");
    }
    let targets = cmd("rustc").args(["--print", "target-list"]).text()?;
    for (profile, dir) in [
        ("dev", "debug"),
        ("release", "release"),
        ("web-release", "web-release"),
    ] {
        for triple in std::iter::once("").chain(targets.lines()) {
            if !root.join(triple).join(dir).is_dir() {
                continue;
            }
            let mut clean = cargo();
            clean.arg("clean").args(&selection).args([
                "--offline",
                "--target-dir",
                "target",
                "--profile",
                profile,
            ]);
            if !triple.is_empty() {
                clean.args(["--target", triple]);
            }
            clean.run()?;
        }
    }
    Ok(())
}
