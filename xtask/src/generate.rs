use crate::common::*;
use std::collections::BTreeMap;

#[derive(clap::Args)]
pub struct Options {
    /// Report stale outputs without keeping changes.
    #[arg(long)]
    pub check: bool,
    /// Comma-separated steps to omit (lua,addons,node,docs,keys,odin,book).
    #[arg(long, value_delimiter = ',')]
    pub skip: Vec<String>,
    /// Run only these comma-separated generators.
    #[arg(long, value_delimiter = ',', conflicts_with = "skip")]
    pub only: Vec<String>,
}

const STEPS: &[&str] = &["lua", "addons", "node", "docs", "keys", "odin", "book"];

pub fn validate(skip: &[String]) -> Result<()> {
    for step in skip {
        ensure!(
            STEPS.contains(&step.as_str()),
            "unknown generator {step}, expected one of {}",
            STEPS.join(", ")
        );
    }
    Ok(())
}

const LUA_OUTPUTS: &[&str] = &[
    "packages/lua/kui.lua",
    "packages/lua/kui.d.tl",
    "packages/lua/kui/flow.lua",
    "packages/lua/kui/flow.d.tl",
];

pub fn run(Options { check, skip, only }: Options) -> Result<()> {
    validate(&skip)?;
    validate(&only)?;
    let flags = check.then_some("--check");
    let mut failed = vec![];
    for &step in STEPS {
        if !only.is_empty() && !only.iter().any(|s| s == step) {
            continue;
        }
        if skip.iter().any(|s| s == step) {
            println!("skip {step}");
            continue;
        }
        println!("=== {step}");
        let result = match step {
            "lua" => written(LUA_OUTPUTS, check, || {
                cargo()
                    .args([
                        "run",
                        "-q",
                        "-p",
                        "kui-lua",
                        "--example",
                        "lua-types",
                        "--",
                        "packages/lua",
                    ])
                    .run()
            }),
            "addons" => addons(check),
            "node" => written(
                &[
                    "packages/kui/jsx-runtime.d.ts",
                    "packages/kui/index.d.ts",
                    "docs/props.md",
                ],
                check,
                || {
                    // The macro appends definitions. Isolate this invocation from
                    // concurrent Clippy, test and ordinary addon builds.
                    let defs = tempfile::tempdir()?;
                    let target = target()?;
                    let addon = format!(
                        "{}kui_node{}",
                        env::consts::DLL_PREFIX,
                        env::consts::DLL_SUFFIX
                    );
                    npm()
                        .current_dir("packages/kui")
                        .env("KUI_NAPI_DEFS", defs.path())
                        .env("CARGO_TARGET_DIR", &target)
                        .env("KUI_NODE_LIB", target.join("release").join(addon))
                        .args(["run", "gen"])
                        .run()
                },
            ),
            "docs" => docs(check),
            "keys" => devtool("keytables")?.args(flags).run(),
            "odin" => crate::odin::generate(check),
            "book" => book(check),
            _ => unreachable!(),
        };
        if let Err(e) = result {
            eprintln!("{step}: {e:#}");
            failed.push(step)
        }
    }
    ensure!(
        failed.is_empty(),
        "failed generators: {}",
        failed.join(", ")
    );
    Ok(())
}

// Some tools can only write in place. Even a failed check must put back
// the original bytes and remove files that did not exist before the check.
pub fn written(paths: &[&str], check: bool, write: impl FnOnce() -> Result<()>) -> Result<()> {
    if !check {
        return write();
    }
    let mut before = vec![];
    for &path in paths {
        before.push((
            path,
            if Path::new(path).try_exists()? {
                Some(fs::read(path)?)
            } else {
                None
            },
        ));
    }
    let result = write();
    let mut stale = vec![];
    for (path, old) in before {
        let current = fs::read(path).ok();
        if current.is_none() || current != old {
            stale.push(path);
            match old {
                Some(bytes) => fs::write(path, bytes)?,
                None if current.is_some() => fs::remove_file(path)?,
                None => {}
            }
        }
    }
    result?;
    ensure!(stale.is_empty(), "stale: {}", stale.join(", "));
    Ok(())
}

// A directory junction can lead outside the generated book just like a symlink.
fn check_plain(path: &Path) -> Result<bool> {
    let info = match fs::symlink_metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    #[cfg(windows)]
    let linked = std::os::windows::fs::MetadataExt::file_attributes(&info) & 0x400 != 0;
    #[cfg(not(windows))]
    let linked = info.is_symlink();
    ensure!(
        !linked,
        "refusing to modify a linked output: {}",
        path.display()
    );
    Ok(true)
}

fn owned_files(dir: &Path, paths: &mut Vec<PathBuf>) -> Result<()> {
    for path in files(dir)? {
        check_plain(&path)?;
        if path.is_dir() {
            owned_files(&path, paths)?;
        } else {
            paths.push(path);
        }
    }
    Ok(())
}

#[derive(Default)]
struct Outputs(BTreeMap<PathBuf, String>);

impl Outputs {
    fn apply(self, check: bool, owned: Option<&Path>) -> Result<()> {
        let mut stale = vec![];
        for path in self.0.keys() {
            check_plain(path)?;
        }
        if let Some(dir) = owned {
            // Validate the whole tree before removing even one stale page.
            let mut paths = Vec::new();
            for ancestor in dir
                .ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
            {
                check_plain(ancestor)?;
            }
            if check_plain(dir)? {
                owned_files(dir, &mut paths)?;
            }
            for path in paths {
                if !self.0.contains_key(&path) && path.extension().is_some_and(|ext| ext == "md") {
                    if check {
                        stale.push(path)
                    } else {
                        fs::remove_file(path)?;
                    }
                }
            }
        }
        for (path, text) in self.0 {
            if fs::read(&path).ok().as_deref() == Some(text.as_bytes()) {
                continue;
            }
            if check {
                stale.push(path)
            } else {
                fs::create_dir_all(path.parent().unwrap())?;
                fs::write(path, text)?;
            }
        }
        ensure!(
            stale.is_empty(),
            "stale outputs: {stale:?}. Run cargo xtask gen"
        );
        Ok(())
    }
}

fn addons(check: bool) -> Result<()> {
    for dir in files("addons")? {
        let schema = dir.join("schema.lua");
        let build = dir.join("build.lua");
        let flags = check.then_some("--check");
        if schema.is_file() {
            cargo()
                .args(["run", "-q", "-p", "kui-addon-schema", "--", "gen"])
                .arg(schema)
                .arg(dir.join("bindings"))
                .args(flags)
                .run()?;
        }
        if build.is_file() {
            cmd("lua").arg(build).args(flags).run()?;
        }
    }
    let kit = Path::new("packages/kui/kit");
    let mut outputs = Outputs::default();
    for (src, dst) in [
        ("node/kit.js", "components.js"),
        ("node/kit.d.ts", "components.d.ts"),
        ("reference.md", "reference.md"),
    ] {
        outputs.0.insert(
            kit.join(dst),
            read(Path::new("addons/kit/bindings").join(src))?,
        );
    }
    for path in files("addons/kit/lua")? {
        if path.extension().is_some_and(|ext| ext == "lua") {
            outputs
                .0
                .insert(kit.join("lua").join(path.file_name().unwrap()), read(path)?);
        }
    }
    outputs.apply(check, None)
}

const GITHUB: &str = "https://github.com/qxuken/kui/blob/main";
fn rustdoc(text: &str) -> String {
    let mut fence = false;
    let mut out = String::new();
    for line in text.lines() {
        out.push_str(line);
        if let Some(lang) = line.trim_start().strip_prefix("```") {
            if !fence {
                match lang.trim() {
                    "" => out.push_str("text"),
                    "rust" => out.push_str(",ignore"),
                    _ => {}
                }
            }
            fence = !fence;
        }
        out.push('\n');
    }
    out.replace("](props.md", "](crate::docs::props")
        .replace("](howto.md", "](crate::docs::howto")
        .replace("](book/src/SUMMARY.md)", "](https://kui-book.qxuken.dev)")
        .replace("](book/src/", &format!("]({GITHUB}/docs/book/src/"))
        .replace("](adr/", &format!("]({GITHUB}/docs/adr/"))
        .replace("](../", &format!("]({GITHUB}/"))
}

pub fn docs(check: bool) -> Result<()> {
    let dir = Path::new("crates/kui-native/docs");
    let mut out = Outputs::default();
    let mut index = String::from(include_str!("../templates/adr.md")) + "\n";
    for path in files("docs/adr")? {
        if path.extension().is_none_or(|e| e != "md") {
            continue;
        }
        let name = path.file_name().unwrap().to_str().context("ADR filename")?;
        let text = read(&path)?;
        let title = text
            .lines()
            .find_map(|l| l.strip_prefix("# "))
            .context("ADR heading")?;
        index += &format!(
            "- [{} {title}]({GITHUB}/docs/adr/{name})\n",
            name.get(..4).context("ADR number")?
        );
    }
    out.0.insert(dir.join("adr.md"), index);
    for page in ["props.md", "howto.md"] {
        out.0.insert(
            dir.join(page),
            rustdoc(&read(Path::new("docs").join(page))?),
        );
    }
    out.apply(check, None)
}

pub fn book(check: bool) -> Result<()> {
    let dir = Path::new("docs/book/src/examples");
    let summary_path = Path::new("docs/book/src/SUMMARY.md");
    let old = read(summary_path)?;
    let mut summary = old
        .split_once("\n# Examples\n")
        .context("missing Examples in SUMMARY")?
        .0
        .trim_end()
        .to_string();
    summary += "\n\n# Examples\n\n- [Overview](examples/index.md)\n";
    let mut index = String::from(include_str!("../templates/examples.md")) + "\n";
    let desktop = read("examples/book-web/desktop-only.txt")?;
    let mut out = Outputs::default();
    for (kind, blurb) in [
        (
            "apps",
            "How it composes: an app owning its state, keymap or pane tree, touching whatever it needs.",
        ),
        (
            "widgets",
            "One element or one built-in control, in every state it has.",
        ),
        (
            "features",
            "One cross-cutting behaviour, with exactly the widgets it touches.",
        ),
        (
            "tools",
            "Registered as an example for want of a better slot, and not one: a corpus dump.",
        ),
    ] {
        index += &format!("- [`{kind}/`]({kind}.md): {blurb}\n");
        summary += &format!("- [{kind}](examples/{kind}.md)\n");
        let mut list = format!("# `{kind}/`\n\n{blurb}\n\n");
        let sources = |dir: &Path| -> Result<Vec<PathBuf>> {
            Ok(files(dir)?
                .into_iter()
                .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "rs"))
                .collect())
        };
        let mut examples = sources(&Path::new("examples/rust").join(kind))?;
        examples.sort_by_key(|p| p.file_stem().unwrap().to_owned());
        for path in examples {
            let name = path.file_stem().unwrap().to_str().context("example name")?;
            let id = format!("{kind}/{name}");
            summary += &format!("  - [{name}](examples/{id}.md)\n");
            list += &format!("- [`{name}`]({id}.md)\n");
            let mut page = format!(
                "# `{id}.rs`\n\n<!-- Written by cargo xtask book-examples; the source is included when the book is built. -->\n"
            );
            if desktop.lines().any(|l| l == id) {
                page += "\nThis example uses a separate, non-activating desktop window.\nFor an in-frame menu, try the [live select example](../widgets/select.md).\n";
            } else if kind != "tools" {
                page += &format!(
                    "\n<a data-kui-example=\"480\" href=\"../../live/gallery.html?example={id}\">Live {name} example</a>\n"
                );
            }
            let modules = path.with_extension("");
            let mut inputs = vec![path];
            if modules.is_dir() {
                inputs.extend(sources(&modules)?);
            }
            for input in inputs {
                let source = input.to_string_lossy().replace('\\', "/");
                page += &format!(
                    "\n```rust,noplayground\n{{{{#include ../../../../../{source}}}}}\n```\n"
                );
            }
            out.0.insert(dir.join(format!("{id}.md")), page);
        }
        out.0.insert(dir.join(format!("{kind}.md")), list);
    }
    summary += "\n# Playground\n\n- [Lua playground](playground.md)\n";
    out.0.insert(summary_path.into(), summary);
    out.0.insert(dir.join("index.md"), index);
    out.apply(check, Some(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_directory_cannot_delete_unrelated_markdown() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("pages");
        fs::create_dir(&dir)?;
        let note = tmp.path().join("note.md");
        fs::write(&note, "keep me")?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(tmp.path(), dir.join("local"))?;
        #[cfg(windows)]
        cmd("powershell.exe")
            .current_dir(tmp.path())
            .args(["-NoProfile", "-NonInteractive", "-Command",
                "New-Item -ItemType Junction -Path pages/local -Target (Get-Location).Path -ErrorAction Stop | Out-Null"])
            .run()?;
        assert!(Outputs::default().apply(false, Some(&dir)).is_err());
        assert_eq!(read(note)?, "keep me");
        Ok(())
    }

    #[test]
    fn checking_lua_detects_and_restores_both_flow_declarations() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let outputs: Vec<_> = LUA_OUTPUTS
            .iter()
            .map(|name| tmp.path().join(name).to_str().unwrap().to_owned())
            .collect();
        let paths: Vec<_> = outputs.iter().map(String::as_str).collect();
        let dir = tmp.path().join("packages/lua/kui");
        fs::create_dir_all(&dir)?;
        let meta = dir.join("flow.lua");
        let teal = dir.join("flow.d.tl");
        for file in &paths {
            fs::write(file, "current")?;
        }
        fs::write(&meta, "outdated")?;
        if teal.exists() {
            fs::remove_file(&teal)?;
        }
        let err = written(&paths, true, || {
            fs::write(&meta, "current")?;
            fs::write(&teal, "current")?;
            Ok(())
        })
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("flow.lua") && err.contains("flow.d.tl"),
            "{err}"
        );
        assert_eq!(read(meta)?, "outdated");
        assert!(!teal.exists());
        Ok(())
    }

    #[test]
    fn failed_check_restores_existing_and_absent_outputs() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let a = tmp.path().join("existing");
        let b = tmp.path().join("missing");
        fs::write(&a, "original")?;
        let result = written(&[a.to_str().unwrap(), b.to_str().unwrap()], true, || {
            fs::write(&a, "changed")?;
            fs::write(&b, "new")?;
            bail!("generator failed")
        });
        assert!(result.is_err());
        assert_eq!(read(a)?, "original");
        assert!(!b.exists());
        Ok(())
    }
}
