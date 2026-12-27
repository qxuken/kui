use crate::{
    common::*,
    platform::{ALL, Platform, Selection},
};
use semver::Version;
use serde_json::json;
use std::collections::BTreeMap;

const MAIN: [&str; 2] = ["kui", "kui-cli"];
const REGISTRY: &str = "https://registry.npmjs.org/";
const FLAGS: [&str; 3] = [
    "--registry",
    REGISTRY,
    "--@qxuken:registry=https://registry.npmjs.org/",
];
const PLACEHOLDER: &str = "0.0.0-bootstrap.0";

fn order(platforms: &[Platform]) -> Vec<String> {
    platforms
        .iter()
        .flat_map(|p| MAIN.map(|name| format!("{name}-{}", p.name())))
        .chain(MAIN.map(String::from))
        .collect()
}

#[derive(clap::Args)]
pub struct Stage {
    #[arg(long, default_value = "packages/kui/prebuilds")]
    addons: PathBuf,
    #[arg(long, default_value = "target/pack/runner")]
    runners: PathBuf,
    #[arg(long, default_value = "dist/npm")]
    out: PathBuf,
    #[command(flatten)]
    platforms: Selection,
    #[arg(long)]
    pack: bool,
}

fn write_manifest(dir: &Path, value: &Value) -> Result<()> {
    fs::write(
        dir.join("package.json"),
        serde_json::to_string_pretty(value)? + "\n",
    )?;
    Ok(())
}

fn stage_main(src: &Path, out: &Path, name: &str) -> Result<()> {
    let dst = out.join(name);
    // Preserve conditional export order without enabling preserve_order
    // across the workspace, where test snapshots rely on sorted JSON keys.
    use serde_json::value::{RawValue, to_raw_value};
    let source = read(src.join("package.json"))?;
    let mut pkg: BTreeMap<String, &RawValue> = serde_json::from_str(&source)?;
    let files: Vec<String> = serde_json::from_str(pkg.get("files").context("npm files")?.get())?;
    for file in files
        .iter()
        .map(String::as_str)
        .chain(["README.md", "LICENSE"])
    {
        let file = file.trim_end_matches('/');
        copy(src.join(file), dst.join(file))?;
    }
    pkg.remove("scripts");
    pkg.remove("devDependencies");
    let version = to_raw_value(VERSION)?;
    let optional = to_raw_value(
        &ALL.map(|p| (format!("@qxuken/{name}-{}", p.name()), VERSION))
            .into_iter()
            .collect::<BTreeMap<_, _>>(),
    )?;
    pkg.insert("version".into(), &version);
    pkg.insert("optionalDependencies".into(), &optional);
    fs::write(
        dst.join("package.json"),
        serde_json::to_string_pretty(&pkg)? + "\n",
    )?;
    Ok(())
}

fn stage_platform(out: &Path, p: Platform, package: &str, source: &Path) -> Result<()> {
    let platform = p.name();
    let (os, cpu) = platform.split_once('-').unwrap();
    let dir = out.join(format!("{package}-{platform}"));
    let name = format!("@qxuken/{package}-{platform}");
    let (what, file) = if package == "kui" {
        copy_into(source, &dir)?;
        ("The kui Node addon", "kui_node.node".to_owned())
    } else {
        let bin = dir.join("bin");
        fs::create_dir_all(&bin)?;
        crate::platform::extract(source, &bin, Some(p.exe()))?;
        ensure!(bin.join(p.exe()).is_file(), "missing runner for {platform}");
        if !cfg!(windows) {
            cmd("chmod").arg("755").arg(bin.join(p.exe())).run()?;
        }
        ("The kui runner", format!("bin/{}", p.exe()))
    };
    let mut pkg = json!({
        "name":name,"version":VERSION,"description":format!("{what} for {platform}"),
        "license":"MIT","repository":{"type":"git","url":"https://github.com/qxuken/kui","directory":format!("packages/{package}")},
        "publishConfig":{"access":"public","registry":REGISTRY},
        "os":[os],"cpu":[cpu],"files":[file],"preferUnplugged":true,
    });
    if os == "linux" {
        pkg["libc"] = json!(["glibc"]);
    }
    write_manifest(&dir, &pkg)?;
    fs::write(
        dir.join("README.md"),
        format!(
            "# {name}\n\n{what} for {platform}. Install [@qxuken/{package}](https://www.npmjs.com/package/@qxuken/{package}). npm selects this optional dependency for your platform.\n"
        ),
    )?;
    copy_into("LICENSE", &dir)
}

pub fn stage(args: Stage) -> Result<()> {
    let platforms = args.platforms.selected()?;
    let out = std::path::absolute(&args.out)?;
    fs::create_dir_all(&out)?;
    ensure!(
        !out.canonicalize()?
            .starts_with(Path::new("packages").canonicalize()?),
        "use a separate staging directory"
    );
    let tmp = tempfile::tempdir_in(&out)?;
    for &p in platforms {
        let asset = p.asset();
        let runner = std::iter::once(args.runners.clone())
            .chain(files(&args.runners)?)
            .map(|d| d.join(&asset))
            .find(|p| p.is_file())
            .with_context(|| format!("missing {asset}"))?;
        stage_platform(
            tmp.path(),
            p,
            "kui",
            &args.addons.join(p.name()).join("kui_node.node"),
        )?;
        stage_platform(tmp.path(), p, "kui-cli", &runner)?;
    }
    cmd("node")
        .current_dir("packages/kui")
        .arg("prepack.mjs")
        .run()?;
    for name in MAIN {
        stage_main(&Path::new("packages").join(name), tmp.path(), name)?;
    }
    let names = order(platforms);
    // Only replace a directory produced by an earlier staging run. An
    // accidental --out .. could otherwise select the checkout itself.
    for name in &names {
        let dir = out.join(name);
        if dir.exists() {
            let old: Value = serde_json::from_str(&read(dir.join("package.json"))?)?;
            ensure!(
                old["name"] == format!("@qxuken/{name}") && old.get("scripts").is_none(),
                "refusing to replace unrelated directory {}",
                dir.display()
            );
        }
    }
    for name in &names {
        let dir = out.join(name);
        if dir.exists() {
            fs::remove_dir_all(&dir)?;
        }
        fs::rename(tmp.path().join(name), &dir)?;
        if args.pack {
            npm()
                .current_dir(&dir)
                .args(["pack", "--silent", "--pack-destination"])
                .arg(&out)
                .run()?;
        }
    }
    println!(
        "Staged {VERSION} in {} in publish order:\n{}",
        out.display(),
        names.join("\n")
    );
    Ok(())
}

fn tags(pkg: &str) -> Result<BTreeMap<String, String>> {
    let output = npm().args(["dist-tag", "ls", pkg]).args(FLAGS).output()?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        ensure!(
            err.contains("E404") || err.contains("404 Not Found"),
            "npm dist-tag ls {pkg}: {err}"
        );
        return Ok(BTreeMap::new());
    }
    Ok(String::from_utf8(output.stdout)?
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().into(), v.trim().into()))
        .collect())
}

fn tarballs(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    order(&ALL)
        .into_iter()
        .map(|name| {
            let file = dir.join(format!("qxuken-{name}-{VERSION}.tgz"));
            ensure!(file.is_file(), "missing {}", file.display());
            Ok((format!("@qxuken/{name}"), file))
        })
        .collect()
}

pub fn preflight(dir: Option<&Path>) -> Result<()> {
    if let Some(dir) = dir {
        tarballs(dir)?;
    }
    let mut missing = vec![];
    for name in order(&ALL) {
        let pkg = format!("@qxuken/{name}");
        if !tags(&pkg)?.contains_key("latest") {
            missing.push(pkg);
        }
    }
    ensure!(
        missing.is_empty(),
        "missing {}. Run cargo xtask npm-bootstrap --trust (docs/releasing.md)",
        missing.join(", ")
    );
    Ok(())
}

fn configured(text: &str) -> Result<bool> {
    // npm trust list --json prints one object per relationship, or nothing.
    let mut found = false;
    for entry in serde_json::Deserializer::from_str(text).into_iter::<Value>() {
        let entry = entry?;
        for item in entry
            .as_array()
            .map_or(std::slice::from_ref(&entry), Vec::as_slice)
        {
            ensure!(
                item["type"] == "github"
                    && item["repository"] == "qxuken/kui"
                    && item["file"] == "release.yml"
                    && item["environment"].is_null()
                    && item["permissions"]
                        .as_array()
                        .is_some_and(|p| p.iter().any(|v| v == "createPackage")),
                "existing publisher does not match release.yml with publish permission"
            );
            found = true;
        }
    }
    Ok(found)
}

pub fn bootstrap(trust: bool, deprecate: bool, dry_run: bool) -> Result<()> {
    for key in ["@qxuken:registry", "registry"] {
        let registry = npm().args(["config", "get", key]).text()?;
        if key.starts_with('@') && matches!(registry.as_str(), "" | "null" | "undefined") {
            continue;
        }
        ensure!(
            registry.trim_end_matches('/') == REGISTRY.trim_end_matches('/'),
            "check npm {key} before publishing to npmjs"
        );
    }
    if trust {
        ensure!(
            Version::parse(&npm().arg("--version").text()?)? >= Version::new(11, 15, 0),
            "npm trust requires npm 11.15 or later"
        );
    }
    let work = tempfile::tempdir()?;
    let names = order(&ALL);
    let new = names
        .iter()
        .filter(|s| *s != "kui")
        .map(|s| format!("@qxuken/{s}"))
        .collect::<Vec<_>>();
    for pkg in &new {
        let tags = tags(pkg)?;
        if deprecate {
            if tags.get("bootstrap").is_none_or(|v| v != PLACEHOLDER)
                || tags.get("latest").is_none_or(|v| v == PLACEHOLDER)
            {
                continue;
            }
            println!("Deprecate {pkg}@{PLACEHOLDER} and remove bootstrap");
            if !dry_run {
                npm()
                    .args([
                        "deprecate",
                        &format!("{pkg}@{PLACEHOLDER}"),
                        "Bootstrap placeholder. Install a released version.",
                    ])
                    .run()?;
                npm().args(["dist-tag", "rm", pkg, "bootstrap"]).run()?;
            }
        } else if tags.is_empty() {
            println!("Bootstrap {pkg}@{PLACEHOLDER}");
            if dry_run {
                continue;
            }
            let dir = work.path().join(pkg);
            fs::create_dir_all(&dir)?;
            write_manifest(
                &dir,
                &json!({"name":pkg,"version":PLACEHOLDER,"license":"MIT","files":["README.md"],
                "repository":{"type":"git","url":"git+https://github.com/qxuken/kui.git"},"publishConfig":{"access":"public"}}),
            )?;
            fs::write(
                dir.join("README.md"),
                format!(
                    "# {pkg}\n\nEmpty placeholder for trusted publishing. Install a release from https://github.com/qxuken/kui.\n"
                ),
            )?;
            npm()
                .arg("publish")
                .arg(dir)
                .args(["--tag", "bootstrap", "--access", "public"])
                .run()?;
        }
    }
    if trust && !deprecate {
        let mut refused = vec![];
        for (i, pkg) in new.iter().enumerate() {
            println!("Trust qxuken/kui release.yml for {pkg}");
            if dry_run {
                continue;
            }
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
            let existing = npm().args(["trust", "list", pkg, "--json"]).text()?;
            if configured(&existing).with_context(|| format!("check npm trust list {pkg}"))? {
                println!("Already configured for {pkg}");
                continue;
            }
            if !npm()
                .args([
                    "trust",
                    "github",
                    pkg,
                    "--file",
                    "release.yml",
                    "--repo",
                    "qxuken/kui",
                    "--allow-publish",
                    "--yes",
                ])
                .status()?
                .success()
            {
                refused.push(pkg);
            }
        }
        println!(
            "Enable Allow npm dist-tag in each package's trusted publisher settings before tagging."
        );
        ensure!(
            refused.is_empty(),
            "check existing trusted publishers for {refused:?}"
        );
    }
    Ok(())
}

fn live(pkg: &str, v: &str) -> Result<bool> {
    Ok(tags(pkg)?.values().any(|s| s == v)
        || npm()
            .args(["view", &format!("{pkg}@{v}"), "version"])
            .args(FLAGS)
            .text()
            .is_ok_and(|s| s == v))
}

fn latest(pkg: &str, v: &Version, otp: &[&str], dry: bool) -> Result<()> {
    let ver = v.to_string();
    if tags(pkg)?.get("latest") == Some(&ver) {
        return Ok(());
    }
    let versions = npm()
        .args(["view", pkg, "versions", "--json"])
        .args(FLAGS)
        .json()?;
    let all = versions
        .as_array()
        .map_or(std::slice::from_ref(&versions), Vec::as_slice);
    let published = all
        .iter()
        .map(|s| Version::parse(s.as_str().context("npm version")?).map_err(Into::into))
        .collect::<Result<Vec<_>>>()?;
    if published
        .iter()
        .any(|other| other.cmp_precedence(v).is_gt())
    {
        println!("Leaving {pkg} latest at a newer version");
        return Ok(());
    }
    println!("Tag {pkg}@{v} latest");
    if !dry {
        npm()
            .args(["dist-tag", "add", &format!("{pkg}@{v}"), "latest"])
            .args(FLAGS)
            .args(otp)
            .run()?;
    }
    Ok(())
}

#[derive(clap::Args)]
pub struct Approve {
    version: Option<String>,
    #[arg(long)]
    package: Option<String>,
    #[arg(long)]
    otp: Option<String>,
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    no_latest: bool,
}

pub fn approve(args: Approve) -> Result<()> {
    let names = order(&ALL)
        .into_iter()
        .map(|n| format!("@qxuken/{n}"))
        .collect::<Vec<_>>();
    let selected = if let Some(name) = args.package {
        ensure!(names.contains(&name), "unknown package {name}");
        vec![name]
    } else {
        names
    };
    let manifest: Value = serde_json::from_str(&read("packages/kui/package.json")?)?;
    let input = args
        .version
        .as_deref()
        .unwrap_or(manifest["version"].as_str().context("npm version")?);
    let v = Version::parse(if input.starts_with("@qxuken/") {
        input.rsplit('@').next().unwrap()
    } else {
        input
    })?;
    let ver = v.to_string();
    let otp = args
        .otp
        .as_deref()
        .map(|s| vec!["--otp", s])
        .unwrap_or_default();
    npm()
        .args(["stage", "--help"])
        .text()
        .context("npm stage requires npm 11.15 or later")?;
    for pkg in selected {
        if !live(&pkg, &ver)? {
            let stages = npm()
                .args(["stage", "list", &pkg, "--json"])
                .args(FLAGS)
                .json()?;
            let stage = stages
                .as_array()
                .context("npm stages")?
                .iter()
                .find(|s| s["version"] == ver)
                .with_context(|| format!("nothing staged for {pkg}@{v}"))?;
            println!("{pkg}@{v}: {stage}");
            if !args.dry_run {
                npm()
                    .args([
                        "stage",
                        "approve",
                        stage["id"].as_str().context("stage id")?,
                    ])
                    .args(FLAGS)
                    .args(&otp)
                    .run()?;
            }
        } else {
            println!("{pkg}@{v} already live");
        }
        if !args.no_latest {
            latest(&pkg, &v, &otp, args.dry_run)?;
        }
    }
    Ok(())
}

pub fn publish(dir: &Path) -> Result<()> {
    let v = Version::parse(VERSION)?;
    let tag = if v.pre.is_empty() {
        "latest"
    } else {
        v.pre.as_str().split('.').next().unwrap()
    };
    let mut refused = vec![];
    for (pkg, file) in tarballs(dir)? {
        if !live(&pkg, VERSION)? {
            npm()
                .arg("publish")
                .arg(file)
                .args(FLAGS)
                .args(["--tag", tag, "--access", "public"])
                .run()?;
        }
        if tag != "latest"
            && let Err(e) = latest(&pkg, &v, &[], false)
        {
            eprintln!("::warning::{pkg}: {e:#}. Check Allow npm dist-tag");
            refused.push(pkg);
        }
    }
    ensure!(refused.is_empty(), "latest tag failed for {refused:?}");
    Ok(())
}

#[test]
fn platform_packages_precede_their_dependants() {
    let names = order(&ALL);
    assert_eq!(names.len(), 10);
    assert_eq!(&names[8..], MAIN);
}

#[test]
fn staged_exports_resolve_types_before_default() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("src");
    fs::create_dir(&src)?;
    fs::write(
        src.join("package.json"),
        r#"{"files":[],"exports":{".":{"types":"./index.d.ts","default":"./index.js"}}}"#,
    )?;
    for name in ["README.md", "LICENSE"] {
        fs::write(src.join(name), "")?;
    }
    stage_main(&src, tmp.path(), "kui")?;
    let json = read(tmp.path().join("kui/package.json"))?;
    assert!(json.find("\"types\"").unwrap() < json.find("\"default\"").unwrap());
    Ok(())
}

#[test]
fn recognizes_matching_publishers_and_reports_conflicts() -> Result<()> {
    let publisher = r#"{"type":"github","file":"release.yml","repository":"qxuken/kui","permissions":["createPackage"]}"#;
    assert!(!configured("")?);
    assert!(configured(publisher)?);
    assert!(configured(&publisher.replace("release.yml", "other.yml")).is_err());
    assert!(configured(&publisher.replace("createPackage", "createStagedPackage")).is_err());
    Ok(())
}

#[test]
fn incomplete_staging_fails_preflight_before_registry_access() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path()
            .join(format!("qxuken-kui-linux-x64-{VERSION}.tgz")),
        "",
    )?;
    assert!(
        tarballs(dir.path())
            .unwrap_err()
            .to_string()
            .contains("kui-cli-linux-x64")
    );
    Ok(())
}
