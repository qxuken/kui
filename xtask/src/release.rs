use crate::{common::*, generate};
use regex_lite::Regex;
use semver::Version;

const BACKEND: &str = "third_party/winit/Cargo.toml";
const SETUP: &str = "docs/book/src/setup.md";
const PACKAGES: [&str; 2] = ["packages/kui", "packages/kui-cli"];
const PIN: &str = r#"(?m)^(kui-native = (?:\{ version = )?)"([^"]+)""#;

fn heading(text: &str) -> &str {
    text.lines()
        .find(|l| l.starts_with("## "))
        .unwrap_or_default()
        .trim()
}

pub fn check_node_lock(version: &str) -> Result<()> {
    let lock: Value = serde_json::from_str(&read("examples/node/package-lock.json")?)?;
    let linked = &lock["packages"]["../../packages/kui"]["version"];
    ensure!(
        linked == version,
        "examples/node/package-lock.json records {linked}, expected {version}"
    );
    Ok(())
}

pub fn check(version: &str) -> Result<()> {
    let mut bad = vec![];
    let backend = manifest(BACKEND)?;
    let pin = format!(
        "={}",
        backend["package"]["version"]
            .as_str()
            .context("backend version")?
    );
    for pkg in metadata()?["packages"]
        .as_array()
        .context("workspace metadata")?
    {
        let name = pkg["name"].as_str().context("package name")?;
        let android =
            pkg["publish"] == serde_json::json!([]) && !pkg["metadata"]["android"].is_null();
        if !android && pkg["version"] != version {
            bad.push(format!("{name} is {}", pkg["version"]));
        }
        for dep in pkg["dependencies"].as_array().context("dependencies")? {
            let dep_name = dep["name"].as_str().context("dependency name")?;
            let req = dep["req"].as_str().context("requirement")?;
            if dep_name == "kui-winit" {
                if req != pin {
                    bad.push(format!("{name} requires {dep_name} {req}, expected {pin}"));
                }
            } else if dep_name.starts_with("kui")
                && dep_name != name
                && !(dep["kind"] == "dev" && req == "*" && !dep["path"].is_null())
                && req.trim_start_matches('^') != version
            {
                bad.push(format!("{name} requires {dep_name} {req}"));
            }
        }
    }
    for pkg in PACKAGES {
        let json: Value = serde_json::from_str(&read(format!("{pkg}/package.json"))?)?;
        if json["version"] != version {
            bad.push(format!("{pkg} is {}", json["version"]));
        }
    }
    if let Err(e) = check_node_lock(version) {
        bad.push(e.to_string());
    }
    let log = read("CHANGELOG.md")?;
    let top = heading(&log);
    if !top.split_whitespace().any(|w| w == version) || top.to_lowercase().contains("unreleased") {
        bad.push(format!("CHANGELOG.md heading {top}"));
    }
    if Regex::new(PIN)?
        .captures(&read(SETUP)?)
        .is_none_or(|c| &c[2] != version)
    {
        bad.push(format!("check kui-native in {SETUP}"));
    }
    ensure!(
        bad.is_empty(),
        "version mismatch, expected {version}:\n{}",
        bad.join("\n")
    );
    println!("all manifests and the changelog at {version}");
    Ok(())
}

fn edit(path: &str, change: impl FnOnce(&str) -> String) -> Result<()> {
    let text = read(path)?;
    let updated = change(&text);
    if text != updated {
        fs::write(path, updated)?;
    }
    Ok(())
}

pub fn set(version: &Version) -> Result<()> {
    let v = version.to_string();
    let pattern =
        Regex::new(r#"(?m)^((?:kui(?:-[a-z0-9]+)? = \{ path = "[^"]+", )?version = )"[^"]+""#)?;
    let replacement = format!("$1\"{v}\"");
    for path in [
        "Cargo.toml",
        "crates/kui-wgpu/Cargo.toml",
        "crates/kui-web/Cargo.toml",
    ] {
        edit(path, |s| {
            pattern.replace_all(s, replacement.as_str()).into_owned()
        })?;
    }
    let today = time::OffsetDateTime::now_local()
        .unwrap_or_else(|_| time::OffsetDateTime::now_utc())
        .date();
    edit("CHANGELOG.md", |s| {
        let top = heading(s);
        if top.ends_with(" (unreleased)") {
            s.replacen(top, &format!("## {v} ({today})"), 1)
        } else {
            s.to_owned()
        }
    })?;
    let pin = Regex::new(PIN)?;
    for path in [SETUP, "README.md", "docs/releasing.md"] {
        edit(path, |s| {
            pin.replace_all(s, replacement.as_str()).into_owned()
        })?;
    }
    let slug = v.replace('.', "");
    edit("docs/howto.md", |s| {
        s.replace(&format!("#{slug}-unreleased"), &format!("#{slug}-{today}"))
    })?;
    for pkg in PACKAGES {
        npm()
            .current_dir(pkg)
            .args([
                "version",
                "--no-git-tag-version",
                "--allow-same-version",
                &v,
            ])
            .run()?;
    }
    npm()
        .current_dir("examples/node")
        .args([
            "install",
            "--package-lock-only",
            "--offline",
            "--no-audit",
            "--no-fund",
            "--silent",
        ])
        .run()?;
    cargo()
        .args(["update", "--workspace", "--offline", "--quiet"])
        .run()?;
    generate::docs(false)?;
    check(&v)
}

pub fn prep(version: Option<Version>, mut skip: Vec<String>) -> Result<()> {
    let fmt = !skip.iter().any(|s| s == "fmt");
    skip.retain(|s| s != "fmt");
    generate::validate(&skip)?;
    let status = || {
        cmd("git")
            .args(["status", "--porcelain", "--untracked-files=all"])
            .text()
    };
    let dirty = status()?;
    ensure!(
        dirty.is_empty(),
        "release prep needs a clean tree:\n{dirty}"
    );
    if let Some(v) = &version {
        ensure!(
            heading(&read("CHANGELOG.md")?) == format!("## {v} (unreleased)"),
            "expected top CHANGELOG.md heading ## {v} (unreleased)"
        );
    }
    let formatted = if fmt {
        cargo().args(["fmt", "--all"]).run()
    } else {
        println!("skip fmt");
        Ok(())
    };
    let generated = generate::run(generate::Options {
        check: false,
        skip,
        only: vec![],
    });
    let changed = status()?;
    ensure!(
        changed.is_empty(),
        "regenerated files need review before release:\n{changed}"
    );
    formatted?;
    generated?;
    if let Some(v) = version {
        set(&v)?;
        println!(
            "Check main CI, run cargo xtask test --node, record Native verification, then commit, tag v{v} and push main and v{v}."
        );
    }
    Ok(())
}

const CRATES: &[&str] = &[
    "kui-derive",
    "kui-value",
    "kui-channel",
    "kui-trace",
    "kui-core",
    "kui-access",
    "kui-metal",
    "kui-wgpu",
    "kui-dx11",
    "kui-web",
    "kui-native",
    "kui-lua",
    "kui-kit",
    "kui-ffi",
];

#[derive(PartialEq, Eq)]
enum RegistryState {
    New,
    Pending,
    Published,
}

fn registry_state(name: &str, version: &str) -> Result<RegistryState> {
    let url = format!(
        "https://index.crates.io/{}/{}/{name}",
        &name[..2],
        &name[2..4]
    );
    let response = cmd("curl")
        .args([
            "-sSL",
            "--retry",
            "3",
            "-w",
            "\n%{http_code}",
            "-A",
            "kui-release (xtask)",
            &url,
        ])
        .text()?;
    let (body, status) = response
        .rsplit_once('\n')
        .unwrap_or(("", response.as_str()));
    ensure!(
        matches!(status, "200" | "404"),
        "registry returned {status} for {name}"
    );
    if status == "404" {
        return Ok(RegistryState::New);
    }
    ensure!(!body.is_empty(), "empty index entry for {name}");
    for line in body.lines() {
        if serde_json::from_str::<Value>(line)?["vers"] == version {
            return Ok(RegistryState::Published);
        }
    }
    Ok(RegistryState::Pending)
}

fn check_trusted(backend: &RegistryState, pending: &[&str], new: &[&str]) -> Result<()> {
    if *backend != RegistryState::New && new.is_empty() {
        return Ok(());
    }
    let mut commands = vec![];
    let mut names = new.to_vec();
    if *backend != RegistryState::Published {
        commands.push(format!(
            "cargo publish --manifest-path {BACKEND} --registry crates-io"
        ));
        if *backend == RegistryState::New {
            names.insert(0, "kui-winit");
        }
    }
    // Cargo verifies optional dependencies too. Include the pending prefix
    // through the last new crate, leaving the rest for the trusted run.
    if let Some(last) = pending.iter().rposition(|name| new.contains(name)) {
        commands.push(format!(
            "cargo publish -p {} --registry crates-io",
            pending[..=last].join(" -p ")
        ));
    }
    bail!(
        "trusted publishing cannot create {}. Run with a personal token from the tag:\n{}\nConfigure release.yml as each new crate's trusted publisher and retry (docs/releasing.md)",
        names.join(", "),
        commands.join("\n")
    )
}

pub fn publish(registry: &str, dry_run: bool, trusted: bool) -> Result<()> {
    ensure!(registry == "crates-io", "expected crates-io");
    let backend = manifest(BACKEND)?;
    let backend = registry_state(
        "kui-winit",
        backend["package"]["version"]
            .as_str()
            .context("backend version")?,
    )?;
    let mut pending = vec![];
    let mut new = vec![];
    for &name in CRATES {
        let state = if dry_run {
            RegistryState::Pending
        } else {
            registry_state(name, VERSION)?
        };
        if state != RegistryState::Published {
            pending.push(name);
        }
        if state == RegistryState::New {
            new.push(name);
        }
    }
    if trusted && !dry_run {
        check_trusted(&backend, &pending, &new)?;
    }
    let packages = pending
        .into_iter()
        .flat_map(|name| ["-p", name])
        .collect::<Vec<_>>();
    let publish = |args: &[&str]| {
        cargo()
            .arg("publish")
            .args(dry_run.then_some("--dry-run"))
            .args(args)
            .args(["--registry", registry])
            .run()
    };
    if backend != RegistryState::Published {
        publish(&["--manifest-path", BACKEND])?;
    }
    if !packages.is_empty() {
        publish(&packages)?;
    }
    Ok(())
}

#[test]
fn bootstrap_includes_only_required_prefix() {
    let err = check_trusted(&RegistryState::New, &["a", "b", "c", "d"], &["b", "c"])
        .unwrap_err()
        .to_string();
    assert!(err.contains("kui-winit, b, c"));
    assert!(err.contains("cargo publish --manifest-path"));
    assert!(err.contains("cargo publish -p a -p b -p c --registry crates-io"));
}
