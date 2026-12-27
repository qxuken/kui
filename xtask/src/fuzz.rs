use crate::common::*;
use std::time::SystemTime;

#[derive(clap::Subcommand)]
pub enum Task {
    List,
    Run {
        target: String,
        #[arg(long, default_value_t = 0)]
        time: u64,
        #[arg(short, long, default_value_t = 1)]
        jobs: usize,
    },
    All {
        #[arg(long, default_value_t = 300)]
        time: u64,
        #[arg(short, long, default_value_t = 1)]
        jobs: usize,
    },
    Keep {
        target: String,
        artifact: PathBuf,
        name: String,
    },
}

fn targets() -> Result<Vec<String>> {
    manifest("fuzz/Cargo.toml")?["bin"]
        .as_array()
        .context("fuzz targets")?
        .iter()
        .map(|t| Ok(t["name"].as_str().context("target name")?.to_owned()))
        .collect()
}

fn command(action: &str, target: &str) -> Result<Command> {
    let pin = env::var("KUI_FUZZ_TOOLCHAIN").unwrap_or(crate::toolchain::nightly()?);
    let mut c = cmd("rustup");
    c.env_remove("CARGO")
        .args(["run", &pin, "cargo", "fuzz", action, "--fuzz-dir"])
        .arg(env::current_dir()?.join("fuzz"))
        .args(["--features", "libfuzzer", target]);
    Ok(c)
}

fn one(name: &str, seconds: u64, jobs: usize) -> Result<bool> {
    let root = env::current_dir()?.join("fuzz");
    let corpus = root.join("corpus").join(name);
    fs::create_dir_all(&corpus)?;
    let mut c = command("run", name)?;
    c.arg(corpus);
    for dir in ["seeds", "regressions"] {
        let path = root.join(dir).join(name);
        if path.is_dir() {
            c.arg(path);
        }
    }
    let max = match name {
        "scenes" => 512,
        "events" => 2048,
        "cells" => 151,
        "rows" => 194,
        "sliders" => 67,
        "frames" => 36,
        "text_edits" => 273,
        _ => 65536,
    };
    c.args(["--", "-rss_limit_mb=2560", "-print_final_stats=1"])
        .arg(format!("-max_len={max}"));
    if max != 65536 {
        c.arg("-len_control=0");
    }
    c.arg(if name == "decode" {
        "-timeout=60"
    } else {
        "-timeout=10"
    });
    if seconds > 0 {
        c.arg(format!("-max_total_time={seconds}"));
    }
    if jobs > 1 {
        c.arg(format!("-fork={jobs}")).arg("-ignore_crashes=0");
    }
    let start = SystemTime::now();
    if c.status()?.success() {
        return Ok(true);
    }
    let mut found = false;
    let dir = root.join("artifacts").join(name);
    if dir.exists() {
        for entry in files(dir)? {
            if entry.metadata()?.modified()? >= start {
                found = true;
                eprintln!("{name}: input at {}", entry.display());
            }
        }
    }
    ensure!(
        found,
        "{name} exited without an artifact, check the build and cargo-fuzz"
    );
    Ok(false)
}

fn minimized(log: &str) -> Option<PathBuf> {
    log.lines()
        .rev()
        .filter_map(|line| {
            let (_, path) = line
                .split_once("Minimized artifact:")
                .or_else(|| line.split_once("-exact_artifact_path="))?;
            let path = path.trim();
            let (prefix, hash) = path.split_once("minimized-from-")?;
            let hash = hash.split(|c: char| !c.is_ascii_hexdigit()).next()?;
            Some(PathBuf::from(format!("{prefix}minimized-from-{hash}")))
        })
        .find(|path| path.is_file())
}

pub fn run(task: Task) -> Result<u8> {
    let all = targets()?;
    if let Task::Run { target, .. } | Task::Keep { target, .. } = &task {
        ensure!(
            all.contains(target),
            "unknown target {target}, expected one of {}",
            all.join(", ")
        );
    }
    match task {
        Task::List => println!("{}", all.join("\n")),
        Task::Keep {
            target,
            artifact,
            name,
        } => {
            ensure!(
                Path::new(&name).file_name() == Some(name.as_ref()),
                "expected a filename"
            );
            let artifact = artifact.canonicalize().context("locating crash artifact")?;
            let output = command("tmin", &target)?.arg(&artifact).output()?;
            let log = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            ensure!(
                output.status.success(),
                "cargo fuzz tmin failed ({}):\n{log}",
                output.status
            );
            let small = minimized(&log).unwrap_or_else(|| {
                eprintln!("tmin did not minimize the input. Keeping the original artifact.");
                artifact
            });
            let dest = Path::new("fuzz/regressions").join(target).join(name);
            copy(small, &dest)?;
            println!("kept {}", dest.display());
        }
        Task::Run { target, time, jobs } => return Ok((!one(&target, time, jobs)?).into()),
        Task::All { time, jobs } => {
            let mut failed = false;
            for name in all {
                failed |= !one(&name, time, jobs)?;
            }
            return Ok(failed.into());
        }
    }
    Ok(0)
}

#[test]
fn picks_existing_minimized_artifact_with_spaces() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("artifacts with spaces");
    fs::create_dir(&dir)?;
    let file = dir.join("minimized-from-a012");
    let log = format!(
        "Minimized artifact: {}\n-exact_artifact_path=minimized-from-abcdef",
        file.display()
    );
    assert_eq!(minimized(&log), None);
    fs::write(&file, "smaller")?;
    assert_eq!(minimized(&log), Some(file));
    Ok(())
}
