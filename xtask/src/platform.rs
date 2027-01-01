use crate::common::*;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Platform {
    LinuxX64,
    LinuxArm64,
    DarwinArm64,
    Win32X64,
}
use Platform::*;

pub const ALL: [Platform; 4] = [LinuxX64, LinuxArm64, DarwinArm64, Win32X64];

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Artifact {
    Addon,
    Runner,
}

/// Linux distributions share a glibc 2.28 floor. The runner alone needs
/// the linker exception for the host ALSA library's newer glibc symbols.
pub fn build(artifact: Artifact, p: Platform) -> Result<()> {
    let linux = matches!(p, LinuxX64 | LinuxArm64);
    let mut build = if linux && matches!(artifact, Artifact::Runner) {
        cmd("cargo-zigbuild")
    } else {
        cargo()
    };
    let triple = p.triple();
    let target = p.build_target(linux);
    match artifact {
        Artifact::Addon => {
            build
                .arg(if linux { "zigbuild" } else { "build" })
                .args(["-p", "kui-node"]);
        }
        Artifact::Runner => {
            build.arg(if linux { "rustc" } else { "build" }).args([
                "-p",
                "kui-cli",
                "--bin",
                "kui",
                "--features",
                "document-sessions",
            ]);
        }
    }
    build.args(["--locked", "--release", "--target", &target]);
    if linux && matches!(artifact, Artifact::Runner) {
        build.args(["--", "-C", "link-arg=-Wl,--allow-shlib-undefined"]);
    }
    build.run()?;
    if matches!(artifact, Artifact::Addon) {
        collect(triple, p.name())?;
    }
    Ok(())
}

impl Platform {
    pub fn host() -> Option<Self> {
        match (env::consts::OS, env::consts::ARCH) {
            ("linux", "x86_64") => Some(LinuxX64),
            ("linux", "aarch64") => Some(LinuxArm64),
            ("macos", "aarch64") => Some(DarwinArm64),
            ("windows", "x86_64") => Some(Win32X64),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            LinuxX64 => "linux-x64",
            LinuxArm64 => "linux-arm64",
            DarwinArm64 => "darwin-arm64",
            Win32X64 => "win32-x64",
        }
    }
    pub fn triple(self) -> &'static str {
        match self {
            LinuxX64 => "x86_64-unknown-linux-gnu",
            LinuxArm64 => "aarch64-unknown-linux-gnu",
            DarwinArm64 => "aarch64-apple-darwin",
            Win32X64 => "x86_64-pc-windows-msvc",
        }
    }
    pub fn build_target(self, zig: bool) -> String {
        if zig {
            format!("{}.2.28", self.triple())
        } else {
            self.triple().into()
        }
    }
    pub fn ffi_pack(self, core: bool) -> String {
        format!(
            "kui-pack-{VERSION}-{}{}",
            self.name(),
            if core { "-core" } else { "" }
        )
    }
    pub fn ffi_bundle(self, core: bool) -> String {
        let kind = if core { "kui-ffi-core" } else { "kui-ffi" };
        format!("{kind}-{VERSION}-{}", self.name())
    }
    pub fn exe(self) -> &'static str {
        if self == Win32X64 { "kui.exe" } else { "kui" }
    }
    pub fn extension(self) -> &'static str {
        if self == Win32X64 { "zip" } else { "tar.gz" }
    }
    pub fn asset(self) -> String {
        format!("kui-{VERSION}-{}.{}", self.name(), self.extension())
    }
}

#[derive(clap::Args)]
pub struct Selection {
    /// Comma-separated platform names. Defaults to all four.
    #[arg(long, value_delimiter = ',')]
    platforms: Vec<Platform>,
}
impl Selection {
    pub fn selected(&self) -> Result<&[Platform]> {
        for (i, p) in self.platforms.iter().enumerate() {
            ensure!(
                !self.platforms[..i].contains(p),
                "duplicate platform {}",
                p.name()
            );
        }
        Ok(if self.platforms.is_empty() {
            &ALL
        } else {
            &self.platforms
        })
    }
}

pub fn collect(triple: &str, prebuild: &str) -> Result<()> {
    for name in [triple, prebuild] {
        ensure!(
            Path::new(name).file_name() == Some(name.as_ref()),
            "expected a single name, got {name}"
        );
    }
    let dir = target()?.join(triple).join("release");
    let lib = ["libkui_node.so", "libkui_node.dylib", "kui_node.dll"]
        .map(|name| dir.join(name))
        .into_iter()
        .find(|p| p.is_file())
        .with_context(|| {
            format!(
                "no kui-node cdylib in {}. Run cargo build -p kui-node --release --target {triple}",
                dir.display()
            )
        })?;
    copy(
        lib,
        Path::new("packages/kui/prebuilds")
            .join(prebuild)
            .join("kui_node.node"),
    )
}

pub fn extract(asset: &Path, dir: &Path, entry: Option<&str>) -> Result<()> {
    if !cfg!(windows) && asset.extension().is_some_and(|ext| ext == "zip") {
        cmd("unzip")
            .arg("-qo")
            .arg(asset)
            .args(entry)
            .arg("-d")
            .arg(dir)
            .run()
    } else {
        cmd("tar")
            .arg("-xf")
            .arg(asset)
            .arg("-C")
            .arg(dir)
            .args(entry)
            .run()
    }
}

pub fn web_asset() -> String {
    format!("kui-{VERSION}-web.zip")
}

pub fn archive(dir: &Path, entries: &[&str], asset: &Path) -> Result<()> {
    write_archive(
        dir,
        entries,
        asset,
        asset.extension().is_some_and(|ext| ext == "zip"),
    )
}

pub fn zip(dir: &Path, entries: &[&str], asset: &Path) -> Result<()> {
    write_archive(dir, entries, asset, true)
}

fn write_archive(dir: &Path, entries: &[&str], asset: &Path, zip: bool) -> Result<()> {
    let asset = std::path::absolute(asset)?;
    let parent = asset.parent().context("archive parent")?;
    fs::create_dir_all(parent)?;
    let temp = tempfile::tempdir_in(parent)?;
    let output = temp
        .path()
        .join(if zip { "asset.zip" } else { "asset.tar.gz" });
    if zip {
        if cfg!(windows) {
            cmd("tar")
                .current_dir(dir)
                .arg("-acf")
                .arg(&output)
                .args(entries)
                .run()?;
        } else {
            cmd("zip")
                .current_dir(dir)
                .args(["-q", "-9", "-X", "-r"])
                .arg(&output)
                .args(entries)
                .run()?;
        }
    } else {
        cmd("tar")
            .current_dir(dir)
            .env("COPYFILE_DISABLE", "1")
            .args(["--no-xattrs", "-czf"])
            .arg(&output)
            .args(entries)
            .run()?;
    }
    fs::rename(output, &asset)?;
    println!("{}", asset.display());
    Ok(())
}

pub fn sha256(path: &Path) -> Result<String> {
    digest(fs::File::open(path)?)
}

pub fn digest(mut input: impl std::io::Read) -> Result<String> {
    use std::fmt::Write;
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    let mut hex = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(hex, "{byte:02x}")?;
    }
    Ok(hex)
}

pub fn sums(dir: &Path, prefix: &str) -> Result<()> {
    let mut lines = String::new();
    for path in files(dir)? {
        let name = path.file_name().unwrap().to_string_lossy();
        if path.is_file()
            && name != "SHA256SUMS"
            && !name.starts_with('.')
            && name.starts_with(prefix)
        {
            lines += &format!("{}  {name}\n", sha256(&path)?);
        }
    }
    ensure!(!lines.is_empty(), "nothing to sum in {}", dir.display());
    fs::write(dir.join("SHA256SUMS"), &lines)?;
    print!("{lines}");
    Ok(())
}

#[derive(clap::Args)]
pub struct Runner {
    #[command(subcommand)]
    action: Option<Action>,
    platform: Option<Platform>,
    #[arg(long)]
    bin: Option<PathBuf>,
    #[arg(long, default_value = "target/pack/runner")]
    out: PathBuf,
}
#[derive(clap::Subcommand)]
enum Action {
    Sums { dir: PathBuf },
}

pub fn runner(args: Runner) -> Result<()> {
    if let Some(Action::Sums { dir }) = args.action {
        return sums(&dir, "");
    }
    let p = args.platform.context("expected platform or sums")?;
    let bin = match args.bin {
        Some(b) => b,
        None => target()?.join(p.triple()).join("release").join(p.exe()),
    };
    let tmp = tempfile::tempdir()?;
    let exe = tmp.path().join(p.exe());
    copy(bin, &exe)?;
    if p != Win32X64 && !cfg!(windows) {
        cmd("chmod").arg("755").arg(exe).run()?;
    }
    archive(tmp.path(), &[p.exe()], &args.out.join(p.asset()))
}

#[test]
fn sums_exclude_hidden_and_self() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join(".hidden"), "")?;
    fs::write(dir.path().join("a"), "abc")?;
    for _ in 0..2 {
        sums(dir.path(), "")?;
    }
    assert_eq!(
        read(dir.path().join("SHA256SUMS"))?,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  a\n"
    );
    Ok(())
}

#[test]
fn rejects_repeated_platforms_before_staging() {
    assert!(
        Selection {
            platforms: vec![LinuxX64, LinuxArm64, LinuxX64]
        }
        .selected()
        .is_err()
    );
}

#[test]
fn web_archive_is_zip_even_without_extension() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let archive = tmp.path().join("custom runner");
    fs::write(tmp.path().join("index.html"), "hello")?;
    zip(tmp.path(), &["index.html"], &archive)?;
    assert!(fs::read(archive)?.starts_with(b"PK\x03\x04"));
    Ok(())
}
