//! The standard library under `kui.*` (ADR 0064, decision 3), each module a
//! table of Rust functions in the Lua state, and what they share: the
//! state's inbox, the app's folder, and the servers and workers it runs.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use mlua::{Lua, Table};

use crate::ops::Ops;

pub mod audio;
pub mod crypto;
pub mod formats;
pub mod fs;
pub mod http;
pub mod input;
pub mod log;
pub(crate) mod operations;
#[cfg(target_os = "macos")]
mod pipe_events;
pub mod process;
pub mod secrets;
pub mod sqlite;
pub mod timer;
#[cfg(all(
    feature = "document-sessions",
    any(windows, target_os = "macos", target_os = "linux")
))]
#[cfg_attr(any(windows, not(feature = "watch-preview")), allow(dead_code))]
pub(crate) mod watch;
pub mod worker;

/// What every module of one Lua state reaches: kept as the state's app
/// data, an `Arc` so the threads it starts can hold it.
pub struct Shared {
    pub ops: Ops,
    pub run: Arc<crate::context::RunContext>,
    pub audio_output: std::sync::OnceLock<kui_native::audio::OutputRoute>,
    pub input: Mutex<Option<kui_native::HeadlessInput>>,
    /// The app's folder: what a relative path is read against.
    pub dir: PathBuf,
    /// The servers this state runs, by id.
    pub servers: Mutex<HashMap<u64, http::Server>>,
    /// The workers this state started, by id.
    pub workers: Mutex<HashMap<u64, worker::Handle>>,
    /// Errors raised in tasks, handlers and `update`, newest last, for the
    /// window to show; each was printed as it came.
    pub errors: Mutex<ErrorHistory>,
    /// `kui.exit(code)` was called.
    pub exit: Mutex<Option<i32>>,
    /// Inside a worker: its id and the app's inbox, where its dispatches go.
    pub worker: Option<(u64, Ops)>,
    pub timers: timer::Timers,
    /// Processes `kui.process.spawn` started that end with the app.
    pub children: process::Children,
    /// `kui.devtools(on)` asked the panel on (`Some(true)`), off, or
    /// toggled (`None`) — and on a tab, given one — for the next frame.
    pub devtools: Mutex<Option<(Option<bool>, Option<String>)>>,
}

#[derive(Default)]
pub struct ErrorHistory {
    pub entries: Vec<String>,
    pub total: usize,
}

impl ErrorHistory {
    pub fn since(&self, cursor: usize) -> &[String] {
        &self.entries[self
            .entries
            .len()
            .saturating_sub(self.total.saturating_sub(cursor))..]
    }
}

impl Shared {
    /// Stop native owners before joining operations and deleting run files.
    /// Tests own a Shared even when they never start an app view.
    pub fn shutdown(&self) {
        self.run
            .closed
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.ops.close();
        self.timers.shutdown();
        self.children.kill_all();
        worker::stop_all(self);
        self.servers.lock().unwrap().clear();
        self.run.retire(&self.ops);
    }

    pub fn new(dir: PathBuf, worker: Option<(u64, Ops)>) -> Arc<Self> {
        Self::in_run(dir, worker, crate::context::RunContext::new())
    }

    pub fn in_run(
        dir: PathBuf,
        worker: Option<(u64, Ops)>,
        run: Arc<crate::context::RunContext>,
    ) -> Arc<Self> {
        let ops = Ops::default();
        if run.testing {
            let weak = Arc::downgrade(&run);
            let actor = worker.as_ref().map(|w| w.0);
            let causes = Mutex::new(HashMap::new());
            ops.observe(move |kind, id, value| {
                if let Some(run) = weak.upgrade() {
                    let mut causes = causes.lock().unwrap();
                    let step = *causes
                        .entry(id)
                        .or_insert_with(|| run.step.load(std::sync::atomic::Ordering::Relaxed));
                    run.record_at(
                    kind,
                    actor,
                    step,
                    serde_json::json!({"id":id,"value":value.map(crate::testing::artifact::value)}),
                );
                }
            });
        }
        let children = run.children.clone();
        Arc::new(Shared {
            run,
            audio_output: Default::default(),
            input: Mutex::default(),
            timers: timer::Timers::new(ops.clone()),
            ops,
            dir,
            servers: Mutex::default(),
            workers: Mutex::default(),
            errors: Mutex::default(),
            exit: Mutex::default(),
            worker,
            children,
            devtools: Mutex::default(),
        })
    }

    /// A path the app named, against its folder when relative.
    pub fn path(&self, p: &str) -> PathBuf {
        let p = std::path::Path::new(p);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.dir.join(p)
        }
    }

    pub fn task_error(&self, msg: String) {
        self.error(msg);
        if self.worker.is_none() && TASK_ERROR_EXITS.load(std::sync::atomic::Ordering::Relaxed) {
            let mut exit = self.exit.lock().unwrap();
            if exit.unwrap_or(0) == 0 {
                *exit = Some(1);
            }
            drop(exit);
            self.ops.poke();
        }
    }

    pub fn error(&self, msg: String) {
        // `kui.parse_args` stopping the script after `--help`.
        // Stopping a busy worker interrupts Lua through its instruction
        // hook. The closed worker has no more user callbacks to report.
        if msg.contains(EXIT_MARK) || (self.worker.is_some() && self.ops.closed()) {
            return;
        }
        eprintln!("kui: {msg}");
        log::push("error", msg.clone());
        let mut errors = self.errors.lock().unwrap();
        errors.total += 1;
        errors.entries.push(msg);
        let n = errors.entries.len();
        if n > 20 {
            errors.entries.drain(..n - 20);
        }
    }
}

/// The app's own arguments, what followed `--` on the command line.
static ARGS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

pub fn arguments() -> Vec<String> {
    ARGS.get().cloned().unwrap_or_default()
}
pub fn name() -> Option<String> {
    NAME.get().cloned()
}

pub fn set_args(args: Vec<String>) {
    let _ = ARGS.set(args);
}

/// `--headless`: a task that throws ends the run with 1, so a headless
/// test that fails says so instead of waiting for a `kui.exit` that the
/// throw skipped.
static TASK_ERROR_EXITS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_task_error_exits(on: bool) {
    TASK_ERROR_EXITS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The app's name, the manifest's: what `kui.parse_args` calls it.
static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn set_name(name: String) {
    let _ = NAME.set(name);
}

/// Who the app is and where it writes (ADR 0068): `kui.id`,
/// `kui.app_version`, `kui.data_dir`, `kui.cache_dir`, and `kui.packed`
/// when it runs from a packed archive.
#[derive(Clone, Default)]
pub struct AppInfo {
    pub id: String,
    pub version: Option<String>,
    pub data_dir: std::path::PathBuf,
    pub cache_dir: std::path::PathBuf,
    /// What `kui.pack.lua` said, for a packed app: (runner, bytecode, hash).
    pub packed: Option<(String, bool, String)>,
}

static APP: std::sync::OnceLock<AppInfo> = std::sync::OnceLock::new();

pub fn set_app(info: AppInfo) {
    let _ = APP.set(info);
}

pub fn app() -> Option<&'static AppInfo> {
    APP.get()
}

/// Lua loads bytecode as readily as source, and does not check it: a
/// crafted chunk can crash the process. So the runner loads source only —
/// `load`, `loadfile`, `dofile` and `require`'s file searcher — except from
/// a packed app's own folder, which `kui pack --bytecode` wrote (ADR 0068,
/// decision 12).
///
/// Installed before the `.tl` searcher, which goes in ahead of it.
pub fn install_loader(lua: &Lua) -> mlua::Result<()> {
    let loadfile = lua.create_function(|lua, (path, env): (String, Option<Table>)| {
        let path = std::path::Path::new(&path);
        let packed = crate::packed::dir().is_some_and(|dir| path.starts_with(dir));
        Ok(kui_runner::loader::load_file(lua, path, env, packed))
    })?;
    kui_runner::loader::install(lua, loadfile, true)
}

/// What `kui.parse_args` raises to stop the script once it has printed
/// help or a mistake and set the exit: no failure to report.
pub const EXIT_MARK: &str = "kui: exit requested";

/// The OS, as `kui.platform` names it.
const PLATFORM: &str = match std::env::consts::OS.as_bytes() {
    b"macos" => "macos",
    b"windows" => "windows",
    b"linux" => "linux",
    _ => std::env::consts::OS,
};

/// Ctrl-C, or a `kill`, in the terminal the app runs from: a `kui.exit`
/// with the signal's code, so the window closes the way it closes from
/// its button and `on_exit` runs. A second one ends the process at once.
/// The handler only writes a byte to a pipe; a thread waits on the other
/// end, so nothing polls.
#[cfg(unix)]
pub fn on_interrupt(shared: Arc<Shared>) {
    use std::sync::atomic::{AtomicI32, Ordering};
    static WRITE: AtomicI32 = AtomicI32::new(-1);
    extern "C" fn handler(sig: libc::c_int) {
        let fd = WRITE.load(Ordering::Relaxed);
        let b = sig as u8;
        // SAFETY: write(2) is async-signal-safe, the buffer is one byte.
        unsafe { libc::write(fd, (&b as *const u8).cast(), 1) };
    }
    let mut fds = [0; 2];
    // SAFETY: a fresh pipe; its ends live for the process.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return;
    }
    WRITE.store(fds[1], Ordering::Relaxed);
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: the handler only writes to the pipe.
        unsafe { libc::signal(sig, handler as *const () as libc::sighandler_t) };
    }
    let read = fds[0];
    let shared = Arc::downgrade(&shared);
    let _ = std::thread::Builder::new()
        .name("kui-signals".into())
        .spawn(move || {
            let mut seen = false;
            loop {
                let mut b = 0u8;
                // SAFETY: reads one byte into `b`.
                let n = unsafe { libc::read(read, (&mut b as *mut u8).cast(), 1) };
                if n <= 0 {
                    return;
                }
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                if seen {
                    shared.children.kill_all();
                    std::process::exit(128 + b as i32);
                }
                seen = true;
                shared.exit.lock().unwrap().get_or_insert(128 + b as i32);
                shared.ops.poke();
            }
        });
}

#[cfg(not(unix))]
pub fn on_interrupt(_shared: Arc<Shared>) {}

/// The state's shared half, from inside a Lua function.
pub fn shared(lua: &Lua) -> Arc<Shared> {
    lua.app_data_ref::<Arc<Shared>>()
        .expect("the kui runner's state is installed")
        .clone()
}

use kui_runner::app::ARGS_LUA;
pub use kui_runner::result::{coded, fail, fail_as, failure, io_code, split, tried, try_fn};
/// The runtime's Lua half (tasks, dispatch, the router).
const RUNTIME: &str = include_str!("../lua/runtime.lua");
fn message(e: &mlua::Error) -> String {
    failure(e).0
}

/// Refresh case-owned metadata without replacing the controller's test DSL.
pub fn install_context(lua: &Lua, kui: &Table, shared: &Shared) -> mlua::Result<()> {
    kui.set("args", shared.run.args.lock().unwrap().clone())?;
    kui.set("name", shared.run.name.clone())?;
    kui.set(
        "platform",
        if shared.run.testing {
            "linux"
        } else {
            PLATFORM
        },
    )?;
    kui.set(
        "cpus",
        if shared.run.testing {
            1
        } else {
            std::thread::available_parallelism().map_or(1, |n| n.get())
        },
    )?;
    if let Some(app) = &shared.run.app {
        kui.set("id", app.id.clone())?;
        kui.set("app_version", app.version.clone())?;
        kui.set("data_dir", app.data_dir.to_string_lossy().as_ref())?;
        kui.set("cache_dir", app.cache_dir.to_string_lossy().as_ref())?;
        kui.set("packed", mlua::Value::Nil)?;
        if let Some((runner, bytecode, hash)) = &app.packed {
            let t = lua.create_table()?;
            t.set("runner", runner.as_str())?;
            t.set("bytecode", *bytecode)?;
            t.set("hash", hash.as_str())?;
            kui.set("packed", t)?;
        }
    }
    Ok(())
}

pub fn install(lua: &Lua, shared: Arc<Shared>) -> mlua::Result<()> {
    lua.set_app_data(shared.clone());
    let kui = lua.create_table()?;
    kui.set(
        "__block",
        lua.create_function(|lua, id: u64| {
            let s = shared_of(lua);
            if s.run.clock.virtual_time().is_some() {
                loop {
                    if s.ops.closed() {
                        return Ok(answer_to_lua(lua, Err("[closed] app run ended".into())));
                    }
                    if let Some(answer) = s.ops.try_answer(id) {
                        return Ok(answer_to_lua(lua, answer));
                    }
                    if let Some(at) = s.run.clock.next_due().filter(|_| s.worker.is_none()) {
                        let now = s.run.clock.virtual_time().unwrap();
                        s.run
                            .clock
                            .advance((at - now).max(0.0))
                            .map_err(mlua::Error::runtime)?;
                    } else {
                        s.ops.wait_any(std::time::Duration::from_millis(1));
                    }
                }
            }
            Ok(answer_to_lua(lua, s.ops.block_on(id)))
        })?,
    )?;
    kui.set(
        "__poke",
        lua.create_function(|lua, frame: Option<bool>| {
            shared_of(lua).ops.queued(frame.unwrap_or(false));
            Ok(())
        })?,
    )?;
    kui.set(
        "__task_error",
        lua.create_function(|lua, msg: String| {
            let s = shared_of(lua);
            s.task_error(msg);
            Ok(())
        })?,
    )?;
    // The message alone of an error `try_transaction` caught from the
    // app's function, where a Rust call's error arrives as "runtime
    // error: …" with a traceback.
    kui.set(
        "__message",
        lua.create_function(|_, v: mlua::Value| {
            Ok(match v {
                mlua::Value::Error(e) => message(&e),
                mlua::Value::String(s) => s.to_string_lossy(),
                other => other.to_string()?,
            })
        })?,
    )?;
    kui.set(
        "exit",
        lua.create_function(|lua, code: Option<i32>| {
            shared_of(lua)
                .exit
                .lock()
                .unwrap()
                .get_or_insert(code.unwrap_or(0));
            shared_of(lua).ops.poke();
            Ok(())
        })?,
    )?;
    kui.set(
        "now",
        lua.create_function(|lua, ()| Ok(shared_of(lua).run.clock.now_ms()))?,
    )?;
    kui.set("dir", shared.dir.to_string_lossy().as_ref())?;
    kui.set("version", env!("CARGO_PKG_VERSION"))?;
    install_context(lua, &kui, &shared)?;
    // Spelled as `dir` is (`paths::canonical`), so the two compare: on
    // Windows `current_dir` keeps a short name (`RUNNER~1`) the app's
    // folder has expanded.
    if let Ok(cwd) = std::env::current_dir() {
        let cwd = crate::paths::canonical(&cwd).unwrap_or(cwd);
        kui.set("cwd", cwd.to_string_lossy().as_ref())?;
    }
    if shared.worker.is_some() {
        kui.set("__worker", true)?;
    }
    // `kui.devtools(on)`: the panel on, off, or (with nothing) toggled;
    // `kui.devtools("log")` on, at that tab.
    kui.set(
        "devtools",
        lua.create_function(|lua, on: mlua::Value| {
            let s = shared_of(lua);
            let ask = match on {
                mlua::Value::Boolean(b) => (Some(b), None),
                mlua::Value::String(t) => (Some(true), Some(t.to_str()?.to_string())),
                _ => (None, None),
            };
            *s.devtools.lock().unwrap() = Some(ask);
            s.ops.poke();
            Ok(())
        })?,
    )?;
    install_env(lua, &kui)?;
    log::install(lua, &kui)?;
    formats::install(lua, &kui)?;
    crypto::install(lua, &kui)?;
    crate::snapshot::install(lua, &kui)?;
    secrets::install(lua, &kui)?;
    fs::install(lua, &kui)?;
    timer::install(lua, &kui)?;
    #[cfg(target_os = "macos")]
    if shared.worker.is_none() && shared.dir.join(".kui-native-pipes").is_file() {
        pipe_events::install(lua, &kui)?;
    }
    #[cfg(all(
        feature = "watch-preview",
        any(target_os = "macos", target_os = "linux")
    ))]
    if shared.worker.is_none() && shared.dir.join(".kui-network-watch").is_file() {
        watch::install(lua, &kui)?;
    }
    #[cfg(all(
        feature = "document-sessions",
        any(windows, target_os = "macos", target_os = "linux")
    ))]
    if shared.worker.is_none() && shared.dir.join(".kui-app-origin").is_file() {
        crate::session::exchange::install(lua, &kui)?;
    }
    process::install(lua, &kui)?;
    http::install(lua, &kui)?;
    input::install(lua, &kui)?;
    audio::install(lua, &kui)?;
    crate::testing::ui::install(lua, &kui)?;
    sqlite::install(lua, &kui)?;
    operations::install(lua, &kui)?;
    worker::install(lua, &kui)?;
    // `kui.trace` (ADR 0075): a recording as channels; a watched file's
    // move hands `update` the message `open` was given, or rings the loop.
    let ops = shared.ops.clone();
    let wake: kui_trace::lua::Wake = Arc::new(move |msg| match msg {
        Some(m) => ops.send(crate::ops::Inbound::Dispatch(m.clone())),
        None => ops.poke(),
    });
    let trace = kui_trace::lua::register(lua, Some(wake))?;
    for name in ["open", "read"] {
        let f: mlua::Function = trace.get(name)?;
        trace.set(
            format!("try_{name}"),
            try_fn(lua, move |_, args: mlua::MultiValue| {
                f.call::<mlua::Value>(args)
            })?,
        )?;
    }
    kui.set("trace", trace)?;
    kui.set(
        "__record_enabled",
        lua.create_function(|lua, ()| Ok(shared_of(lua).run.journal.lock().unwrap().is_some()))?,
    )?;
    kui.set(
        "__record_graph",
        lua.create_function(|lua, (kind, text): (String, String)| {
            let s = shared_of(lua);
            let data: serde_json::Value =
                serde_json::from_str(&text).map_err(mlua::Error::external)?;
            s.run.record(&kind, s.worker.as_ref().map(|w| w.0), data);
            Ok(())
        })?,
    )?;
    lua.globals().set("kui", kui.clone())?;
    let loaded: Table = lua.globals().get::<Table>("package")?.get("loaded")?;
    loaded.set("kui", kui)?;
    lua.load(include_str!("../lua/record.lua"))
        .set_name("@kui:record")
        .call::<()>(include_str!("../lua/snapshot.lua"))?;
    lua.load(RUNTIME).set_name("@kui:runtime").exec()?;
    kui_runner::image::install(lua)?;
    lua.load(ARGS_LUA).set_name("@kui:args").exec()?;
    lua.load(include_str!("../lua/test.lua"))
        .set_name("@kui:test")
        .exec()
}

fn shared_of(lua: &Lua) -> Arc<Shared> {
    shared(lua)
}

/// An operation's answer as the `(ok, value, code)` `kui.__await` reads:
/// a failure's code split off its message.
pub fn answer_to_lua(lua: &Lua, a: crate::ops::Answer) -> (bool, mlua::Value, Option<String>) {
    let err = |msg: &str| {
        let (msg, code) = split(msg);
        (
            false,
            mlua::Value::String(lua.create_string(msg).unwrap()),
            Some(code),
        )
    };
    match a {
        Ok(v) => match kui_lua::value_to_lua(lua, &v) {
            Ok(v) => (true, v, None),
            Err(e) => err(&e.to_string()),
        },
        Err(e) => err(&e),
    }
}

/// `kui.env`: the process environment as a table, read once (after the
/// `.env` files, which the runner loads before the app runs), and
/// `kui.getenv(name)` for a live read.
fn install_env(lua: &Lua, kui: &Table) -> mlua::Result<()> {
    let env = lua.create_table()?;
    for (k, v) in std::env::vars() {
        env.set(k, v)?;
    }
    kui.set("env", env)?;
    kui.set(
        "getenv",
        lua.create_function(|_, name: String| Ok(std::env::var(name).ok()))?,
    )?;
    Ok(())
}

/// Runs everything the state's inbox holds through its Lua half: answers
/// resume their tasks, requests start their handlers, workers' messages
/// reach their handlers, then the dispatched messages reach `update`.
/// Returns whether anything ran.
pub fn drain(lua: &Lua) -> mlua::Result<bool> {
    let s = shared(lua);
    if !s.ops.needs_drain() {
        return Ok(false);
    }
    let kui: Table = lua.globals().get("kui")?;
    let resume: mlua::Function = kui.get("__resume")?;
    let request: mlua::Function = kui.get("__request")?;
    let from_worker: mlua::Function = kui.get("__from_worker")?;
    let worker_exit: mlua::Function = kui.get("__worker_exit")?;
    let dispatch_drain: mlua::Function = kui.get("__drain")?;
    // Bound each source by deliveries, including recursive Lua messages.
    // A hot producer must leave time for input, drawing and other sources.
    let draining = s.ops.draining();
    let mut any = false;
    let mut budget = 16_384usize;
    loop {
        let (answers, inbound) = s.ops.take_batch(budget / 3);
        budget -= answers.len() + inbound.len();
        let fresh = !answers.is_empty() || !inbound.is_empty();
        for (id, a) in answers {
            let (ok, v, code) = answer_to_lua(lua, a);
            resume.call::<()>((id, ok, v, code))?;
        }
        for msg in inbound {
            match msg {
                crate::ops::Inbound::WorkerDispatch { from: w, msg } => {
                    from_worker.call::<()>((w, msg.into_lua(lua)?))?;
                }
                crate::ops::Inbound::Dispatch(msg) => {
                    let dispatch: mlua::Function = kui.get("dispatch")?;
                    dispatch.call::<()>(kui_lua::value_to_lua(lua, &msg)?)?;
                }
                crate::ops::Inbound::Request { server, id, req } => {
                    request.call::<()>((server, id, kui_lua::value_to_lua(lua, &req)?))?;
                }
                crate::ops::Inbound::WorkerExit { id, error } => {
                    s.workers.lock().unwrap().remove(&id);
                    worker_exit.call::<()>((id, error))?;
                }
                crate::ops::Inbound::Message(msg) => {
                    if let Ok(f) = lua.globals().get::<mlua::Function>("on_message") {
                        let v = msg.into_lua(lua)?;
                        f.call::<()>(v)
                            .map_err(|e| fail(format!("on_message: {e}")))?;
                    }
                }
            }
        }
        let (delivered, more): (usize, bool) = dispatch_drain.call(budget)?;
        any |= fresh || delivered > 0;
        budget -= delivered;
        if !more && !s.ops.needs_drain() {
            break;
        }
        if budget < 3 {
            drop(draining);
            s.ops.queued(false);
            break;
        }
    }
    Ok(any)
}

#[cfg(test)]
#[test]
fn error_cursor_survives_eviction() {
    let app = Shared::new(PathBuf::new(), None);
    for i in 1..=20 {
        app.error(i.to_string());
    }
    let dismissed = app.errors.lock().unwrap().total;
    app.error("latest".into());
    let errors = app.errors.lock().unwrap();
    assert_eq!(errors.since(0).len(), 20);
    assert_eq!(errors.since(dismissed), ["latest"]);
}

#[cfg(test)]
#[test]
fn empty_turns_skip_lua_but_local_and_inbound_work_still_drain() {
    let app = Shared::new(PathBuf::new(), None);
    let lua = Lua::new();
    install(&lua, app.clone()).unwrap();
    lua.load(
        r#"
        local drain=kui.__drain
        calls,seen=0,0
        kui.__drain=function(limit) calls=calls+1 return drain(limit) end
        function update(n)
            seen=seen+n
            if n==1 then kui.dispatch(2) end
        end
    "#,
    )
    .exec()
    .unwrap();
    assert!(!drain(&lua).unwrap());
    assert_eq!(lua.globals().get::<i32>("calls").unwrap(), 0);
    lua.load("kui.dispatch(1)").exec().unwrap();
    app.ops
        .send(crate::ops::Inbound::Dispatch(kui_core::Value::Int(4)));
    assert!(drain(&lua).unwrap());
    assert_eq!(lua.globals().get::<i32>("seen").unwrap(), 7);
    assert!(!drain(&lua).unwrap());
    assert_eq!(lua.globals().get::<i32>("calls").unwrap(), 1);
}

#[cfg(test)]
#[test]
fn long_dispatch_chains_yield_and_resume_in_order() {
    let app = Shared::new(PathBuf::new(), None);
    let lua = Lua::new();
    install(&lua, app.clone()).unwrap();
    lua.load(
        r#"
        seen=0
        function update(n)
            assert(n==seen+1)
            seen=n
            if n<100002 then kui.dispatch(n+1) end
        end
        kui.dispatch(1)
    "#,
    )
    .exec()
    .unwrap();
    assert!(drain(&lua).unwrap());
    assert_eq!(lua.globals().get::<usize>("seen").unwrap(), 16_384);
    for _ in 0..6 {
        assert!(drain(&lua).unwrap());
    }
    assert!(!drain(&lua).unwrap());
    assert_eq!(lua.globals().get::<usize>("seen").unwrap(), 100_002);
    assert_eq!(app.errors.lock().unwrap().total, 0);
}

#[cfg(test)]
#[test]
fn shutting_down_a_state_releases_the_listening_port() {
    let app = Shared::new(PathBuf::new(), None);
    let lua = Lua::new();
    install(&lua, app.clone()).unwrap();
    let port: u16 = lua
        .load("return kui.http.serve({port=0}).port")
        .eval()
        .unwrap();
    app.shutdown();
    let start = std::time::Instant::now();
    while std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "port {port} still in use"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(test)]
#[test]
fn partially_drained_batches_release_payloads_and_keep_new_work_last() {
    let app = Shared::new(PathBuf::new(), None);
    let lua = Lua::new();
    install(&lua, app.clone()).unwrap();
    lua.load(
        r#"
        seen=0
        weak=setmetatable({}, {__mode="v"})
        function update(msg)
            seen=seen+1
            assert(msg.n==seen)
            if seen==1 then kui.dispatch({n=40001}) end
        end
        for i=1,40000 do
            local msg={n=i}
            weak[i]=msg
            kui.dispatch(msg)
        end
    "#,
    )
    .exec()
    .unwrap();
    assert!(drain(&lua).unwrap());
    lua.load("collectgarbage(); assert(weak[1]==nil and weak[seen+1])")
        .exec()
        .unwrap();
    assert!(drain(&lua).unwrap());
    assert!(drain(&lua).unwrap());
    assert!(!drain(&lua).unwrap());
    assert_eq!(lua.globals().get::<usize>("seen").unwrap(), 40_001);
    assert_eq!(app.errors.lock().unwrap().total, 0);
}
