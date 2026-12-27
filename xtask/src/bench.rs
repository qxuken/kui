use crate::common::*;
use regex_lite::Regex;
use std::collections::{BTreeMap, BTreeSet};

const GUARDED: &[&str] = &[
    "frame_10k_rects",
    "frame_1k_typical",
    "frame_10k_rects_with_text_and_hits",
    "deep_nesting_64_levels",
    "frame_10k_segments",
    "frame_10k_rects_with_access_tree",
    "list_10k_rows_virtual",
    "frame_1k_curves",
    "frame_1k_rules",
];
type Rows = BTreeMap<String, f64>;

fn parse(text: &str) -> Result<Rows> {
    let mut rows = Rows::new();
    let value = Regex::new(r"^([0-9.]+)\s*(ns|µs|us|ms|s)$")?;
    for line in text
        .lines()
        .filter(|l| l.starts_with("├─ ") || l.starts_with("╰─ "))
    {
        let mut cols = line.split('│');
        let name = cols
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .context("missing benchmark name")?;
        let median = cols
            .nth(1)
            .and_then(|s| value.captures(s.trim()))
            .with_context(|| format!("cannot read median: {line}"))?;
        let scale = match &median[2] {
            "s" => 1e9,
            "ms" => 1e6,
            "us" | "µs" => 1e3,
            _ => 1.,
        };
        rows.insert(name.into(), median[1].parse::<f64>()? * scale);
    }
    ensure!(!rows.is_empty(), "no Divan rows");
    Ok(rows)
}

fn duration(n: f64) -> String {
    let (scale, unit) = [(1e9, "s"), (1e6, "ms"), (1e3, "µs")]
        .into_iter()
        .find(|(s, _)| n >= *s)
        .unwrap_or((1., "ns"));
    let x = n / scale;
    let digits = if x >= 100. {
        0
    } else if x >= 10. {
        1
    } else {
        2
    };
    format!("{x:.digits$} {unit}")
}

// Flag changes to helpers reachable from a row as well as the row itself.
// This is a source comparison aid, not a substitute for reviewing the diff.
fn items(src: &str) -> BTreeMap<String, String> {
    let decl = Regex::new(r"^(?:pub )?(?:fn|struct|impl|const)\s+([a-zA-Z_]\w*)").unwrap();
    let mut map = BTreeMap::<String, String>::new();
    let mut name = None;
    for line in src.lines() {
        if let Some(m) = decl.captures(line) {
            name = Some(m[1].to_string());
        }
        let line = line.split("//").next().unwrap().trim_end();
        if let Some(key) = &name
            && !line.is_empty()
            && !line.trim_start().starts_with("#[")
        {
            let entry = map.entry(key.clone()).or_default();
            entry.push_str(line);
            entry.push('\n');
        }
    }
    map
}

fn touched(
    name: &str,
    base: &BTreeMap<String, String>,
    head: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut todo = vec![name];
    let mut seen = BTreeSet::new();
    let mut changed = vec![];
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        if base.get(id) != head.get(id) {
            changed.push(id.to_owned());
        }
        if let Some(body) = head.get(id) {
            todo.extend(
                body.split(|c: char| !c.is_alphanumeric() && c != '_')
                    .filter(|s| head.contains_key(*s)),
            );
        }
    }
    changed.sort();
    changed
}

fn setting(name: &str, default: &str) -> String {
    env::var(name)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default.to_owned())
}

fn pct(a: f64, b: f64) -> f64 {
    (b - a) / a * 100.
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Unreadable,
    Slower,
    Ok,
}

fn classify(change: f64, spread: Option<f64>, tolerance: f64) -> Verdict {
    if spread.is_none_or(|s| s > tolerance) {
        Verdict::Unreadable
    } else if change > tolerance {
        Verdict::Slower
    } else {
        Verdict::Ok
    }
}

fn previous_tag() -> Result<String> {
    let describe = |rev: &str| {
        cmd("git")
            .args(["describe", "--tags", "--match", "v*", "--abbrev=0", rev])
            .text()
            .context("no previous v* tag, supply a base ref")
    };
    let latest = describe("HEAD")?;
    let commit = cmd("git")
        .args(["rev-parse", &format!("{latest}^{{commit}}")])
        .text()?;
    if commit == cmd("git").args(["rev-parse", "HEAD"]).text()? {
        describe("HEAD^")
    } else {
        Ok(latest)
    }
}

pub fn run(base: Option<String>, filters: Vec<String>) -> Result<u8> {
    let tolerance = setting("KUI_BENCH_TOLERANCE", "10")
        .parse::<f64>()
        .context("KUI_BENCH_TOLERANCE")?;
    ensure!(
        tolerance.is_finite() && tolerance >= 0.,
        "expected a nonnegative tolerance"
    );
    let units = setting("CARGO_PROFILE_BENCH_CODEGEN_UNITS", "1");
    let bench = setting("KUI_BENCH", "frame");
    let file = format!("crates/kui-core/benches/{bench}.rs");
    let head_src = read(&file)?;
    let base = match base {
        Some(b) => b,
        None => previous_tag()?,
    };
    let sha = cmd("git")
        .args([
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{base}^{{commit}}"),
        ])
        .text()?;
    let head = cmd("git").args(["rev-parse", "HEAD"]).text()?;
    ensure!(sha != head, "base {base} is HEAD");
    if !cmd("git")
        .args(["diff", "--quiet", "HEAD", "--", "crates/kui-core"])
        .status()?
        .success()
    {
        eprintln!("Uncommitted changes in kui-core are included in HEAD measurements");
    }
    let base_src = cmd("git").args(["show", &format!("{sha}:{file}")]).text()?;
    let work = Path::new("target/bench-base");
    let logs = Path::new("target/bench-check");
    fs::create_dir_all(logs)?;
    fs::write(logs.join(format!("{bench}.rs.base")), &base_src)?;
    if work.join(".git").is_file() {
        let status = cmd("git")
            .arg("-C")
            .arg(work)
            .args(["status", "--porcelain"])
            .text()?;
        ensure!(
            status.is_empty(),
            "benchmark worktree {} has local edits:\n{status}",
            work.display()
        );
        cmd("git")
            .arg("-C")
            .arg(work)
            .args(["checkout", "--quiet", "--detach", &sha])
            .run()?;
    } else {
        cmd("git")
            // --force permits reusing this specific missing registration after
            // cargo clean, without pruning any unrelated worktrees.
            .args(["worktree", "add", "--quiet", "--detach", "--force"])
            .arg(work)
            .arg(&sha)
            .run()?;
    }
    println!(
        "{bench}: HEAD {} against {base} {}, tolerance {tolerance}%, {units} codegen unit(s)",
        &head[..7],
        &sha[..7]
    );
    let sides = [("base", work), ("head", Path::new("."))];
    let base_target = std::path::absolute(work)?.join("target");
    let build = |dir: &Path| {
        let mut c = cargo();
        if dir == work {
            c.env("CARGO_TARGET_DIR", &base_target);
        }
        c.current_dir(dir)
            .env("CARGO_PROFILE_BENCH_CODEGEN_UNITS", &units)
            .args(["bench", "--quiet", "-p", "kui-core", "--bench", &bench]);
        c
    };
    for (_, dir) in sides {
        build(dir).arg("--no-run").run()?;
    }
    let mut runs = vec![];
    for i in 1..=2 {
        for (side, dir) in sides {
            println!("{side} run {i}");
            let output = build(dir)
                .args(["--", "--color", "never"])
                .args(&filters)
                .output()?;
            let log = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            fs::write(logs.join(format!("{side}-{i}.txt")), &log)?;
            ensure!(output.status.success(), "{log}");
            runs.push(parse(&log)?);
        }
    }
    let (b, h) = (&runs[2], &runs[3]);
    let guards = if bench == "frame" { GUARDED } else { &[] };
    let old = items(&base_src);
    let new = items(&head_src);
    let mut names = h.keys().collect::<Vec<_>>();
    names.sort_by_key(|s| {
        (
            !guards.contains(&s.as_str()),
            s.to_lowercase().replace('_', " "),
        )
    });
    let mut noisy = vec![];
    let mut failed = vec![];
    let mut worst = 0.0_f64;
    println!("| bench | {base} | HEAD | change | run-to-run | source |\n|---|---|---|---|---|---|");
    for name in names {
        let Some(&before) = b.get(name) else { continue };
        let after = h[name];
        let delta = pct(before, after);
        let noise = runs[0]
            .get(name)
            .zip(runs[1].get(name))
            .map(|(&a, &b)| pct(a, before).abs().max(pct(b, after).abs()));
        let guarded = guards.contains(&name.as_str());
        let verdict = if guarded {
            worst = worst.max(noise.unwrap_or_default());
            match classify(delta, noise, tolerance) {
                Verdict::Unreadable => {
                    noisy.push(name);
                    "unreadable"
                }
                Verdict::Slower => {
                    failed.push(name);
                    "**slower**"
                }
                Verdict::Ok => "ok",
            }
        } else {
            ""
        };
        let changes = touched(name, &old, &new);
        let source = if changes.is_empty() {
            String::from("same")
        } else {
            format!("touched: {}", changes.join(", "))
        };
        let spread = noise.map_or_else(|| "—".to_string(), |s| format!("±{s:.1}%"));
        let mark = if guarded { " (guarded)" } else { "" };
        println!(
            "| `{name}`{mark} | {} | {} | {delta:+.1}% {verdict} | {spread} | {source} |",
            duration(before),
            duration(after)
        );
    }
    for (side, a, b) in [("HEAD", h, b), (&base[..], b, h)] {
        for name in a.keys().filter(|n| !b.contains_key(*n)) {
            println!("Only at {side}: {name}");
        }
    }
    println!(
        "Worst guarded spread {worst:.1}%. Logs in {}",
        logs.display()
    );
    if old != new {
        println!(
            "Benchmark source changed. Review git diff {base} -- {file} before judging touched rows."
        );
    }
    println!(
        "docs/performance.md on {} {}, {}, {units} codegen unit(s)",
        env::consts::ARCH,
        env::consts::OS,
        cmd("rustc").arg("-V").text()?
    );
    println!("| bench | what it holds | median |\n|---|---|---|");
    let mut left = h.clone();
    let pattern = Regex::new(r"^\| `([a-zA-Z0-9_]+)` \| (.*) \| ~[^|]+ \|$")?;
    for m in read("docs/performance.md")?
        .lines()
        .filter_map(|l| pattern.captures(l))
    {
        if let Some(n) = left.remove(&m[1]) {
            println!("| `{}` | {} | ~{} |", &m[1], &m[2], duration(n));
        }
    }
    for (name, n) in left {
        println!("| `{name}` | (not documented yet) | ~{} |", duration(n));
    }
    let missing = guards
        .iter()
        .filter(|&&name| !h.contains_key(name))
        .collect::<Vec<_>>();
    if !missing.is_empty() || !failed.is_empty() {
        eprintln!("FAIL: slower {failed:?}, missing {missing:?}");
        return Ok(1);
    }
    if !noisy.is_empty() {
        eprintln!("INCONCLUSIVE: {noisy:?}");
        return Ok(2);
    }
    let judged = guards.iter().filter(|&&name| b.contains_key(name)).count();
    if judged == 0 {
        println!("No guarded rows in common. No verdict.");
    } else {
        println!(
            "No regressions detected ({judged} of {} guarded rows compared)",
            guards.len()
        );
    }
    Ok(0)
}

#[test]
fn normalizes_units_and_excludes_noisy_regressions() -> Result<()> {
    let rows = parse("├─ a  1 ns │ 3 ns │ 2 µs │\n╰─ b │ 1 ms │ 2.5 ms │")?;
    assert_eq!(rows["a"], 2000.);
    assert_eq!(rows["b"], 2_500_000.);
    assert_eq!(classify(12., Some(11.), 10.), Verdict::Unreadable);
    assert_eq!(classify(12., Some(1.), 10.), Verdict::Slower);
    assert_eq!(classify(10., Some(1.), 10.), Verdict::Ok);
    Ok(())
}

#[test]
fn source_comparison_reaches_helpers() {
    let old = items("fn a() { b() }\nfn b() { 1 }");
    let new = items("fn a() { b() }\nfn b() { 2 }");
    assert_eq!(touched("a", &old, &new), ["b"]);
}
