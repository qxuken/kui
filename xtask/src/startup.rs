use crate::common::*;
use regex_lite::Regex;
use std::fmt::Write;

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum App {
    Kawoosh,
    Carnet,
}

fn fixture(app: App) -> String {
    let mut text = String::new();
    match app {
        App::Kawoosh => {
            for i in 0..10000 {
                writeln!(
                    text,
                    "pub fn double_{i:05}(x: usize) -> usize {{ x * 2 + {i} }}"
                )
                .unwrap();
            }
        }
        App::Carnet => {
            text += "# Display audit\n\n";
            for i in 0..20 {
                text += &format!(
                    "## Project {i}\n\nThis is a **short note** with several words and a [link](https://example.org). A second sentence wraps the paragraph when space is tight.\n\n| Item | Progress | Owner | Detail |\n| --- | --- | --- | --- |\n"
                );
                for j in 0..10 {
                    writeln!(
                        text,
                        "| Task {i}-{j} | {}% | Editor | A short note about item {j}. |",
                        j * 10
                    )
                    .unwrap();
                }
                text.push('\n');
            }
        }
    }
    text
}

fn launch(app: App, exe: &Path, file: &Path, home: &Path) -> Result<f64> {
    let out = home.join("perf");
    let mut c = cmd(exe);
    c.env("HOME", home).env("KAWOOSH_PERF_FILE", file);
    for folder in ["config", "cache", "data", "state"] {
        fs::create_dir_all(home.join(folder))?;
        c.env(
            format!("XDG_{}_HOME", folder.to_uppercase()),
            home.join(folder),
        );
    }
    match app {
        App::Kawoosh => c.args(["--exact", "frame_probe", "--nocapture"]),
        App::Carnet => c
            .arg("--native-perf")
            .arg(file)
            .arg(&out)
            .args(["window", "1"]),
    };
    let output = c.output()?;
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    fs::write(home.join("launch.log"), &log)?;
    ensure!(output.status.success(), "{log}");
    match app {
        App::Kawoosh => {
            let row = Regex::new(r"startup .*total=([0-9.]+).*quads=([0-9]+)")?
                .captures(&log)
                .context("missing startup measurements")?;
            ensure!(
                log.contains("32 faces loaded, iosevka on")
                    && log.contains("1 passed")
                    && &row[2] != "0",
                "{log}"
            );
            Ok(row[1].parse()?)
        }
        App::Carnet => {
            let meta: Value = serde_json::from_str(&read(out.join("metadata.json"))?)?;
            let frames = read(out.join("frames.csv"))?;
            ensure!(
                meta["tables"] == 20
                    && meta["laid_out_cells"].as_u64().unwrap_or_default() > 0
                    && frames.lines().count() >= 3,
                "invalid Carnet recording in {}",
                out.display()
            );
            let mut lines = frames.lines();
            let columns = lines.next().unwrap();
            let values = lines.next().unwrap();
            let number = |key: &str| -> Result<f64> {
                let i = columns
                    .split(',')
                    .position(|s| s == key)
                    .context("missing frame column")?;
                Ok(values
                    .split(',')
                    .nth(i)
                    .context("missing measurement")?
                    .parse()?)
            };
            Ok(number("frame_started_ms")? + number("cpu_total_ms")?)
        }
    }
}

pub fn run(app: App, before: PathBuf, after: PathBuf, output: PathBuf, pairs: usize) -> Result<()> {
    ensure!(
        pairs > 0 && !output.exists(),
        "choose a positive pair count and new output directory"
    );
    let before = before
        .canonicalize()
        .context("locating before executable")?;
    let after = after.canonicalize().context("locating after executable")?;
    let root = std::path::absolute(output)?;
    fs::create_dir_all(&root)?;
    let file = root.join(match app {
        App::Kawoosh => "sample.rs",
        App::Carnet => "note.md",
    });
    fs::write(&file, fixture(app))?;
    let mut csv = String::from("pair,before_ms,after_ms,delta_ms\n");
    let mut columns = [vec![], vec![], vec![]];
    for i in 1..=pairs {
        let mut times = [0.; 2];
        for side in [1 - i % 2, i % 2] {
            times[side] = launch(
                app,
                [&before, &after][side],
                &file,
                &root.join(format!("{i}-{side}")),
            )?;
        }
        let [a, b] = times;
        writeln!(csv, "{i},{a},{b},{}", b - a)?;
        for (col, value) in columns.iter_mut().zip([a, b, b - a]) {
            col.push(value);
        }
    }
    fs::write(root.join("pairs.csv"), csv)?;
    for (name, mut col) in ["before", "after", "delta"].into_iter().zip(columns) {
        col.sort_by(f64::total_cmp);
        println!(
            "{name} median: {:.3} ms",
            (col[(pairs - 1) / 2] + col[pairs / 2]) / 2.
        );
    }
    Ok(())
}
