use crate::{common::*, probes};

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Check {
    Fmt,
    Clippy,
    Native,
    Core,
    Web,
    Workflows,
    NodeLock,
}

pub fn run(steps: Vec<Check>) -> Result<()> {
    use Check::*;
    let steps = if steps.is_empty() {
        vec![Fmt, Clippy, Native, Core, Web, Workflows, NodeLock]
    } else {
        steps
    };
    for step in steps {
        match step {
            Fmt => cargo().args(["fmt", "--all", "--check"]).run()?,
            Clippy => cargo()
                .args([
                    "clippy",
                    "--locked",
                    "--workspace",
                    "--all-targets",
                    "--",
                    "-D",
                    "warnings",
                ])
                .run()?,
            Native => cargo()
                .args([
                    "check",
                    "--locked",
                    "-p",
                    "kui-native",
                    "--no-default-features",
                    "--lib",
                ])
                .run()?,
            Core => {
                cargo()
                    .env(
                        "CLIPPY_CONF_DIR",
                        env::current_dir()?.join("crates/kui-core"),
                    )
                    .args([
                        "clippy",
                        "--locked",
                        "--no-deps",
                        "-p",
                        "kui-core",
                        "--lib",
                        "--",
                        "-D",
                        "clippy::disallowed_methods",
                    ])
                    .run()?;
                wasm("kui-core", &["--no-default-features"])?;
                probes::portable()?;
            }
            Web => {
                wasm("kui-web", &[])?;
                wasm("kui-web", &["--all-features"])?;
            }
            Workflows => cmd("actionlint")
                .args(["-shellcheck=", "-pyflakes="])
                .run()?,
            NodeLock => {
                let package: Value = serde_json::from_str(&read("packages/kui/package.json")?)?;
                let version = package["version"]
                    .as_str()
                    .context("expected npm package version")?;
                crate::release::check_node_lock(version)?;
            }
        }
    }
    Ok(())
}

fn wasm(package: &str, features: &[&str]) -> Result<()> {
    cargo()
        .args([
            "check",
            "--locked",
            "-p",
            package,
            "--target",
            "wasm32-unknown-unknown",
            "--lib",
        ])
        .args(features)
        .run()
}
