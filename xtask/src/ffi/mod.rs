mod build;
mod bundle;

use crate::{
    common::*,
    platform::{Platform, Selection},
};
use Platform::*;

const PACK: &str = "target/pack";

#[derive(clap::Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct Options {
    #[command(subcommand)]
    action: Option<Action>,
    #[command(flatten)]
    platforms: Selection,
    /// Permit cargo-xwin to download the Microsoft CRT and SDK.
    #[arg(long)]
    accept_msvc_license: bool,
    /// Build the core library without the windowed runner.
    #[arg(long)]
    no_runner: bool,
    /// Target glibc 2.28 on native Linux builds.
    #[arg(long)]
    zig: bool,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Bundle the packed libraries, headers and Odin package.
    Bundle {
        #[arg(long)]
        partial: bool,
    },
    /// Compile and run consumer examples against an archive.
    Verify {
        archive: PathBuf,
        #[arg(long)]
        platform: Option<Platform>,
        #[arg(long)]
        no_odin: bool,
    },
}

pub fn run(opts: Options) -> Result<()> {
    match opts.action {
        Some(Action::Bundle { partial }) => bundle::bundle(partial),
        Some(Action::Verify {
            archive,
            platform,
            no_odin,
        }) => verify(
            &archive,
            platform.or_else(Platform::host).context("unknown host")?,
            no_odin,
        ),
        None => build::pack(opts),
    }
}

fn linkages(core: bool) -> &'static [(&'static str, &'static str)] {
    if core {
        &[("shared", "kui-core")]
    } else {
        &[("shared", "kui"), ("static", "kui-static")]
    }
}

fn libraries(p: Platform) -> &'static [&'static str] {
    match p {
        Win32X64 => &["kui_ffi.dll", "kui_ffi.dll.lib", "kui_ffi.lib"],
        DarwinArm64 => &["libkui_ffi.dylib", "libkui_ffi.a"],
        _ => &["libkui_ffi.so", "libkui_ffi.a"],
    }
}

fn link_line(dir: &Path) -> Result<String> {
    Ok(read(dir.join("link.txt"))?
        .lines()
        .find(|l| !l.starts_with('#') && !l.trim().is_empty())
        .unwrap_or_default()
        .to_owned())
}

fn verify(archive: &Path, p: Platform, no_odin: bool) -> Result<()> {
    ensure!(p != Win32X64, "verify requires Linux or macOS");
    let name = archive
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|s| s.strip_suffix(".tar.gz"))
        .filter(|s| s.starts_with("kui-ffi-"))
        .context("expected a kui-ffi tarball")?;
    let core = name.starts_with("kui-ffi-core-");
    let tmp = tempfile::tempdir()?;
    let work = tmp.path();
    crate::platform::extract(archive, work, None)?;
    let root = work.join(name);
    let lib = root.join("lib").join(p.name());
    ensure!(lib.is_dir(), "no {} libraries", p.name());
    let (sub, prog) = if core {
        ("tools", "host_loop")
    } else {
        ("apps", "counter")
    };
    let c = work.join(format!("src/{sub}/{prog}.c"));
    copy("examples/c/common.h", work.join("src/common.h"))?;
    copy(format!("examples/c/{sub}/{prog}.c"), &c)?;
    let odin = work.join(format!("src/{prog}.odin"));
    if !no_odin {
        fs::write(
            &odin,
            read(format!("examples/odin/{sub}/{prog}.odin"))?.replace(
                "import kui \"../../../packages/odin/kui\"",
                "import kui \"kuipack:kui\"",
            ),
        )?;
    }
    for &(kind, pc) in linkages(core) {
        let dir = lib.join(kind);
        let exe = work.join(format!("c-{prog}-{kind}"));
        let mut cc = cmd(env::var_os("CC").unwrap_or_else(|| "cc".into()));
        cc.arg("-std=c11").arg(&c);
        if cmd("pkg-config").arg("--version").text().is_ok() {
            let flags = cmd("pkg-config")
                .env("PKG_CONFIG_PATH", lib.join("pkgconfig"))
                .args(["--cflags", "--libs", pc])
                .text()?;
            cc.args(flags.split_whitespace());
        } else {
            cc.arg("-I")
                .arg(root.join("include"))
                .arg("-L")
                .arg(&dir)
                .arg("-lkui_ffi");
            if kind == "shared" {
                cc.arg(format!("-Wl,-rpath,{}", dir.display()));
            } else {
                cc.args(link_line(&dir)?.split_whitespace());
            }
        }
        cc.arg("-o").arg(&exe).run()?;
        cmd(exe).arg("--headless").run()?;
        if no_odin {
            continue;
        }
        let exe = work.join(format!("odin-{prog}-{kind}"));
        let mut build = crate::odin::compiler();
        build
            .arg("build")
            .arg(&odin)
            .arg("-file")
            .arg(format!("-collection:kuipack={}", root.display()))
            .arg(format!("-out:{}", exe.display()));
        if kind == "shared" {
            build.arg(format!("-extra-linker-flags:-Wl,-rpath,{}", dir.display()));
            if !core {
                build.arg("-define:KUI_SHARED=true");
            }
        }
        build.run()?;
        cmd(exe).arg("--headless").run()?;
    }
    Ok(())
}
