use crate::common::*;
use std::{collections::BTreeMap, num::NonZeroUsize, sync::Mutex, thread, time::Instant};

#[derive(clap::Args)]
pub struct Options {
    /// Maximum number of concurrent test binaries.
    #[arg(short, long)]
    jobs: Option<NonZeroUsize>,
    #[arg(short, long, value_delimiter = ',')]
    package: Vec<String>,
    /// Build the addon, regenerate conformance and run Node tests too.
    #[arg(long)]
    node: bool,
    #[arg(long)]
    no_doc: bool,
    /// Skip the C artifacts for a Rust-only run.
    #[arg(long)]
    no_artifacts: bool,
    /// Look up the pinned Odin and wgpu-native installations with mise.
    #[arg(long)]
    bindings: bool,
    /// Test filters and libtest flags (use -- before flags).
    args: Vec<String>,
}

struct Job {
    key: String,
    command: Command,
}

impl Job {
    fn new(key: String, dir: &Path, mut command: Command) -> Self {
        command.current_dir(dir).env("CARGO_MANIFEST_DIR", dir);
        Self { key, command }
    }
}

fn selection(packages: &[String]) -> Vec<String> {
    if packages.is_empty() {
        return vec!["--workspace".to_string()];
    }
    packages
        .iter()
        .flat_map(|s| ["-p".into(), s.trim().to_string()])
        .collect()
}

fn build(opts: &Options) -> Result<Vec<Job>> {
    let bindings = if opts.bindings {
        crate::toolchain::bindings()?
    } else {
        vec![]
    };
    if !opts.no_artifacts {
        devtool("cbuild")?.envs(bindings.iter().cloned()).run()?;
    }
    let select = selection(&opts.package);
    let core = opts.package.is_empty()
        || cargo()
            .arg("tree")
            .args(&select)
            .args(["-e", "normal,dev", "-i", "kui-core"])
            .output()?
            .status
            .success();
    let features = if core {
        vec!["--features", "kui-core/conformance"]
    } else {
        vec![]
    };
    let mut jobs = vec![];
    for artifact in artifacts(
        cargo()
            .arg("test")
            .args(&select)
            .args(&features)
            .arg("--no-run"),
    )? {
        let Some(bin) = artifact["executable"].as_str() else {
            continue;
        };
        if artifact["profile"]["test"] != true {
            continue;
        }
        let dir = Path::new(
            artifact["manifest_path"]
                .as_str()
                .context("manifest path")?,
        )
        .parent()
        .context("crate directory")?;
        let target = &artifact["target"];
        let name = match target["kind"][0].as_str() {
            Some("lib" | "proc-macro") => "unittests",
            _ => target["name"].as_str().context("target name")?,
        };
        let mut command = cmd(bin);
        command.args(&opts.args);
        jobs.push(Job::new(
            format!("{}::{name}", dir.file_name().unwrap().to_string_lossy()),
            dir,
            command,
        ));
    }
    let root = env::current_dir()?;
    if !opts.no_doc {
        let mut docs = opts.package.clone();
        if !docs.is_empty() {
            let meta = metadata()?;
            let pkgs = meta["packages"].as_array().context("workspace packages")?;
            docs.retain(|name| {
                pkgs.iter().any(|p| {
                    p["name"] == name.trim()
                        && p["targets"]
                            .as_array()
                            .is_some_and(|targets| targets.iter().any(|t| t["doctest"] == true))
                })
            });
        }
        if opts.package.is_empty() || !docs.is_empty() {
            let mut doc = cargo();
            doc.arg("test")
                .args(selection(&docs))
                .args(features)
                .arg("--doc")
                .arg("--")
                .args(&opts.args);
            jobs.push(Job::new("doctests".into(), &root, doc));
        }
    }
    if opts.node {
        let output = artifacts(cargo().args(["build", "-q", "-p", "kui-node"]))?;
        let addon = output
            .iter()
            .find(|a| a["target"]["name"] == "kui_node")
            .and_then(|a| a["filenames"].as_array())
            .and_then(|files| {
                files
                    .iter()
                    .filter_map(Value::as_str)
                    .find(|file| file.ends_with(env::consts::DLL_SUFFIX))
            })
            .context("kui-node addon")?;
        let mut node = npm();
        node.env("KUI_CONFORMANCE", conformance()?)
            .env("KUI_NODE_LIB", addon)
            .env("KUI_CARGO_TARGET_DIR", target()?)
            .arg("test");
        jobs.push(Job::new("node".into(), &root.join("packages/kui"), node));
    }
    let key = match env::consts::OS {
        "windows" => "PATH",
        "macos" => "DYLD_FALLBACK_LIBRARY_PATH",
        _ => "LD_LIBRARY_PATH",
    };
    let sysroot = PathBuf::from(cmd("rustc").args(["--print", "sysroot"]).text()?);
    let host = cmd("rustc").args(["--print", "host-tuple"]).text()?;
    let mut paths = vec![
        sysroot.join("lib/rustlib").join(host).join("lib"),
        sysroot.join("lib"),
        sysroot.join("bin"),
        target()?.join("debug"),
    ];
    paths.extend(
        env::split_paths(&env::var_os(key).unwrap_or_default())
            .filter(|p| !p.as_os_str().is_empty()),
    );
    let loader = env::join_paths(paths)?;
    for job in &mut jobs {
        job.command.envs(bindings.iter().cloned()).env(key, &loader);
    }
    Ok(jobs)
}

struct Outcome {
    key: String,
    seconds: f64,
    ok: bool,
    log: String,
}

fn execute(mut job: Job, logs: &Path) -> Result<Outcome> {
    let start = Instant::now();
    let key = job.key;
    let output = job
        .command
        .output()
        .with_context(|| format!("running {key}"))?;
    let seconds = start.elapsed().as_secs_f64();
    let ok = output.status.success();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    fs::write(logs.join(format!("{}.log", key.replace("::", "."))), &log)?;
    println!(
        "{:6} {seconds:6.2}s {key}",
        if ok { "ok" } else { "FAILED" }
    );
    Ok(Outcome {
        key,
        seconds,
        ok,
        log,
    })
}

fn counts(log: &str) -> [usize; 3] {
    let mut total = [0; 3];
    for line in log.lines() {
        let words: Vec<_> = line.split_whitespace().collect();
        for pair in words.windows(2) {
            let (index, n) = match (words.first().copied(), pair[0], pair[1]) {
                (Some("test"), n, "passed;") => (0, n),
                (Some("test"), n, "failed;") => (1, n),
                (Some("test"), n, "ignored;") => (2, n),
                (Some("ℹ" | "#"), "pass", n) => (0, n),
                (Some("ℹ" | "#"), "fail", n) => (1, n),
                (Some("ℹ" | "#"), "skipped", n) => (2, n),
                _ => continue,
            };
            total[index] += n.parse::<usize>().unwrap_or(0);
        }
    }
    total
}

pub fn run(opts: Options) -> Result<u8> {
    let start = Instant::now();
    let mut jobs = build(&opts)?;
    let limit = opts
        .jobs
        .or_else(|| thread::available_parallelism().ok())
        .map_or(1, NonZeroUsize::get);
    let logs = Path::new("target/test-logs");
    reset_dir(logs)?;
    let times = Path::new("target/test-times.json");
    let mut last: BTreeMap<String, f64> = if times.exists() {
        serde_json::from_str(&read(times)?)?
    } else {
        BTreeMap::new()
    };
    let cost = |j: &Job| last.get(&j.key).copied().unwrap_or(f64::INFINITY);
    jobs.sort_by(|a, b| cost(a).total_cmp(&cost(b)));
    println!("running {} jobs, {limit} at a time", jobs.len());
    let mut results = vec![];
    // Doctests can relink kui_ffi.dll. The Windows activation test needs
    // exclusive foreground focus, and the debugger has short deadlines.
    if cfg!(windows) {
        for key in [
            "doctests",
            "kui-native::windows_activation",
            "kui-cli::test_runner",
        ] {
            if let Some(i) = jobs.iter().position(|j| j.key == key) {
                results.push(execute(jobs.remove(i), logs)?);
            }
        }
    }
    let queue = Mutex::new(jobs);
    let results = Mutex::new(results);
    thread::scope(|scope| -> Result<()> {
        let mut handles = vec![];
        for _ in 0..limit.min(queue.lock().unwrap().len()) {
            handles.push(scope.spawn(|| -> Result<()> {
                loop {
                    let job = queue.lock().unwrap().pop();
                    let Some(job) = job else { return Ok(()) };
                    let outcome = execute(job, logs)?;
                    results.lock().unwrap().push(outcome);
                }
            }));
        }
        for h in handles {
            h.join().unwrap()?;
        }
        Ok(())
    })?;
    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
    let mut total = [0; 3];
    let mut failed = vec![];
    for result in &results {
        last.insert(result.key.clone(), result.seconds);
        for (t, n) in total.iter_mut().zip(counts(&result.log)) {
            *t += n;
        }
        if !result.ok {
            failed.push(&result.key);
            eprintln!("==== {}\n{}", result.key, result.log);
        }
    }
    fs::write(times, serde_json::to_string_pretty(&last)?)?;
    println!("slowest:");
    for r in results.iter().take(5) {
        println!("  {:6.2}s {}", r.seconds, r.key);
    }
    println!(
        "{} passed, {} failed, {} ignored in {:.2}s. Logs in {}",
        total[0],
        total[1],
        total[2],
        start.elapsed().as_secs_f64(),
        logs.display()
    );
    if !failed.is_empty() {
        eprintln!("Failed jobs: {failed:?}");
    }
    Ok((!failed.is_empty()).into())
}

#[test]
fn combines_rust_and_node() {
    assert_eq!(
        counts("test result: ok. 12 passed; 0 failed; 3 ignored;\nℹ pass 2\n# fail 1"),
        [14, 1, 3]
    );
}
