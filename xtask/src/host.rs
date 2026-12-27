//! Entrypoints for tools that need a host SDK or a running simulator.
use crate::{Passthrough, common::*};

pub fn python() -> Command {
    if let Some(path) = env::var_os("PYTHON") {
        return cmd(path);
    }
    if cfg!(windows) {
        // The WindowsApps python alias can be a Store shortcut.
        if let Ok(path) = cmd("uv")
            .args(["python", "find", "--no-python-downloads"])
            .text()
        {
            return cmd(path);
        }
        return cmd("python");
    }
    cmd("python3")
}

#[derive(clap::Subcommand)]
pub enum Mobile {
    /// Deploy to a booted iOS simulator.
    Ios { device: Option<String> },
    /// Deploy to the Android emulator.
    Android,
    /// Drive the Android accessibility regression suite.
    AndroidTest,
    /// Check a standalone project against the selected target.
    Downstream { target: String },
    /// Run the Swift gesture driver.
    Touch(Passthrough),
}

pub fn mobile(task: Mobile) -> Result<()> {
    let dir = Path::new("examples/rust/apps/mobile");
    match task {
        Mobile::Ios { device } => cmd("sh").arg(dir.join("run-ios-sim.sh")).args(device).run(),
        Mobile::Android => cmd("sh").arg(dir.join("run-android-emulator.sh")).run(),
        Mobile::AndroidTest => cmd(dir.join("regression/android/run.sh")).run(),
        Mobile::Downstream { target } => python()
            .arg("examples/rust/apps/mobile/regression/downstream.py")
            .arg(target)
            .run(),
        Mobile::Touch(args) => cmd("swift")
            .arg(dir.join("touch-smoke.swift"))
            .args(args.args)
            .run(),
    }
}

pub fn ax_audit() -> Result<u8> {
    ensure!(
        cfg!(target_os = "macos"),
        "the accessibility audit requires a logged-in macOS desktop"
    );
    let target = target()?;
    let probe = target.join("ax-audit");
    cargo()
        .args(["build", "-p", "kui-native", "--example", "accessibility"])
        .run()?;
    // Interpreting the probe is slow enough to miss the menu-focus deadline.
    cmd("swiftc")
        .args(["-O", "-o"])
        .arg(&probe)
        .arg("scripts/ax-audit.swift")
        .run()?;
    let mut app = cmd(target.join("debug/examples/accessibility")).spawn()?;
    let status = cmd(probe).arg(app.id().to_string()).status();
    if app.try_wait()?.is_none() {
        app.kill()?;
    }
    app.wait()?;
    Ok(status?.code().unwrap_or(1) as u8)
}
