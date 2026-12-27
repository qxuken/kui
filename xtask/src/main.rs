mod bench;
mod checks;
mod common;
mod ffi;
mod fuzz;
mod generate;
mod host;
mod npm;
mod odin;
mod platform;
mod probes;
mod release;
mod startup;
mod testing;
mod toolchain;
mod web;

use clap::Parser;
use common::*;
use semver::Version;
use std::process::ExitCode;

#[derive(Parser)]
#[command(bin_name = "cargo xtask", about = "Build, test and release kui", next_display_order = None)]
enum Task {
    /// Compile and run the macOS accessibility audit.
    AxAudit,
    /// Deploy mobile samples or run their platform checks.
    #[command(subcommand)]
    Mobile(host::Mobile),
    /// Run CI checks, optionally selecting individual steps.
    Check { steps: Vec<checks::Check> },
    /// Compare interleaved Divan runs against a ref or previous release tag.
    #[command(allow_missing_positional = true)]
    BenchCheck {
        base: Option<String>,
        filters: Vec<String>,
    },
    /// Compare native and wasm32 core output.
    PortableCoreSmoke,
    /// Measure the CPU workload suite.
    AuditCost,
    /// Measure canvas instance packing.
    CanvasCost,
    /// Measure frame construction and replay.
    FrameCost,
    /// Measure rendering, optionally against a compatible revision.
    RenderCost { baseline: Option<String> },
    /// Measure startup across ten fresh processes.
    StartupCost {
        font_dir: Option<String>,
        family: Option<String>,
    },
    /// Compare startup costs in alternating pairs.
    StartupApps {
        app: startup::App,
        before: PathBuf,
        after: PathBuf,
        output: PathBuf,
        #[arg(long, default_value_t = 24)]
        pairs: usize,
    },
    /// Measure Solar Shift sprites.
    SpriteCost(Passthrough),
    /// Render Kit sample screenshots.
    Shots {
        samples: Vec<String>,
        #[arg(long)]
        kui: Option<PathBuf>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Build, bundle and verify C and Odin archives.
    PackFfi(ffi::Options),
    /// Build a release runner or build and collect a Node addon.
    BuildRelease {
        artifact: platform::Artifact,
        platform: platform::Platform,
    },
    /// Stage a compiled addon in packages/kui/prebuilds.
    CollectPrebuild { target: String, platform: String },
    /// Archive a runner, or use sums DIR to hash all assets.
    PackRunner(platform::Runner),
    /// Package and verify a native desktop installer.
    PackDesktop(Passthrough),
    /// Stage platform and public npm packages in publish order.
    NpmPlatformPackages(npm::Stage),
    /// Verify all packages already exist on npmjs.
    NpmPreflight { dir: Option<PathBuf> },
    /// Publish staged tarballs and update eligible latest tags.
    NpmPublish {
        #[arg(default_value = "dist/npm")]
        dir: PathBuf,
    },
    /// Publish placeholders for new names or retire them.
    NpmBootstrap {
        #[arg(long)]
        trust: bool,
        #[arg(long)]
        deprecate: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Approve manually staged npm releases.
    NpmApprove(npm::Approve),
    /// Build the counter and notes apps and optionally serve locally.
    WebCounter(web::Counter),
    /// Assemble a web runner ZIP.
    WebRunner {
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        shim: Option<PathBuf>,
        #[arg(long)]
        install_tools: bool,
    },
    /// Exercise the real optimizer and bindgen, including failure paths.
    WebBuildTest,
    /// Build a WASI library with the optional WASI SDK.
    WasiBuild { package: String },
    /// Build mdBook with the live gallery, playground and runner.
    BookBuild {
        #[arg(long, default_value = "target/book")]
        out_dir: PathBuf,
        #[arg(long)]
        install_tools: bool,
    },
    /// Run local test binaries in parallel, slowest first.
    Test(testing::Options),
    /// Run every generator, reporting all failures.
    Gen(generate::Options),
    /// Rebuild the book's example pages and navigation.
    BookExamples {
        #[arg(long)]
        check: bool,
    },
    /// Install the fuzz toolchain or wire native bindings.
    #[command(subcommand)]
    Toolchain(toolchain::Task),
    /// Prepare mise's pinned wgpu-native and Odin.
    BindingsSetup {
        #[arg(long)]
        github_env: Option<PathBuf>,
    },
    /// Generate and exercise Odin bindings and examples.
    #[command(subcommand)]
    Odin(odin::Task),
    /// Run the repository's cargo-fuzz targets.
    #[command(subcommand)]
    Fuzz(fuzz::Task),
    /// Format and regenerate on a clean tree, optionally bump the version.
    ReleasePrep {
        version: Option<Version>,
        #[arg(long, value_delimiter = ',')]
        skip: Vec<String>,
    },
    /// Print the workspace version.
    Version,
    /// Check manifests, local dependencies, examples and the changelog.
    CheckVersion { version: Option<Version> },
    /// Update workspace, npm and documentation versions and lockfiles.
    SetVersion { version: Version },
    /// Publish pending crates in dependency order.
    PublishCrates {
        registry: String,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        trusted: bool,
    },
    /// Remove workspace builds before saving the CI cache.
    PruneTarget,
    /// Build the C examples and optionally run them.
    Cbuild(Passthrough),
    /// Run the headless or windowed example round.
    Smoke(Passthrough),
    /// Generate GLFW and SDL3 key tables.
    Keytables(Passthrough),
    /// Write the local reference for cross-language tests.
    Conformance,
}

#[derive(clap::Args)]
struct Passthrough {
    #[arg(allow_hyphen_values = true)]
    args: Vec<std::ffi::OsString>,
}

impl Passthrough {
    fn run(self, mut command: Command) -> Result<u8> {
        let status = command.args(self.args).status()?;
        Ok(status.code().unwrap_or(1) as u8)
    }
}

fn run(task: Task) -> Result<u8> {
    env::set_current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap())?;
    match task {
        Task::AxAudit => return host::ax_audit(),
        Task::Mobile(task) => host::mobile(task)?,
        Task::Check { steps } => checks::run(steps)?,
        Task::BenchCheck { base, filters } => return bench::run(base, filters),
        Task::PortableCoreSmoke => probes::portable()?,
        Task::AuditCost => probes::cost("audit", &[])?,
        Task::CanvasCost => probes::cost("canvas", &[])?,
        Task::FrameCost => probes::cost("frame", &[])?,
        Task::RenderCost { baseline } => {
            probes::cost("render", &baseline.into_iter().collect::<Vec<_>>())?
        }
        Task::StartupCost { font_dir, family } => probes::cost(
            "startup",
            &font_dir.into_iter().chain(family).collect::<Vec<_>>(),
        )?,
        Task::StartupApps {
            app,
            before,
            after,
            output,
            pairs,
        } => startup::run(app, before, after, output, pairs)?,
        Task::SpriteCost(args) => {
            let mut c = host::python();
            c.arg("scripts/sprite-cost.py");
            return args.run(c);
        }
        Task::Shots { samples, kui, out } => probes::shots(samples, kui, out)?,
        Task::PackFfi(opts) => ffi::run(opts)?,
        Task::BuildRelease { artifact, platform } => platform::build(artifact, platform)?,
        Task::CollectPrebuild { target, platform } => platform::collect(&target, &platform)?,
        Task::PackRunner(args) => platform::runner(args)?,
        Task::PackDesktop(args) => {
            let mut c = host::python();
            c.arg("scripts/pack-desktop.py");
            return args.run(c);
        }
        Task::NpmPlatformPackages(args) => npm::stage(args)?,
        Task::NpmPreflight { dir } => npm::preflight(dir.as_deref())?,
        Task::NpmPublish { dir } => npm::publish(&dir)?,
        Task::NpmBootstrap {
            trust,
            deprecate,
            dry_run,
        } => npm::bootstrap(trust, deprecate, dry_run)?,
        Task::NpmApprove(args) => npm::approve(args)?,
        Task::WebCounter(args) => web::counter(args)?,
        Task::WebRunner {
            out,
            shim,
            install_tools,
        } => web::runner(install_tools, out, shim)?,
        Task::WebBuildTest => web::test()?,
        Task::WasiBuild { package } => web::wasi(&package)?,
        Task::BookBuild {
            out_dir,
            install_tools,
        } => web::book(install_tools, out_dir)?,
        Task::Test(options) => return testing::run(options),
        Task::Gen(options) => generate::run(options)?,
        Task::BookExamples { check } => generate::book(check)?,
        Task::Toolchain(task) => toolchain::run(task)?,
        Task::BindingsSetup { github_env } => {
            toolchain::run(toolchain::Task::Bindings { github_env })?
        }
        Task::Odin(task) => odin::run(task)?,
        Task::Fuzz(task) => return fuzz::run(task),
        Task::ReleasePrep { version, skip } => release::prep(version, skip)?,
        Task::Version => println!("{VERSION}"),
        Task::CheckVersion { version } => {
            release::check(&version.map_or_else(|| VERSION.to_owned(), |v| v.to_string()))?
        }
        Task::SetVersion { version } => release::set(&version)?,
        Task::PublishCrates {
            registry,
            dry_run,
            trusted,
        } => release::publish(&registry, dry_run, trusted)?,
        Task::PruneTarget => toolchain::prune()?,
        Task::Cbuild(args) => return args.run(devtool("cbuild")?),
        Task::Smoke(args) => return args.run(devtool("smoke")?),
        Task::Keytables(args) => return args.run(devtool("keytables")?),
        Task::Conformance => println!("{}", conformance()?.display()),
    }
    Ok(0)
}

fn main() -> ExitCode {
    let task = Task::parse();
    let error_code = if matches!(
        task,
        Task::Test(_) | Task::Fuzz(_) | Task::BenchCheck { .. }
    ) {
        2
    } else {
        1
    };
    match run(task) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("xtask: {e:#}");
            ExitCode::from(error_code)
        }
    }
}

#[test]
fn cli_is_consistent() {
    use clap::CommandFactory;
    Task::command().debug_assert();
}

#[test]
fn bench_filters_with_or_without_an_explicit_base() {
    for (args, expected) in [
        (vec!["--", "frame"], None),
        (vec!["v1", "--", "frame"], Some("v1")),
        (vec!["v1", "frame"], Some("v1")),
    ] {
        let Task::BenchCheck { base, filters } =
            Task::try_parse_from(["xtask", "bench-check"].into_iter().chain(args)).unwrap()
        else {
            unreachable!()
        };
        assert_eq!(base.as_deref(), expected);
        assert_eq!(filters, ["frame"]);
    }
}

#[test]
fn workflow_and_local_command_forms_parse() {
    for args in [
        "check fmt clippy core web node-lock",
        "test --bindings --node --no-doc -j 2 -p kui-core,kui-lua -- --ignored",
        "gen --check --skip lua,addons,node",
        "gen --check --only node",
        "smoke --windowed --frames 30 --jobs 2",
        "odin run counter -- --headless",
        "pack-desktop darwin-arm64 target/release/kui --sign --out desktop",
        "pack-ffi --platforms linux-x64 --zig --no-runner",
        "pack-ffi bundle --partial",
        "pack-runner sums target/pack/release",
        "npm-platform-packages --addons addons --runners runners --out dist/npm --pack",
        "publish-crates crates-io --trusted",
        "build-release runner darwin-arm64",
        "mobile downstream aarch64-apple-ios-sim",
    ] {
        Task::try_parse_from(std::iter::once("xtask").chain(args.split_whitespace()))
            .unwrap_or_else(|e| panic!("{args}: {e}"));
    }
    for p in platform::ALL {
        assert!(Task::try_parse_from(["xtask", "pack-runner", p.name()]).is_ok());
    }
    assert!(Task::try_parse_from(["xtask", "pack-ffi", "--platforms", "unknown"]).is_err());
    assert!(Task::try_parse_from(["xtask", "test", "--jobs", "0"]).is_err());
}
