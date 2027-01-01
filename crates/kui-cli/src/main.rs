//! `kui`: runs a Lua or Teal app with Kit and a standard library, and
//! nothing else to install (ADR 0064).
//!
//!   kui run [path] [--headless] [--watch] [--size WxH] [--appearance light|dark] [--platform p] [-- app args]
//!   kui play [topic] [run options]
//!   kui check [path]
//!   kui new <dir> [--docs] [--agents]
//!   kui types [path] [--docs] [--agents]
//!   kui docs [query] [--adr n]
//!   kui pack [path] [--target t,...] [--format f,...]
//!   kui upgrade [version]
//!   kui runners fetch <version> --to <dir>
//!
//! `kui <path>` is `kui run <path>`. A runner `kui pack` added an app to
//! runs that app: every argument is the app's, the runner's own come from
//! `KUI_FLAGS` (ADR 0068).

mod compat;
mod context;
mod desktop;
mod docs;
mod effects;
mod gallery;
mod host;
mod icons;
mod modules;
mod ops;
mod pack;
mod packed;
mod paths;
mod pe;
mod perf;
mod perf_query;
mod project;
mod release;
mod remote;
mod rename;
#[cfg(all(
    feature = "document-sessions",
    any(windows, target_os = "macos", target_os = "linux")
))]
mod session;
mod shell_env;
mod simulator;
mod snapshot;
mod teal;
mod testing;
mod tls;
mod tooling;

use std::path::PathBuf;
use std::process::ExitCode;

use kui_runner::{archive, kit};

// The runner's allocator, the Lua heaps' too: mlua's `lua_Alloc` calls
// `std::alloc`. In the binary only, never a library crate (backlog C150).
#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// mimalloc gives freed pages back to the OS at once rather than 10 ms
/// later (100 ms for its arena). A delayed purge runs only from a later
/// call into the allocator, so a thread gone quiet kept its pages: the Kit
/// gallery sat 17–20 MB higher at rest, Watchtower 8 (backlog C150).
/// `MIMALLOC_PURGE_DELAY` in the environment still wins. Called first in
/// `main`, before any thread starts (`mi_option_set` is not thread-safe).
#[cfg(feature = "mimalloc")]
fn tune_allocator() {
    // mimalloc.h's `mi_option_purge_delay` in the 2.2.4 that libmimalloc-sys
    // =0.1.44 builds (Cargo.toml pins both); the crate names no constant.
    const MI_OPTION_PURGE_DELAY: std::ffi::c_int = 15;
    unsafe extern "C" {
        fn mi_option_set(option: std::ffi::c_int, value: std::ffi::c_long);
    }
    if std::env::var_os("MIMALLOC_PURGE_DELAY").is_none() {
        // SAFETY: a plain store into mimalloc's option table, made before
        // any other thread exists.
        unsafe { mi_option_set(MI_OPTION_PURGE_DELAY, 0) };
    }
}

const USAGE: &str = "\
kui — run a Lua or Teal app with Kit and a standard library

usage:
  kui run [path] [options]   run the app at path (a .lua or .tl file, or a folder; default .)
  kui serve [path]           serve one local app window (kui serve --help)
  kui surface <pack.kui>     open a trusted local surface without a server
  kui session --help         provision authenticated document profiles
  kui connect [addr]         open the native viewer (kui connect --help)
  kui play [topic] [options] open the gallery or a topic (playground, minColumn, kit.table)
  kui test [path]            test apps; --ui opens the inspector, --debug pauses a visible run
  kui check [path]           type-check the app's .tl files
  kui new <dir>              start an app in dir
  kui types [path]           write editor declarations (LuaLS, Teal) into path/.kui/types
  kui desktop [file]         inspect a .kuitrace or review a .kui app before running it
  kui desktop kui://HOST:PORT  prepare a private document connection
  kui perf [recording]       open a .kuitrace in kui-perf, the trace inspector (run options apply)
  kui perf <query> ...       explore or compare recordings without a window (kui perf --help)
  kui docs [query]           search this kui's docs; alone, open the book (see kui docs --help)
  kui pack [path] [options]  build the app for any platform (see kui pack --help)
  kui upgrade [version]      replace this kui with the release's (default: the latest)
  kui runners fetch <version> --to <dir>
                             download every platform's runner, for a mirror
  kui <path>                 the same as kui run <path>

run options:
  --watch        reload the app when its files change, keeping its model
  --headless     no window: for a server, a script, a test
  --size WxH     the window's size in logical px (default 1000x700)
  --scale S      with --headless or --shot, the display scale (default 1; 1.5 draws as a 150% display)
  --devtools     open with the devtools panel (its Log tab has what the app printed)
  --no-rename    keep the name kui in the Dock (macOS names an app by its binary)
  --shot FILE    no window: write a frame to FILE (.png) and end
  --after MS     with --shot, how long to run first (default 800)
  --record MS    with --shot, record MS of frames into FILE (.gif, .png) instead of one
  --export DIR   export a Kit presentation as numbered PNGs and manifest.json
  --steps        with --export, capture every reveal step (default: final steps)
  --time MS      with --export, pin the snapshot clock (default 0)
  --appearance light|dark
                 pin the light or dark appearance over the OS's (headless has none of its own)
  --platform macos|windows|linux|other
                 with --headless or --shot, draw as that platform does: its shortcut labels
                 and keys, and under custom chrome its titlebar (a Mac's traffic lights)
  -- ARGS        what follows is the app's, in kui.args

new and types options:
  --docs         also write this kui's docs into .kui/docs, and remember it in kui.config.lua
  --agents       also write a short block for coding agents into AGENTS.md (or between
                 markers in an AGENTS.md or CLAUDE.md the app has); implies --docs
  kui run and kui check write .kui/ (and the agent block) again when another kui wrote it.

An app defines view(env) and, to hear its events and kui.dispatch, update(msg).
";

struct Args {
    cmd: String,
    serve: Option<std::net::SocketAddr>,
    session: Option<String>,
    mode: remote::Mode,
    path: PathBuf,
    watch: bool,
    headless: bool,
    size: Option<(f64, f64)>,
    /// `--scale`: the headless display's scale (a window takes its
    /// monitor's).
    scale: f32,
    shot: Option<PathBuf>,
    export: Option<PathBuf>,
    export_steps: bool,
    export_time: f64,
    capture_time: Option<f64>,
    after: f64,
    record: Option<f64>,
    /// After `--`: the app's own arguments.
    rest: Vec<String>,
    devtools: bool,
    no_rename: bool,
    appearance: kui_native::Appearance,
    /// `--platform`: the platform a headless run draws as (backlog F220).
    platform: Option<kui_native::Platform>,
    /// `kui new` / `kui types`: `--docs` and `--agents` (ADR 0071).
    tooling: project::Tooling,
}

fn parse(argv: Vec<String>) -> Result<Args, String> {
    let mut it = argv.into_iter().peekable();
    let mut a = Args {
        cmd: "run".into(),
        serve: None,
        session: None,
        mode: remote::Mode::Quads,
        path: PathBuf::from("."),
        watch: false,
        headless: false,
        size: None,
        scale: 1.0,
        shot: None,
        export: None,
        export_steps: false,
        export_time: 0.0,
        capture_time: None,
        after: 800.0,
        record: None,
        rest: Vec::new(),
        devtools: false,
        no_rename: false,
        appearance: kui_native::Appearance::Unknown,
        platform: None,
        tooling: project::Tooling::default(),
    };
    match it.peek().map(String::as_str) {
        Some("serve") => {
            a.cmd = it.next().unwrap();
            a.serve = Some(remote::DEFAULT_ADDR);
            a.headless = true;
        }
        Some("run" | "play" | "check" | "new" | "types" | "perf" | "desktop") => {
            a.cmd = it.next().unwrap()
        }
        Some("-h" | "--help" | "help") => {
            it.next();
            a.cmd = "help".into();
        }
        Some("-V" | "--version" | "version") => {
            it.next();
            a.cmd = "version".into();
        }
        _ => {}
    }
    let mut path = None;
    let mut listen = false;
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--" => {
                a.rest.extend(it.by_ref());
                break;
            }
            "--frame" | "--span" | "--frames" if a.cmd == "perf" => {
                let value = it.next().ok_or_else(|| format!("{arg} needs a value"))?;
                perf_query::validate_focus(&arg, &value)?;
                a.rest.extend([arg, value]);
            }
            "--mode" if a.serve.is_some() => {
                a.mode = it.next().ok_or("--mode needs quads or document")?.parse()?
            }
            "--session" if a.serve.is_some() && a.session.is_none() => {
                a.session = Some(it.next().ok_or("--session needs a profile")?);
            }
            "--listen" if a.serve.is_some() => {
                listen = true;
                a.serve = Some(remote::address(
                    &it.next().ok_or("--listen needs IP:PORT")?,
                )?);
            }
            "--watch" => a.watch = true,
            "--devtools" => a.devtools = true,
            "--no-rename" => a.no_rename = true,
            "--docs" => a.tooling.docs = true,
            "--agents" => {
                a.tooling = project::Tooling {
                    docs: true,
                    agents: true,
                }
            }
            "--headless" => a.headless = true,
            "--shot" => {
                a.shot = Some(PathBuf::from(
                    it.next().ok_or("--shot needs a file, as out.png")?,
                ));
                a.headless = true;
            }
            "--record" => {
                let v = it.next().ok_or("--record needs milliseconds")?;
                a.record = Some(
                    v.parse()
                        .map_err(|_| format!("--record: bad milliseconds {v}"))?,
                );
            }
            "--after" => {
                let v = it.next().ok_or("--after needs milliseconds")?;
                a.after = v
                    .parse()
                    .map_err(|_| format!("--after: bad milliseconds {v}"))?;
            }
            "--export" => {
                a.export = Some(PathBuf::from(
                    it.next().ok_or("--export needs a directory")?,
                ));
                a.headless = true;
            }
            "--steps" => a.export_steps = true,
            "--time" => {
                if a.cmd == "perf" {
                    let value = it.next().ok_or("--time needs a range with units")?;
                    perf_query::validate_focus(&arg, &value)?;
                    a.rest.extend([arg, value]);
                    continue;
                }
                a.export_time = it
                    .next()
                    .ok_or("--time needs milliseconds")?
                    .parse()
                    .map_err(|_| "bad --time")?;
            }
            "--capture-time" => {
                a.capture_time = Some(
                    it.next()
                        .ok_or("--capture-time needs milliseconds")?
                        .parse()
                        .map_err(|_| "bad --capture-time")?,
                );
            }
            "--appearance" => {
                a.appearance = match it.next().as_deref() {
                    Some("light") => kui_native::Appearance::Light,
                    Some("dark") => kui_native::Appearance::Dark,
                    _ => return Err("--appearance needs light or dark".into()),
                };
            }
            "--platform" => {
                a.platform = Some(
                    it.next()
                        .as_deref()
                        .and_then(kui_native::Platform::parse)
                        .ok_or("--platform needs macos, windows, linux or other")?,
                );
            }
            "--scale" => {
                let v = it.next().ok_or("--scale needs a number, as 1.5")?;
                a.scale = v
                    .parse::<f32>()
                    .ok()
                    .filter(|s| s.is_finite() && *s >= 0.25 && *s <= 8.0)
                    .ok_or_else(|| format!("--scale: bad scale {v} (0.25 to 8)"))?;
            }
            "--size" => {
                let v = it.next().ok_or("--size needs WxH, as 1200x800")?;
                let (w, h) = v.split_once('x').ok_or("--size needs WxH, as 1200x800")?;
                a.size = Some((
                    w.parse().map_err(|_| format!("--size: bad width {w}"))?,
                    h.parse().map_err(|_| format!("--size: bad height {h}"))?,
                ));
            }
            "-h" | "--help" => a.cmd = "help".into(),
            other if other.starts_with("--") => {
                return Err(format!("unknown option {other}\n\n{USAGE}"));
            }
            other => {
                if path.replace(PathBuf::from(other)).is_some() {
                    return Err(format!("one path at a time\n\n{USAGE}"));
                }
            }
        }
    }
    if a.cmd == "perf"
        && a.rest
            .iter()
            .filter(|s| matches!(s.as_str(), "--frame" | "--span" | "--frames" | "--time"))
            .count()
            > 1
    {
        return Err("choose one perf focus selector".into());
    }
    if !a.after.is_finite()
        || a.after < 0.0
        || a.record.is_some_and(|ms| !ms.is_finite() || ms <= 0.0)
    {
        return Err("--after needs nonnegative finite milliseconds and --record needs positive finite milliseconds".into());
    }
    let end_ms = a.after + a.record.unwrap_or_default();
    if std::time::Duration::try_from_secs_f64(end_ms / 1000.0)
        .ok()
        .and_then(|duration| std::time::Instant::now().checked_add(duration))
        .is_none()
    {
        return Err("capture deadline is out of range".into());
    }
    if a.export.is_some() && a.shot.is_some() {
        return Err("choose either --export or --shot".into());
    }
    if a.record.is_some() && a.shot.is_none() {
        return Err("--record needs --shot".into());
    }
    if a.capture_time.is_some() && (a.shot.is_none() || a.after != 0.0 || a.record.is_some()) {
        return Err("--capture-time needs --shot with --after 0 and no recording".into());
    }
    if !a.export_time.is_finite()
        || a.export_time < 0.0
        || a.capture_time.is_some_and(|t| !t.is_finite() || t < 0.0)
    {
        return Err("snapshot time must be finite and nonnegative".into());
    }
    if a.size
        .is_some_and(|(w, h)| !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0)
    {
        return Err("--size needs positive dimensions".into());
    }
    if a.session.is_some() {
        if !remote::channel::ENABLED {
            return Err(remote::channel::UNAVAILABLE.into());
        }
        if listen || a.mode != remote::Mode::Document {
            return Err("use --session NAME with --mode document and omit --listen".into());
        }
    }
    if a.serve.is_some() && (a.shot.is_some() || a.export.is_some() || a.watch || a.devtools) {
        return Err("serve is incompatible with --shot, --export, --watch and --devtools".into());
    }
    if let Some(p) = path {
        if a.cmd == "play" {
            let topic = p.to_string_lossy();
            if topic.trim().is_empty()
                || topic.contains(['/', '\\'])
                || matches!(&*topic, "." | "..")
            {
                return Err(
                    "kui play takes a topic such as playground or kit.table, not a path".into(),
                );
            }
            a.rest.splice(..0, ["--topic".into(), topic.into_owned()]);
        } else {
            a.path = p;
        }
    }
    if a.platform.is_some() && !a.headless {
        return Err("--platform is for --headless and --shot: a window is the OS's".into());
    }
    if a.tooling.any() && !matches!(a.cmd.as_str(), "new" | "types") {
        return Err("--docs and --agents are kui new's and kui types' options".into());
    }
    Ok(a)
}

fn main() -> ExitCode {
    tls::init();
    #[cfg(feature = "mimalloc")]
    tune_allocator();
    // A runner with an app packed into it runs that app.
    if let Some(packed) = packed::detect() {
        return exit(packed.and_then(run_packed));
    }
    let mut argv: Vec<String> = std::env::args().skip(1).collect();
    // Desktop scheme activation has a closed argument shape. Never feed
    // additional arguments or an arbitrary file to the regular CLI parser.
    if argv.first().is_some_and(|s| s == "--open-url") {
        let [_, url] = argv.as_slice() else {
            return exit(Err("expected one Kui URL".into()));
        };
        if !desktop::is_launcher() {
            return exit(Err("expected Kui Desktop".into()));
        }
        match remote::channel::desktop_url(url) {
            Ok(url) => argv = vec![url],
            Err(e) => return exit(Err(e)),
        }
    }
    if argv.first().is_some_and(|cmd| cmd == "surface") {
        const HELP: &str =
            "Usage: kui surface <pack.kui>\nOpen a trusted local surface without a server.";
        return match &argv[1..] {
            [arg] if matches!(arg.as_str(), "-h" | "--help") => {
                println!("{HELP}");
                ExitCode::SUCCESS
            }
            [path] => exit(remote::document::worker::standalone(std::path::Path::new(
                path,
            ))),
            _ => exit(Err(HELP.into())),
        };
    }
    if argv == ["__surface-worker"] {
        return exit(
            remote::document::worker::child()
                .map(|_| 0)
                .map_err(|e| e.to_string()),
        );
    }
    if let [cmd, path] = argv.as_slice()
        && cmd == "__surface-bench"
    {
        return exit(remote::document::worker::bench(std::path::Path::new(path)));
    }
    if let [cmd, dir] = argv.as_slice()
        && cmd == "__stage-desktop"
    {
        return exit(desktop::stage(std::path::Path::new(dir)));
    }
    // File associations pass one path. A bundle confirmed in the viewer
    // starts a separate "run" and Devtools can still open "perf".
    if desktop::is_launcher()
        && !matches!(
            argv.first().map(String::as_str),
            Some("run" | "perf" | "connect" | "session" | "-V" | "--version")
        )
    {
        argv.insert(0, "desktop".into());
    }

    match argv.first().map(String::as_str) {
        Some("serve")
            if argv[1..]
                .iter()
                .take_while(|arg| arg.as_str() != "--")
                .any(|arg| matches!(arg.as_str(), "-h" | "--help")) =>
        {
            print!("{}", remote::HELP);
            return ExitCode::SUCCESS;
        }
        #[cfg(all(
            feature = "document-sessions",
            any(windows, target_os = "macos", target_os = "linux")
        ))]
        Some("session") => {
            return exit(
                session::command(&argv[1..])
                    .map(|_| 0)
                    .map_err(|e| e.to_string()),
            );
        }
        #[cfg(not(all(
            feature = "document-sessions",
            any(windows, target_os = "macos", target_os = "linux")
        )))]
        Some("session") => return exit(Err(remote::channel::UNAVAILABLE.into())),
        Some("connect") => return exit(remote::connect(&argv[1..])),
        Some("test") => return exit(testing::command(&argv[1..])),
        Some("__test-file") => return exit(testing::child(&argv[1..])),
        Some("pack") => return exit(pack_cmd(&argv[1..])),
        Some("upgrade") => return exit(upgrade(&argv[1..])),
        Some("runners") => return exit(runners(&argv[1..])),
        Some("docs") => return exit(docs_cmd(&argv[1..])),
        Some("perf") if perf_query::handles(&argv[1..]) => {
            return exit(perf_query::run(&argv[1..]));
        }
        _ => {}
    }
    let args = match parse(argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("kui: {e}");
            return ExitCode::from(2);
        }
    };
    let result = match args.cmd.as_str() {
        "help" => {
            print!("{USAGE}");
            Ok(0)
        }
        "version" => {
            println!("kui {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        "check" => check(&args),
        "new" => new(&args),
        "types" => types(&args.path, args.tooling).map(|()| 0),
        // Kit's gallery, carried at this runner's version (ADR 0073).
        "play" => gallery::folder().and_then(|dir| {
            let mut a = args;
            a.path = dir;
            run(&a, None)
        }),
        // The inspector the runner carries, the recording its argument.
        "perf" | "desktop" => perf::folder().and_then(|dir| {
            let mut a = args;
            if a.cmd == "desktop" {
                a.no_rename = true;
            }
            #[cfg(target_os = "macos")]
            if a.cmd == "desktop" && remote::channel::ENABLED {
                kui_native::desktop_link_filter(|input| remote::channel::desktop_url(input).ok());
            }
            let input = a.path.to_string_lossy();
            if a.cmd == "desktop"
                && input
                    .get(..6)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("kui://"))
            {
                a.rest = vec![
                    "--document-sessions".into(),
                    remote::channel::desktop_url(&input)?,
                ];
            } else if a.path.as_os_str() != "." {
                let rec = std::path::absolute(&a.path).unwrap_or(a.path.clone());
                a.rest.insert(0, rec.to_string_lossy().into_owned());
            }
            if a.cmd == "desktop" && a.rest.is_empty() && remote::channel::ENABLED {
                a.rest.push("--document-sessions".into());
            }
            a.path = dir;
            run(&a, None)
        }),
        _ if args.session.is_some() && !args.path.is_dir() => {
            Err("enrolled documents require an app directory".into())
        }
        // `kui run app.kui`: an archive `kui pack` wrote, run as packed.
        _ if args
            .path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("kui"))
            && args.path.is_file() =>
        {
            packed::from_file(&args.path).and_then(|p| {
                let mut a = args;
                a.path = p.dir.clone();
                a.no_rename = true;
                run(&a, Some(&p))
            })
        }
        _ => run(&args, None),
    };
    exit(result)
}

fn exit(result: Result<i32, String>) -> ExitCode {
    match result {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("kui: {e}");
            ExitCode::FAILURE
        }
    }
}

/// A packed app: every argument is the app's, and the runner's own flags
/// come from `KUI_FLAGS` (ADR 0068, decision 19).
fn run_packed(p: packed::Packed) -> Result<i32, String> {
    crate::shell_env::start();
    let flags: Vec<String> = std::env::var("KUI_FLAGS")
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let mut args = parse(flags).map_err(|e| format!("KUI_FLAGS: {e}"))?;
    args.cmd = "run".into();
    args.path = p.dir.clone();
    args.rest = std::env::args().skip(1).collect();
    // A packed app names itself: its bundle on macOS, its file elsewhere.
    args.no_rename = true;
    run(&args, Some(&p))
}

fn run(args: &Args, packed: Option<&packed::Packed>) -> Result<i32, String> {
    // Resolve trusted host configuration before loading an app or its .env.
    let enrolled = args
        .session
        .as_deref()
        .map(|name| remote::channel::Prepared::load(name, &args.path))
        .transpose()
        .map_err(|e| e.to_string())?;
    let mut project =
        project::find_with_entry(&args.path, packed.and_then(|p| p.entry.as_deref()))?;
    if args.cmd == "desktop" {
        project.name = "Kui".into();
    }
    // `.kui/` written by another runner is written again (ADR 0071,
    // decision 6); a packed app has none.
    if packed.is_none() {
        tooling::refresh(&project);
    }
    if packed.is_some() {
        project.devtools_reachable = project.pack.devtools || args.devtools;
    }
    if !args.headless && !args.no_rename && project.rename {
        rename::relaunch_as(&project.name);
    }
    // The devtools' "open in kui-perf" starts this binary's `kui perf`
    // (backlog F253); a packed app's binary runs its app instead.
    if packed.is_none()
        && let Ok(exe) = std::env::current_exe()
    {
        kui_native::set_runner(exe);
    }
    project::load_dotenv(&project.dir);
    let enrolled = enrolled
        .map(remote::channel::Listener::enrolled)
        .transpose()
        .map_err(|e| e.to_string())?;
    let mut app_args = args.rest.clone();
    if args.export.is_some() {
        let (w, h) = args.size.unwrap_or(project.size);
        app_args.extend([
            "--presentation-plan".into(),
            "--presentation-time".into(),
            args.export_time.to_string(),
            "--presentation-width".into(),
            w.to_string(),
            "--presentation-height".into(),
            h.to_string(),
        ]);
    }
    modules::set_args(app_args);
    modules::set_name(project.name.clone());
    modules::set_app(modules::AppInfo {
        id: project.id.clone(),
        version: project.version.clone(),
        data_dir: paths::data_dir(&project.id),
        cache_dir: paths::cache_dir(&project.id),
        packed: packed.map(|p| (p.runner.clone(), p.bytecode, p.hash.clone())),
    });
    // The log's file (ADR 0068, decision 20): `KUI_LOG=<path>`, `-` for
    // none beside stderr; a packed GUI app's under its data folder.
    match std::env::var("KUI_LOG").ok().filter(|v| !v.is_empty()) {
        Some(v) if v == "-" => {}
        Some(v) => modules::log::to_file(std::path::Path::new(&v))
            .map_err(|e| format!("KUI_LOG {v}: {e}"))?,
        None if packed.is_some() && !args.headless => {
            let file = paths::data_dir(&project.id)
                .join("logs")
                .join(format!("{}.log", project::default_id(&project.name)));
            if let Err(e) = modules::log::to_file(&file) {
                eprintln!("kui: the log file {}: {e}", file.display());
            }
        }
        None => {}
    }
    if let Some(w) = project.pin.as_deref().and_then(compat::warning) {
        eprintln!("kui: {w}");
    }
    modules::set_task_error_exits(args.headless);
    let shared = modules::Shared::new(project.dir.clone(), None);
    // Also cover errors during loading, launcher setup and early CLI-only exits.
    struct RunGuard(std::sync::Arc<modules::Shared>, Option<mlua::Lua>);
    impl Drop for RunGuard {
        fn drop(&mut self) {
            if let Some(lua) = self.1.take() {
                host::finish(&lua, &self.0);
            } else {
                self.0.shutdown();
            }
            self.0.run.cleanup();
        }
    }
    let mut guard = RunGuard(shared.clone(), None);
    let launcher = project.launcher();
    if !args.headless {
        shared.audio_output.get_or_init(|| launcher.audio_output());
    }
    let loaded = host::load_app(&project, shared.clone(), args.watch);
    if let Ok((ext, ..)) = &loaded {
        guard.1 = Some(ext.lua().clone());
    }
    // The app ended before its window opened — `--help`, a bad flag, a
    // script that was only a script: no window, and no error for it.
    let early = *shared.exit.lock().unwrap();
    if let Some(code) = early {
        if let Err(e) = &loaded
            && !e.contains(modules::EXIT_MARK)
        {
            return Err(e.clone());
        }
        if code == 0 && args.shot.is_some() {
            return Err("app exited before capture could start".into());
        }
        if let Some(lua) = guard.1.as_ref() {
            host::finish(lua, &shared);
        }
        return Ok(shared.exit.lock().unwrap().unwrap_or(code));
    }
    let (ext, baseline, load_error) = loaded?;
    if let Some(directory) = &args.export {
        return export_presentation(args, &project, ext.lua(), directory);
    }
    let kit =
        kit::extension().map_err(|e| format!("Kit failed to load (a bug in the runner): {e}"))?;
    // Kit's relative paths (a skin's font file) are the app's folder's too.
    kui_lua::set_script_dir(kit.lua(), &project.dir).map_err(|e| e.to_string())?;
    let watch = args
        .watch
        .then(|| host::Watch::start(&project, shared.clone()));
    let shot = args.shot.clone().map(|p| {
        let p = if p.is_absolute() {
            p
        } else {
            std::env::current_dir().unwrap_or_default().join(p)
        };
        host::Shot::new(p, args.after)
            .recording(args.record)
            .fixed_time(args.capture_time)
    });
    let publisher = if args.mode == remote::Mode::Document {
        Some(remote::document::Publisher::install(ext.lua()).map_err(|e| e.to_string())?)
    } else {
        None
    };
    let (runner, extensions) = host::Runner::new(
        (ext, kit),
        shared.clone(),
        &project,
        baseline,
        watch,
        load_error,
        shot,
    )?;
    let (w, h) = args.size.unwrap_or(project.size);
    let mut launcher = launcher.with_extensions(extensions);
    if let Some(media) = testing::ui::media() {
        launcher = launcher
            .extension_as("testmedia", media)
            .setup_core(|core| core.set_inspect(true));
    }
    if let Some(platform) = args.platform {
        launcher = launcher.platform(platform);
    }
    if args.appearance != kui_native::Appearance::Unknown {
        launcher = launcher.system(kui_native::SystemEnv {
            appearance: args.appearance,
            ..Default::default()
        });
    }
    // The devtools are on in every runner app, hidden until F12 (or the
    // macOS View menu) brings them up at the Log tab (ADR 0068, decision
    // 21); `--devtools` or the manifest's `devtools` opens with them shown.
    if args.serve.is_none() && (args.devtools || project.devtools) {
        launcher = launcher.devtools(true);
    } else if project.devtools_reachable && !args.headless {
        launcher = launcher.setup_core(|core| {
            core.set_devtools(true);
            core.set_devtools_dock(kui_core::DevtoolsDock::Off);
        });
    }
    // F12 unless the manifest leaves it to the app (`devtools_key = false`,
    // the core's own Ctrl+Shift+I then) or names another chord.
    if args.serve.is_none() && project.devtools_reachable {
        let key = match &project.devtools_key {
            project::DevtoolsKey::F12 => kui_core::Accel::parse("f12"),
            project::DevtoolsKey::Core => None,
            project::DevtoolsKey::Chord(a) => Some(*a),
        };
        if let Some(key) = key {
            launcher = launcher.devtools_key(key);
        }
    }
    if let Some((w, h)) = project.min_size {
        launcher = launcher.min_size(w, h);
    }
    if let Some(icon) = &project.icon {
        let bytes = std::fs::read(icon).map_err(|e| format!("icon {}: {e}", icon.display()))?;
        launcher = launcher
            .try_icon_bytes(&bytes)
            .map_err(|e| format!("icon {}: {e}", icon.display()))?;
    }
    modules::on_interrupt(shared.clone());
    if args.headless {
        let headless = launcher.open_headless(runner, w as f32, h as f32, args.scale);
        modules::input::set(&shared, headless.input());
        if let Some(addr) = args.serve {
            if let Some(publisher) = publisher {
                publisher.serve(headless, addr, enrolled)?;
            } else {
                remote::serve(headless, addr)?;
            }
        } else {
            headless.run();
        }
    } else {
        launcher.size(w, h).run(runner).map_err(|e| e.to_string())?;
    }
    Ok(shared.exit.lock().unwrap().unwrap_or(0))
}

/// Each exported composition gets a fresh process/host state. Preview
/// callbacks and fixed clocks are shared with the normal deck contract;
/// live activation hooks never run, and capture errors identify the target.
fn export_presentation(
    args: &Args,
    project: &project::Project,
    lua: &mlua::Lua,
    directory: &std::path::Path,
) -> Result<i32, String> {
    let export = || -> mlua::Result<()> {
        let encode: mlua::Function = lua
            .globals()
            .get::<mlua::Table>("kui")?
            .get::<mlua::Table>("json")?
            .get("encode")?;
        let decode: mlua::Function = lua
            .globals()
            .get::<mlua::Table>("kui")?
            .get::<mlua::Table>("json")?
            .get("decode")?;
        let plan_fn: mlua::Function = lua
            .globals()
            .get("__kit_export_plan")
            .map_err(|_| mlua::Error::runtime("--export requires a kit.presentation deck"))?;
        let plan: mlua::Table = decode.call(plan_fn.call::<String>(args.export_steps)?)?;
        let directory = std::path::absolute(directory).map_err(mlua::Error::external)?;
        std::fs::create_dir_all(&directory).map_err(mlua::Error::external)?;
        let exe = std::env::current_exe().map_err(mlua::Error::external)?;
        let (w, h) = args.size.unwrap_or(project.size);
        let appearance = if args.appearance == kui_native::Appearance::Dark {
            "dark"
        } else {
            "light"
        };
        for (ordinal, item) in plan.clone().sequence_values::<mlua::Table>().enumerate() {
            let item = item?;
            let key: String = item.get("key")?;
            let step: u32 = item.get("step")?;
            let image = format!("{:04}.png", ordinal + 1);
            let mut cmd = std::process::Command::new(&exe);
            cmd.arg("run")
                .arg(&args.path)
                .arg("--shot")
                .arg(directory.join(&image))
                .args([
                    "--after",
                    "0",
                    "--size",
                    &format!("{w}x{h}"),
                    "--scale",
                    &args.scale.to_string(),
                    "--appearance",
                    appearance,
                    "--capture-time",
                    &args.export_time.to_string(),
                    "--",
                ])
                .args(&args.rest)
                .args([
                    "--presentation-capture",
                    &key,
                    "--presentation-step",
                    &step.to_string(),
                    "--presentation-time",
                    &args.export_time.to_string(),
                    "--presentation-width",
                    &w.to_string(),
                    "--presentation-height",
                    &h.to_string(),
                ]);
            let result = cmd.output().map_err(mlua::Error::external)?;
            let stderr = String::from_utf8_lossy(&result.stderr);
            if !result.status.success() || stderr.contains("warning [") {
                return Err(mlua::Error::runtime(format!(
                    "export slide {key}, step {step}: {stderr}"
                )));
            }
            item.set("image", image)?;
            item.set("timestamp_ms", args.export_time)?;
        }
        let manifest = lua.create_table()?;
        manifest.set("version", 1)?;
        manifest.set("width", w)?;
        manifest.set("height", h)?;
        manifest.set("scale", args.scale)?;
        manifest.set("appearance", appearance)?;
        manifest.set("frames", plan)?;
        let text: String = encode.call(manifest)?;
        std::fs::write(directory.join("manifest.json"), text).map_err(mlua::Error::external)?;
        println!("kui: exported presentation to {}", directory.display());
        Ok(())
    };
    export().map(|()| 0).map_err(|e| e.to_string())
}

fn check(args: &Args) -> Result<i32, String> {
    let project = project::find(&args.path)?;
    tooling::refresh(&project);
    let files = project::teal_files(&project.dir);
    if files.is_empty() {
        println!(
            "no .tl files under {}; plain .lua needs no check",
            project.dir.display()
        );
        return Ok(0);
    }
    let problems = teal::check(&project.dir, &files)?;
    for p in &problems {
        let file = p.file.strip_prefix(&project.dir).unwrap_or(&p.file);
        println!("{}:{}:{}: {}", file.display(), p.line, p.col, p.msg);
    }
    if problems.is_empty() {
        println!("ok: {} file(s) checked", files.len());
        Ok(0)
    } else {
        println!("{} problem(s) in {} file(s)", problems.len(), files.len());
        Ok(1)
    }
}

const NEW_MAIN: &str = r#"-- Your app: `kui run` (or `kui run --watch`) in this folder.
local kit = require("kit.ui")

-- State is yours; init() runs once, and a --watch reload keeps `model`.
function init()
  return { count = 0, joke = nil }
end

-- Every event your nodes raise, and every kui.dispatch, arrives here.
function update(msg)
  if msg.kind == "add" then
    model.count = model.count + 1
  elseif msg.kind == "fetch" then
    -- A task: the request waits without stopping the window drawing.
    kui.spawn(function()
      local r = kui.http.get("https://icanhazdadjoke.com/", { headers = { accept = "text/plain" } })
      kui.dispatch({ kind = "joke", text = r.body })
    end)
  elseif msg.kind == "joke" then
    model.joke = msg.text
  end
end

function view(env)
  return column { width = "grow", height = "grow",
    kit.settings({ skin = "ledger" }),
    kit.toolbar({}, {
      kit.button({ label = "Add one", variant = "primary", on_press = { kind = "add" } }),
      kit.button({ label = "Fetch a joke", on_press = { kind = "fetch" } }),
    }),
    column { pad = 16, gap = 12,
      kit.stat({ label = "Count", value = tostring(model.count) }),
      model.joke and kit.code({ text = model.joke, wrap = true }) or nil,
    },
  }
end
"#;

fn new(args: &Args) -> Result<i32, String> {
    let dir = &args.path;
    if dir.as_os_str() == "." {
        return Err("kui new <dir>: name the folder to start the app in".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let main = dir.join("main.lua");
    if main.exists() {
        return Err(format!("{} exists; not overwriting it", main.display()));
    }
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "app".into());
    std::fs::write(&main, NEW_MAIN).map_err(|e| format!("{}: {e}", main.display()))?;
    let tooling = if args.tooling.any() {
        format!("  tooling = {},\n", args.tooling.lua())
    } else {
        String::new()
    };
    std::fs::write(
        dir.join("kui.config.lua"),
        format!("return {{\n  name = {name:?},\n  entry = \"main.lua\",\n  size = {{ w = 900, h = 600 }},\n{tooling}}}\n"),
    )
    .map_err(|e| e.to_string())?;
    types(dir, args.tooling)?;
    println!(
        "started {}: kui run --watch {}",
        dir.display(),
        dir.display()
    );
    Ok(0)
}

/// `kui types`: the declarations an editor reads, in `.kui/types`, and a
/// `.luarc.json` that points lua-language-server at them (left alone when
/// there is one); with `--docs` or `--agents`, or a manifest that opted
/// into them, the docs in `.kui/docs` and the agent block too, the flags
/// remembered in the manifest (ADR 0071).
fn types(dir: &std::path::Path, want: project::Tooling) -> Result<(), String> {
    let types = tooling::write_types(dir)?;
    let luarc = dir.join(".luarc.json");
    if !luarc.exists() {
        std::fs::write(
            &luarc,
            r#"{
  "runtime.version": "Lua 5.4",
  "workspace.library": [".kui/types"],
  "diagnostics.globals": ["view", "update", "init", "on_message", "model"]
}
"#,
        )
        .map_err(|e| format!("{}: {e}", luarc.display()))?;
    }
    // Teal finds `kui.d.tl` and `kit/ui.d.tl` through `include_dir`.
    let tlconfig = dir.join("tlconfig.lua");
    if !tlconfig.exists() {
        std::fs::write(
            &tlconfig,
            "return { include_dir = { \".kui/types\" }, global_env_def = \"kui\" }\n",
        )
        .map_err(|e| format!("{}: {e}", tlconfig.display()))?;
    }
    println!("wrote {} (LuaLS and Teal declarations)", types.display());
    // Without the flags a manifest that does not run is `kui run`'s to
    // report, as it was before the manifest had a say here.
    let have = if want.any() {
        project::tooling_of(dir)?
    } else {
        project::tooling_of(dir).unwrap_or_default()
    };
    let opted = have.union(want);
    if want.any()
        && let Some(manifest) = tooling::remember(dir, want)?
    {
        println!(
            "wrote tooling = {} into {}",
            opted.lua(),
            manifest.display()
        );
    }
    if opted.any() {
        let docs = tooling::write_docs(dir)?;
        println!(
            "wrote {} (this kui's docs: props.md, howto.md, kit.md, book/, adr/)",
            docs.display()
        );
    }
    if opted.agents {
        let file = tooling::write_agent_block(dir)?;
        println!("wrote the agent block in {}", file.display());
    }
    Ok(())
}

const DOCS_USAGE: &str = "\
kui docs — the docs of this kui, carried with it (ADR 0071)

usage:
  kui docs                 open the book in the browser
  kui docs <query>         search props.md, the howto and Kit's component reference
                           (a prop in either spelling, a component, a question)
  kui docs --all <query>   every match, not the best ten
  kui docs --adr <n>       print ADR n; kui docs --adr alone lists them

kui new and kui types take --docs to write all of them into .kui/docs.
";

/// `kui docs`: open the book, search the carried docs, or print an ADR.
fn docs_cmd(argv: &[String]) -> Result<i32, String> {
    let (mut all, mut adr, mut list) = (false, None, false);
    let mut words = Vec::new();
    let mut it = argv.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{DOCS_USAGE}");
                return Ok(0);
            }
            "--all" => all = true,
            "--adr" => match it.next() {
                Some(n) => adr = Some(n.clone()),
                None => list = true,
            },
            other if other.starts_with("--") => {
                return Err(format!("unknown option {other}\n\n{DOCS_USAGE}"));
            }
            w => words.push(w.to_string()),
        }
    }
    let adrs = docs::adrs();
    if list {
        let lines: Vec<String> = adrs
            .iter()
            .map(|(n, title, _)| format!("{n:04}  {title}\n"))
            .collect();
        print_all(&lines.concat());
        return Ok(0);
    }
    if let Some(n) = adr {
        let want: u32 = n
            .trim()
            .parse()
            .map_err(|_| format!("--adr takes a number, as 68 or 0068, not {n}"))?;
        let Some((_, _, text)) = adrs.iter().find(|(m, _, _)| *m == want) else {
            return Err(format!(
                "no ADR {want} in kui {}; kui docs --adr lists the {}",
                compat::VERSION,
                adrs.len()
            ));
        };
        print_all(text);
        return Ok(0);
    }
    if words.is_empty() {
        return open_book(docs::BOOK);
    }
    let query = words.join(" ");
    let width = std::env::var("COLUMNS")
        .ok()
        .and_then(|c| c.parse().ok())
        .unwrap_or(80usize)
        .clamp(50, 120);
    let hits = docs::search(&query);
    let cap = if all { hits.len() } else { 10 };
    let mut out = String::new();
    for hit in hits.iter().take(cap) {
        out.push_str(&docs::render(hit, width));
        out.push('\n');
    }
    let more = hits.len().saturating_sub(cap);
    if more > 0 {
        out.push_str(&format!(
            "{more} more; kui docs --all {query} prints every match\n"
        ));
    }
    let records = docs::adrs_matching(&query);
    if !records.is_empty() {
        let named: Vec<String> = records
            .iter()
            .take(5)
            .map(|(n, t)| format!("{n:04} {t}"))
            .collect();
        out.push_str(&format!(
            "ADRs: {} (kui docs --adr <n>)\n",
            named.join("; ")
        ));
    }
    let found = !(hits.is_empty() && records.is_empty());
    if !found {
        out.push_str(&format!(
            "nothing in props.md, the howto or Kit's reference matches {query:?}; kui docs --adr lists the ADRs\n"
        ));
    }
    print_all(&out);
    Ok(if found { 0 } else { 1 })
}

/// Prints `text`, quietly stopping when the reader has gone (`| head`).
fn print_all(text: &str) {
    use std::io::Write;
    let _ = std::io::stdout().lock().write_all(text.as_bytes());
}

/// The book in the browser — `KUI_BROWSER`, when set, is the command that
/// opens it — and where it is, printed. The book is published from each
/// release to one address, so it says that it is the latest release's.
fn open_book(url: &str) -> Result<i32, String> {
    println!("the book: {url}");
    println!(
        "it is the latest release's: the book has no copy per version, and this is kui {} — \
         `kui docs <query>` and `kui docs --adr <n>` read this version's own",
        compat::VERSION
    );
    match std::env::var("KUI_BROWSER").ok().filter(|b| !b.is_empty()) {
        Some(cmd) => {
            let status = kui_native::spawn::status(std::process::Command::new(&cmd).arg(url))
                .map_err(|e| format!("KUI_BROWSER {cmd}: {e}"))?;
            if !status.success() {
                return Err(format!("KUI_BROWSER {cmd} {url}: {status}"));
            }
        }
        None => kui_native::open_external(url)?,
    }
    Ok(0)
}

const PACK_USAGE: &str = "\
kui pack — build the app for any platform (ADR 0068)

usage: kui pack [path] [options]

  --target T,...       linux-x64, linux-arm64, darwin-arm64, win32-x64, or all (default: this machine)
  --format F,...       exe (Windows), app (macOS), bin (Linux), npm, kui (the archive alone), or web;
                       default: each target's own
  --out DIR            where the builds go (default: dist)
  --bytecode           compile the app's Lua to bytecode (sources by default)
  --strip              with --bytecode, drop the debug information
  --macos-notarize     Developer ID sign, notarize and staple the .app before zipping (rcodesign)
                       requires MACOS_P12_FILE, MACOS_P12_PASSWORD_FILE and APPLE_NOTARY_API_KEY_FILE
  --installer URL      also write install.sh and install.ps1 fetching the builds from URL
  --runner FILE        use a local runner binary or web runner zip
  --runner-mirror URL  fetch runners from a mirror with the release's layout (also KUI_RUNNER_MIRROR)

Linux .app builds require rcodesign on PATH and default to ad hoc signing for local testing.
The app needs an id in kui.config.lua. It packs the runner it pins (kui = \"<version>\"),
else this one; runners for other versions or platforms come from the release.
";

fn split_list(v: &str) -> Vec<String> {
    v.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn pack_cmd(argv: &[String]) -> Result<i32, String> {
    let mut o = pack::Opts {
        macos_notarize: false,
        path: PathBuf::from("."),
        targets: Vec::new(),
        formats: Vec::new(),
        out: PathBuf::from("dist"),
        bytecode: false,
        strip: false,
        installer: None,
        runner: None,
        mirror: None,
    };
    let mut it = argv.iter();
    let mut path = None;
    while let Some(a) = it.next() {
        let mut val = |name: &str| {
            it.next()
                .cloned()
                .ok_or(format!("{name} needs a value\n\n{PACK_USAGE}"))
        };
        match a.as_str() {
            "-h" | "--help" => {
                print!("{PACK_USAGE}");
                return Ok(0);
            }
            "--target" => o.targets.extend(split_list(&val("--target")?)),
            "--format" => o.formats.extend(split_list(&val("--format")?)),
            "--out" => o.out = PathBuf::from(val("--out")?),
            "--bytecode" => o.bytecode = true,
            "--strip" => o.strip = true,
            "--macos-notarize" => o.macos_notarize = true,
            "--installer" => o.installer = Some(val("--installer")?),
            "--runner" => o.runner = Some(PathBuf::from(val("--runner")?)),
            "--runner-mirror" => o.mirror = Some(val("--runner-mirror")?),
            other if other.starts_with("--") => {
                return Err(format!("unknown option {other}\n\n{PACK_USAGE}"));
            }
            other => {
                if path.replace(PathBuf::from(other)).is_some() {
                    return Err(format!("one path at a time\n\n{PACK_USAGE}"));
                }
            }
        }
    }
    if let Some(p) = path {
        o.path = p;
    }
    if o.strip && !o.bytecode {
        return Err("--strip drops bytecode's debug information: it needs --bytecode".into());
    }
    o.mirror = release::mirror(o.mirror.as_deref());
    pack::run(&o)
}

/// `kui upgrade [version]`: this binary replaced by the release's.
fn upgrade(argv: &[String]) -> Result<i32, String> {
    let mut version = "latest".to_string();
    let mut mirror = None;
    let mut it = argv.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--mirror" => mirror = it.next().cloned(),
            "-h" | "--help" => {
                println!(
                    "kui upgrade [version] [--mirror URL]: replace this kui with the release's (default: the latest)"
                );
                return Ok(0);
            }
            v => version = v.to_string(),
        }
    }
    let mirror = release::mirror(mirror.as_deref());
    let exe = std::env::current_exe().map_err(|e| format!("this kui's path: {e}"))?;
    let exe = crate::paths::canonical(&exe).unwrap_or(exe);
    let shown = exe.to_string_lossy().replace('\\', "/");
    if shown.contains("/node_modules/") {
        return Err(format!(
            "this kui came with npm: npm i -g @qxuken/kui-cli@{version}"
        ));
    }
    if shown.contains("/Cellar/") || shown.contains("/homebrew/") || shown.contains("/linuxbrew/") {
        return Err("this kui came with Homebrew: brew upgrade kui".into());
    }
    if shown.contains("/target/debug/") || shown.contains("/target/release/") {
        return Err(format!(
            "this kui is a build from source ({}); cargo build it again",
            exe.display()
        ));
    }
    let platform =
        release::current_platform().ok_or("the release has no runner for this machine")?;
    let version = release::resolve(&version, mirror.as_deref())?;
    if version == compat::VERSION {
        println!("kui {version} already");
        return Ok(0);
    }
    let base = release::base_url(mirror.as_deref(), &version);
    let sums = release::sums(&base)?;
    let asset = release::fetch_verified(&base, &release::asset_name(&version, platform), &sums)?;
    let bin = release::binary_from_asset(&asset, platform)?;
    let new = exe.with_extension("new");
    std::fs::write(&new, &bin).map_err(|e| format!("{}: {e}", new.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    // A running exe cannot be deleted on Windows, but it can be renamed.
    if cfg!(windows) {
        let old = exe.with_extension("old");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&exe, &old).map_err(|e| format!("{}: {e}", exe.display()))?;
    }
    std::fs::rename(&new, &exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    println!("kui {} → {version} ({})", compat::VERSION, exe.display());
    Ok(0)
}

/// `kui runners fetch <version> --to <dir>`.
fn runners(argv: &[String]) -> Result<i32, String> {
    let usage = "kui runners fetch <version|latest> --to <dir> [--mirror URL]";
    let mut it = argv.iter();
    if it.next().map(String::as_str) != Some("fetch") {
        return Err(format!("usage: {usage}"));
    }
    let (mut version, mut to, mut mirror) = (None, None, None);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--to" => to = it.next().cloned(),
            "--mirror" => mirror = it.next().cloned(),
            v => version = Some(v.to_string()),
        }
    }
    let (Some(version), Some(to)) = (version, to) else {
        return Err(format!("usage: {usage}"));
    };
    let mirror = release::mirror(mirror.as_deref());
    release::fetch_all(&version, std::path::Path::new(&to), mirror.as_deref())?;
    Ok(0)
}
