pub(crate) use anyhow::{Context, Result, bail, ensure};
pub(crate) use serde_json::Value;
use std::io::{self, Write};
use std::process::Stdio;
pub(crate) use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn cmd(program: impl AsRef<std::ffi::OsStr>) -> Command {
    Command::new(program)
}

pub fn cargo() -> Command {
    cmd(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

pub fn npm() -> Command {
    cmd(if cfg!(windows) { "npm.cmd" } else { "npm" })
}

pub trait Run {
    fn run(&mut self) -> Result<()>;
    fn text(&mut self) -> Result<String>;
    fn json(&mut self) -> Result<Value> {
        Ok(serde_json::from_str(&self.text()?)?)
    }
}
impl Run for Command {
    fn run(&mut self) -> Result<()> {
        let program = self.get_program().to_string_lossy().into_owned();
        let status = self
            .status()
            .with_context(|| format!("starting {program}"))?;
        ensure!(status.success(), "{program} failed ({status})");
        Ok(())
    }

    fn text(&mut self) -> Result<String> {
        let output = self
            .output()
            .with_context(|| format!("starting {:?}", self.get_program()))?;
        ensure!(
            output.status.success(),
            "{:?} failed ({})\n{}{}",
            self.get_program(),
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?.trim().to_owned())
    }
}

pub fn metadata() -> Result<Value> {
    metadata_with(&mut cargo())
}

fn metadata_with(command: &mut Command) -> Result<Value> {
    command
        .args([
            "metadata",
            "--locked",
            "--offline",
            "--no-deps",
            "--format-version",
            "1",
        ])
        .json()
}

pub fn target() -> Result<PathBuf> {
    target_with(&mut cargo())
}

pub fn target_with(command: &mut Command) -> Result<PathBuf> {
    Ok(metadata_with(command)?["target_directory"]
        .as_str()
        .context("Cargo target directory")?
        .into())
}

pub fn devtool(name: &str) -> Result<Command> {
    let mut c = cargo();
    let dir = target()?;
    c.env("CARGO_TARGET_DIR", &dir)
        .env("KUI_CARGO_TARGET_DIR", &dir)
        .args(["run", "--quiet", "-p", "kui-devtools", "--bin", name, "--"]);
    Ok(c)
}

pub fn conformance() -> Result<PathBuf> {
    let path = env::current_dir()?.join("target/conformance.txt");
    fs::create_dir_all("target")?;
    cargo()
        .args([
            "run",
            "-q",
            "-p",
            "kui-native",
            "--no-default-features",
            "--features",
            "conformance",
            "--example",
            "conformance-dump",
            "--",
        ])
        .arg(&path)
        .run()?;
    Ok(path)
}

pub fn read(path: impl AsRef<Path>) -> Result<String> {
    fs::read_to_string(&path).with_context(|| format!("reading {}", path.as_ref().display()))
}

pub fn manifest(path: &str) -> Result<toml::Value> {
    Ok(toml::from_str(&read(path)?)?)
}

pub fn files(dir: impl AsRef<Path>) -> Result<Vec<PathBuf>> {
    let mut paths = fs::read_dir(&dir)
        .with_context(|| format!("listing {}", dir.as_ref().display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}

pub fn walk(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = vec![];
    for path in files(dir)? {
        if path.is_dir() {
            out.extend(walk(&path)?)
        } else {
            out.push(path)
        }
    }
    Ok(out)
}

pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
    let (from, to) = (from.as_ref(), to.as_ref());
    if from.is_dir() {
        fs::create_dir_all(to)?;
        for file in files(from)? {
            copy(&file, to.join(file.file_name().unwrap()))?;
        }
    } else {
        fs::create_dir_all(to.parent().context("destination directory")?)?;
        fs::copy(from, to)
            .with_context(|| format!("copy {} to {}", from.display(), to.display()))?;
    }
    Ok(())
}

pub fn copy_into(from: impl AsRef<Path>, dir: impl AsRef<Path>) -> Result<()> {
    let from = from.as_ref();
    copy(
        from,
        dir.as_ref()
            .join(from.file_name().context("missing file name")?),
    )
}

pub fn reset_dir(dir: &Path) -> Result<()> {
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    fs::create_dir_all(dir)?;
    Ok(())
}

pub fn append(path: &Path, line: &str) -> Result<()> {
    writeln!(
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?,
        "{line}"
    )?;
    Ok(())
}

pub fn executable(name: &str) -> String {
    format!("{name}{}", env::consts::EXE_SUFFIX)
}

pub fn artifacts(c: &mut Command) -> Result<Vec<Value>> {
    let output = c
        .arg("--message-format=json-render-diagnostics")
        .stderr(Stdio::inherit())
        .text()?;
    Ok(output
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|v| v["reason"] == "compiler-artifact")
        .collect())
}
