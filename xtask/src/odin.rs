use crate::common::*;

#[derive(clap::Subcommand)]
pub enum Task {
    Gen {
        #[arg(long)]
        check: bool,
    },
    Check {
        #[arg(long)]
        release: bool,
    },
    Run {
        name: String,
        #[arg(long)]
        release: bool,
        #[arg(allow_hyphen_values = true)]
        args: Vec<String>,
    },
    Test {
        #[arg(long)]
        release: bool,
    },
    Slots {
        #[arg(long)]
        release: bool,
    },
}

pub fn compiler() -> Command {
    cmd(env::var_os("ODIN").unwrap_or_else(|| "odin".into()))
}

pub fn generate(check: bool) -> Result<()> {
    let layout = "packages/odin/kui/c/layout.odin";
    crate::generate::written(
        &[
            "packages/odin/kui/generated.odin",
            "packages/odin/kui/c/kui_c.odin",
            layout,
        ],
        check,
        || {
            let out = env::current_dir()?.join("target/odin");
            fs::create_dir_all(&out)?;
            let header = env::current_dir()?.join("crates/kui-ffi/include/kui.h");
            let ast = out.join("kui.ast.json");
            let schema = out.join("schema.json");
            let source = out.join("layout.c");
            let binary = out.join(executable("layout"));
            cmd("clang")
                .args(["-x", "c", "-Xclang", "-ast-dump=json", "-fsyntax-only"])
                .arg(&header)
                .stdout(fs::File::create(&ast)?)
                .run()?;
            cargo()
                .args([
                    "run",
                    "-q",
                    "-p",
                    "kui-core",
                    "--example",
                    "schema-dump",
                    "--",
                ])
                .arg(&schema)
                .run()?;
            compiler()
                .args(["run", "packages/odin/gen"])
                .arg(format!("-out:{}", out.join(executable("gen")).display()))
                .arg("--")
                .args([&ast, &header, &schema])
                .arg(env::current_dir()?.join("packages/odin/kui"))
                .arg(&source)
                .run()?;
            cmd("clang")
                .args(["-std=c11", "-I", "crates/kui-ffi/include"])
                .arg(source)
                .arg("-o")
                .arg(&binary)
                .run()?;
            let output = cmd(binary).output()?;
            ensure!(output.status.success(), "layout program failed");
            fs::write(
                layout,
                String::from_utf8(output.stdout)?.replace("\r\n", "\n"),
            )?;
            Ok(())
        },
    )
}

fn wgpu_available() -> Result<bool> {
    let arch = env::consts::ARCH;
    let lib = match env::consts::OS {
        "windows" => format!("wgpu-windows-{arch}-msvc-release/lib/wgpu_native.lib"),
        "macos" => format!("wgpu-macos-{arch}-release/lib/libwgpu_native.a"),
        _ => format!("wgpu-linux-{arch}-release/lib/libwgpu_native.a"),
    };
    let path = Path::new(&compiler().arg("root").text()?)
        .join("vendor/wgpu/lib")
        .join(lib);
    if !path.exists() {
        println!("Skipping vendor:wgpu examples, missing {}", path.display());
    }
    Ok(path.exists())
}

struct Example {
    path: PathBuf,
    name: String,
    plugin: bool,
    wgpu: bool,
}

fn examples() -> Result<Vec<Example>> {
    let mut examples = vec![];
    for path in walk(Path::new("examples/odin"))? {
        if path.extension().is_none_or(|e| e != "odin") {
            continue;
        }
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let text = read(&path)?;
        examples.push(Example {
            path,
            name,
            plugin: text.contains("kui_ext_view ::"),
            wgpu: text.contains("import \"vendor:wgpu\""),
        });
    }
    Ok(examples)
}

const EXT: &str = if cfg!(windows) { "dll" } else { "so" };

impl Example {
    fn build(&self, release: bool, dir: &Path) -> Result<PathBuf> {
        let name = if self.plugin {
            format!("{}.{EXT}", self.name)
        } else {
            executable(&self.name)
        };
        let out = env::current_dir()?.join("target/odin").join(name);
        let mut c = compiler();
        c.arg("build")
            .arg(&self.path)
            .arg("-file")
            .arg(format!("-out:{}", out.display()))
            .arg(if release { "-o:speed" } else { "-debug" });
        if self.plugin {
            c.args(["-build-mode:shared", "-define:KUI_PLUGIN=true"]);
        }
        let dir = dir.display();
        if cfg!(windows) {
            c.arg(format!("-extra-linker-flags:/LIBPATH:{dir}"));
        } else if !self.plugin {
            c.arg(format!("-extra-linker-flags:-L{dir} -Wl,-rpath,{dir}"));
        } else if cfg!(target_os = "macos") {
            c.arg("-extra-linker-flags:-Wl,-undefined,dynamic_lookup");
        }
        c.run()?;
        if self.plugin {
            let exports = if cfg!(windows) {
                cmd("llvm-readobj").arg("--coff-exports").arg(&out).text()?
            } else {
                cmd("nm").args(["-g", "--defined-only"]).arg(&out).text()?
            };
            for suffix in [
                "abi",
                "name",
                "init",
                "components",
                "view",
                "on_event",
                "free",
            ] {
                let symbol = format!("kui_ext_{suffix}");
                ensure!(
                    exports
                        .split_whitespace()
                        .any(|s| s.trim_start_matches('_') == symbol),
                    "{} lacks {symbol}",
                    out.display()
                );
            }
        }
        Ok(out)
    }
}

pub fn run(task: Task) -> Result<()> {
    let release = match &task {
        Task::Gen { check } => return generate(*check),
        Task::Check { .. } => {
            generate(false)?;
            compiler()
                .args(["check", "packages/odin/gen", "-vet", "-strict-style"])
                .run()?;
            let gpu = wgpu_available()?;
            for name in ["", "glfw", "sdl3", "wgpu"] {
                if name == "wgpu" && !gpu {
                    continue;
                }
                compiler()
                    .arg("check")
                    .arg(Path::new("packages/odin/kui").join(name))
                    .args(["-no-entry-point", "-vet", "-strict-style"])
                    .run()?;
            }
            for ex in examples()? {
                if ex.wgpu && !gpu {
                    continue;
                }
                let mut c = compiler();
                c.arg("check")
                    .arg(ex.path)
                    .args(["-file", "-vet", "-strict-style"]);
                if ex.plugin {
                    c.args(["-no-entry-point", "-define:KUI_PLUGIN=true"]);
                }
                c.run()?;
            }
            return Ok(());
        }
        Task::Run { release, .. } | Task::Test { release } | Task::Slots { release } => *release,
    };
    let all = examples()?;
    let example = |name: &str| {
        all.iter()
            .find(|ex| ex.name == name)
            .with_context(|| format!("no Odin example {name}"))
    };
    let flag = release.then_some("--release");
    let dir = target()?.join(if release { "release" } else { "debug" });
    cargo().args(["build", "-p", "kui-ffi"]).args(flag).run()?;
    fs::create_dir_all("target/odin")?;
    if cfg!(windows) {
        copy_into(dir.join("kui_ffi.dll"), "target/odin")?;
    }
    for ex in all.iter().filter(|ex| ex.plugin) {
        ex.build(release, &dir)?;
    }
    match task {
        Task::Run { name, args, .. } => cmd(example(&name)?.build(release, &dir)?).args(args).run(),
        Task::Test { .. } => {
            let reference = match env::var_os("KUI_CONFORMANCE").filter(|s| !s.is_empty()) {
                Some(path) => PathBuf::from(path),
                None => conformance()?,
            };
            let gpu = wgpu_available()?;
            let mut failed = vec![];
            for ex in all.iter().filter(|ex| !ex.plugin && (!ex.wgpu || gpu)) {
                if cmd(ex.build(release, &dir)?)
                    .arg("--headless")
                    .env("KUI_CONFORMANCE", &reference)
                    .run()
                    .is_err()
                {
                    failed.push(&ex.name);
                }
            }
            ensure!(failed.is_empty(), "Odin failures: {failed:?}");
            Ok(())
        }
        Task::Slots { .. } => {
            devtool("cbuild")?.args(flag).run()?;
            let host = example("host")?.build(release, &dir)?;
            let panel = format!("target/odin/panel.{EXT}");
            let c_panel = dir.join(format!("panel.{EXT}"));
            let mut rust = cargo();
            rust.args(["run", "-q", "-p", "kui-ffi"]).args(flag).args([
                "--example",
                "c_panel",
                "--",
            ]);
            let results = [
                cmd(&host).args(["--headless", &panel]).run(),
                cmd(&host).arg("--headless").arg(c_panel).run(),
                cmd(dir.join(executable("host")))
                    .args(["--headless", &panel])
                    .run(),
                rust.args(["--headless", &panel]).run(),
            ];
            results.into_iter().collect()
        }
        _ => unreachable!(),
    }
}
