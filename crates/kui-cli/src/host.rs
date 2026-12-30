//! The window's side of a run: the app's script is an extension under
//! `app` that fills the root, Kit one under `kit`, and this host drains
//! the runtime before each frame (answers, requests, workers' messages,
//! dispatches), reloads under `--watch`, closes on `kui.exit`, and shows
//! what went wrong over the window.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use kui_core::{Color, NodeSpec, TextStyle, Value, WindowCommand, WindowId};
use kui_lua::LuaExtension;
use kui_native::{App, Ui, UiEvent};
use mlua::Lua;

use crate::modules::{self, Shared};
use crate::project::Project;

/// What the app's state looked like before its script ran: the modules a
/// reload must not forget.
type Baseline = Rc<RefCell<Vec<String>>>;

/// Builds the app's extension: the runner's modules, Kit's host module and
/// the `.tl` loader installed, then the entry run. With `fallback`, an
/// entry that fails to load still gives an extension (an empty script),
/// and the error back, for a `--watch` run to show until it is fixed.
pub fn load_app(
    project: &Project,
    shared: Arc<Shared>,
    fallback: bool,
) -> Result<(LuaExtension, Baseline, Option<String>), String> {
    let baseline: Baseline = Rc::default();
    let setup = {
        let (shared, baseline, dir) = (shared.clone(), baseline.clone(), project.dir.clone());
        move |lua: &Lua| -> mlua::Result<()> {
            crate::project::add_path(lua, &dir)?;
            // `env.load_tokens` and `env.load_font_file` read a relative
            // path against the app's folder, as `kui.fs` does.
            kui_lua::set_script_dir(lua, &dir)?;
            modules::install_loader(lua)?;
            crate::teal::install(lua)?;
            crate::kit::install_ui(lua)?;
            modules::install(lua, shared.clone())?;
            let errors = shared.clone();
            kui_lua::set_event_error_handler(lua, move |message| errors.task_error(message));
            let loaded: mlua::Table = lua.globals().get::<mlua::Table>("package")?.get("loaded")?;
            let mut names = Vec::new();
            for pair in loaded.pairs::<String, mlua::Value>() {
                names.push(pair?.0);
            }
            if fallback {
                let reload: mlua::Function = lua
                    .load(include_str!("lua/reload.lua"))
                    .set_name("@kui:reload")
                    .call((
                        lua.create_function(|_, t: mlua::Table| Ok(t.metatable()))?,
                        lua.create_function(|_, (t, mt): (mlua::Table, Option<mlua::Table>)| {
                            t.set_metatable(mt)
                        })?,
                    ))?;
                lua.set_named_registry_value("kui:reload", reload)?;
            }
            *baseline.borrow_mut() = names;
            Ok(())
        }
    };
    let entry = &project.entry;
    let attempt = (|| -> mlua::Result<_> {
        let source = std::fs::read_to_string(entry)
            .map_err(|e| mlua::Error::runtime(format!("{}: {e}", entry.display())))?;
        let src = crate::teal::source_for(entry, &source)?;
        let mut ext =
            LuaExtension::from_source_with(format!("@{}", entry.display()), &src, setup.clone())?;
        if init(ext.lua())? {
            ext.refresh_components()?;
        }
        Ok(ext)
    })();
    let ext = match attempt {
        Ok(ext) => ext,
        Err(e) if fallback && !e.to_string().contains(modules::EXIT_MARK) => {
            // The first entry has no previous generation. Discard its
            // native producers before installing the empty watch state.
            shared.exit.lock().unwrap().take();
            modules::worker::stop_all(&shared);
            shared.timers.shutdown();
            shared.servers.lock().unwrap().clear();
            shared.ops.take();
            let mut s = setup.clone();
            let ext =
                LuaExtension::from_source_with("kui-app", "", &mut s).map_err(|e| e.to_string())?;
            eprintln!("kui: {e}");
            kui_lua::keep_root(ext.lua());
            return Ok((ext, baseline, Some(e.to_string())));
        }
        Err(e) => return Err(e.to_string()),
    };

    // The app's root fill is kept while an animation runs and replayed on
    // a frame only that animation asks for (backlog C138): the runner says
    // when the app's state may have moved (`kui_lua::root_moved`).
    kui_lua::keep_root(ext.lua());
    Ok((ext, baseline, None))
}

/// `model = init()` when the app defines `init` and has no model yet; and
/// the app's `view` wrapped so `kui.next_frame` callbacks run first.
/// Returns whether the script ran an initializer that could change its exports.
fn init(lua: &Lua) -> mlua::Result<bool> {
    let g = lua.globals();
    g.get::<mlua::Table>("kui")?
        .get::<mlua::Function>("__instrument")?
        .call::<()>(())?;
    g.get::<mlua::Table>("kui")?
        .get::<mlua::Function>("__wrap_view")?
        .call::<()>(())?;
    if g.get::<mlua::Value>("model")?.is_nil()
        && let Ok(f) = g.get::<mlua::Function>("init")
    {
        let m: mlua::Value = f.call(())?;
        g.set("model", m)?;
        return Ok(true);
    }
    Ok(false)
}

/// Files that changed since the last look, by modification time: a thread
/// that polls the app's folder and rings the loop.
pub struct Watch {
    changed: Arc<AtomicBool>,
    stop: std::sync::mpsc::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watch {
    pub fn start(project: &Project, shared: Arc<Shared>) -> Watch {
        let changed = Arc::new(AtomicBool::new(false));
        let flag = changed.clone();
        let dir = project.dir.clone();
        let include = project.watch_include.clone();
        let exclude = project.watch_exclude.clone();
        let ops = shared.ops.clone();
        let (stop, rx) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("kui-watch".into())
            .spawn(move || {
                let mut last = snapshot(&dir, &include, &exclude);
                while matches!(
                    rx.recv_timeout(Duration::from_millis(200)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    let now = snapshot(&dir, &include, &exclude);
                    if now != last {
                        last = now;
                        flag.store(true, Ordering::Relaxed);
                        ops.poke();
                    }
                }
            })
            .expect("spawn the watcher");
        Watch {
            changed,
            stop,
            thread: Some(thread),
        }
    }

    fn take(&self) -> bool {
        self.changed.swap(false, Ordering::Relaxed)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn matches_watch(dir: &Path, path: &Path, pattern: &str) -> bool {
    let name = path.strip_prefix(dir).unwrap_or(path).to_string_lossy();
    let full = path.to_string_lossy();
    if cfg!(windows) && crate::project::glob(pattern, &name.replace('\\', "/")) {
        return true;
    }
    crate::project::glob(pattern, &name) || crate::project::glob(pattern, &full)
}

fn snapshot(dir: &Path, include: &[String], exclude: &[String]) -> Vec<(PathBuf, SystemTime)> {
    let mut out = Vec::new();
    // A trailing /** excludes the complete subtree. Other globs may
    // match individual files only, so still visit their siblings.
    let mut descend = |entry: &std::fs::DirEntry| {
        !exclude
            .iter()
            .filter_map(|g| g.strip_suffix("/**"))
            .any(|prefix| {
                matches_watch(dir, &entry.path(), prefix)
                    && entry.file_type().is_ok_and(|ty| ty.is_dir())
            })
    };
    crate::project::walk_filtered(dir, &mut descend, &mut |p| {
        let matches = |g: &String| matches_watch(dir, p, g);
        if (p.extension().is_some_and(|ext| ext == "lua" || ext == "tl")
            || include.iter().any(matches))
            && !exclude.iter().any(matches)
            && let Ok(m) = std::fs::metadata(p).and_then(|m| m.modified())
        {
            out.push((p.to_path_buf(), m));
        }
    });
    out.sort_unstable();
    out
}

pub struct Runner {
    app_root: kui_runner::app::AppRoot,
    exports: Option<kui_core::slot::Reload>,
    /// Windows that have rebuilt their component views since the last reload.
    rebuilt: std::collections::HashSet<WindowId>,
    kit: kui_core::OriginId,
    lua: Lua,
    shared: Arc<Shared>,
    entry: PathBuf,
    baseline: Baseline,
    watch: Option<Watch>,
    load_error: Option<String>,
    closing: bool,
    /// How many of `shared.errors` the user dismissed.
    dismissed: usize,
    /// `--shot`: the picture to take, after how long, and how far along.
    shot: Option<Shot>,
    /// The devtools' Log tab's rows, and the log's revision they hold.
    log: Option<kui_core::channel::Channel>,
    log_rev: u64,
    /// `kui.devtools("log")`: the tab to choose once declared. The Log
    /// tab to start with, so the panel opens on what the app printed
    /// (ADR 0068, decision 21).
    devtools_tab: Option<String>,
    /// The macOS menu bar the runner gives an app that declares none
    /// (ADR 0068, decision 22): its revision once declared, and whether
    /// the app has since declared its own.
    menu: DefaultMenu,
}

/// The runner's own menu bar, until the app declares one.
#[derive(Default)]
struct DefaultMenu {
    declared_rev: Option<u64>,
    app_owns: bool,
    devtools: bool,
}

/// `kui run --shot out.png`: a frame `after` seconds in, written to `path`,
/// then the run ends. With `--record MS`, every frame drawn for that long
/// from then on, written as an animation (`.gif`, `.png`/`.apng`).
pub struct Shot {
    pub path: PathBuf,
    pub after: f64,
    at: Option<f64>,
    awaiting_write: bool,
    /// `--record`: how long to record, in seconds, and when it stops.
    record: Option<f64>,
    stop_at: Option<f64>,
    fixed_time: Option<f64>,
    warmup: u32,
    request: Option<f64>,
}

impl Shot {
    fn advance(&mut self, core: &mut kui_core::Core) {
        if let Some(time) = self.fixed_time {
            core.set_time(time);
            core.env.system.motion = kui_core::MotionPref::Reduced;
        }
        self.request = None;
        if self.awaiting_write {
            return;
        }
        let now = core.now();
        let at = *self.at.get_or_insert(now + self.after);
        if self.fixed_time.is_some() && self.warmup < 3 {
            // Count actual frames, even if Core needs a second layout pass.
            self.warmup += 1;
            self.request = Some(now);
        } else if now < at {
            self.request = Some(at);
        } else if let Some(stop) = self.stop_at {
            if now >= stop {
                core.stop_recording();
                self.awaiting_write = true;
            } else {
                self.request = Some(stop);
            }
        } else {
            let path = self.path.to_string_lossy().into_owned();
            let msg = Some(Value::map([("kui", Value::str("shot"))]));
            if let Some(len) = self.record {
                core.record_to(path, msg);
                self.stop_at = Some(now + len);
                self.request = Some(now);
            } else {
                core.capture_to(path, msg);
                self.awaiting_write = true;
            }
        }
    }

    pub fn new(path: PathBuf, after_ms: f64) -> Self {
        Shot {
            path,
            after: after_ms / 1000.0,
            at: None,
            awaiting_write: false,
            record: None,
            stop_at: None,
            fixed_time: None,
            warmup: 0,
            request: None,
        }
    }

    /// Records `ms` of frames instead of taking one.
    pub fn recording(mut self, ms: Option<f64>) -> Self {
        self.record = ms.map(|ms| ms / 1000.0);
        self
    }

    pub fn fixed_time(mut self, ms: Option<f64>) -> Self {
        self.fixed_time = ms.map(|v| v / 1000.0);
        self
    }
}

impl Runner {
    pub fn new(
        extensions: (LuaExtension, LuaExtension),
        shared: Arc<Shared>,
        project: &Project,
        baseline: Baseline,
        watch: Option<Watch>,
        load_error: Option<String>,
        shot: Option<Shot>,
    ) -> Result<(Self, kui_core::Extensions), String> {
        use kui_core::Fill;
        let (app, kit) = extensions;
        let lua = app.lua().clone();
        let mut exts = kui_core::Extensions::new();
        let (app_root, exports) = if watch.is_some() {
            let exports = exts.push_reloadable_as("app", Box::new(app))?;
            (kui_runner::app::AppRoot::explicit(), Some(exports))
        } else {
            let root = kui_runner::app::AppRoot::new(&app);
            exts.push_as("app", Box::new(app))?;
            (root, None)
        };
        let kit = exts.add(crate::kit::NAMESPACE, Box::new(kit))?;
        Ok((
            Runner {
                app_root,
                exports,
                rebuilt: Default::default(),
                shot,
                kit,
                lua,
                shared,
                entry: project.entry.clone(),
                baseline,
                watch,
                load_error,
                closing: false,
                dismissed: 0,
                log: None,
                log_rev: u64::MAX,
                devtools_tab: Some("kui:log".into()),
                menu: DefaultMenu {
                    devtools: project.devtools_reachable,
                    ..Default::default()
                },
            },
            exts,
        ))
    }

    /// The menu bar an app gets when it declares none, on macOS where the
    /// system owns the bar: the standard menus (ADR 0052) and a View menu
    /// with the devtools. Declared every frame like any bar, until a frame
    /// shows the app declared its own: then it is the app's for good.
    fn default_menu(&mut self, ui: &mut Ui<'_>) {
        if !cfg!(target_os = "macos") || self.menu.app_owns {
            return;
        }
        let core = ui.core();
        if let Some(rev) = self.menu.declared_rev
            && core.menu_bar_revision() != rev
        {
            self.menu.app_owns = true;
            return;
        }
        let mut items = Vec::new();
        if self.menu.devtools {
            items.push(Value::map([
                ("label", "Toggle Developer Tools".into()),
                ("id", "kui:devtools".into()),
                ("accel", "alt+mod+i".into()),
            ]));
        }
        let menus = Value::List(vec![Value::map([
            ("label", "View".into()),
            ("items", Value::List(items)),
        ])]);
        if let Ok(mut bar) = kui_core::MenuBar::from_value(&menus) {
            bar = bar.on_menu(Value::map([("kui", "menu".into())]));
            bar.standard_menus = true;
            core.declare_menu_bar(bar);
            self.menu.declared_rev = Some(core.menu_bar_revision());
        }
    }

    /// Runs the entry again in the same state: the app's own modules
    /// forgotten so they load fresh, its globals — `model` among them —
    /// kept. A load that fails keeps the code that ran before.
    fn reload(&mut self) {
        let result = (|| -> mlua::Result<()> {
            let source = std::fs::read_to_string(&self.entry)
                .map_err(|e| mlua::Error::runtime(format!("{}: {e}", self.entry.display())))?;
            let source = crate::teal::source_for(&self.entry, &source)?;
            let chunk = self
                .lua
                .load(&source)
                .set_name(format!("@{}", self.entry.display()))
                .into_function()?;
            let reload: mlua::Function = self.lua.named_registry_value("kui:reload")?;
            let pending = Rc::new(std::cell::Cell::new(None));
            let candidate = pending.clone();
            let initialize = self.lua.create_function(move |lua, ()| {
                let mut components = LuaExtension::declared_components(lua)?;
                if init(lua)? {
                    components = LuaExtension::declared_components(lua)?;
                }
                let contributions = LuaExtension::declared_contributions(lua)?;
                let exports = kui_core::slot::Exports::new("app", components, contributions)
                    .map_err(mlua::Error::runtime)?;
                candidate.set(Some(exports));
                Ok(())
            })?;
            reload.call::<()>((chunk, self.baseline.borrow().clone(), initialize))?;
            if let (Some(target), Some(exports)) = (&self.exports, pending.take()) {
                target.replace(exports);
            }
            Ok(())
        })();
        modules::audio::after_reload(&self.lua);
        match result {
            Ok(()) => {
                self.rebuilt.clear();
                if let Err(err) = kui_lua::reset_flows(&self.lua) {
                    self.shared
                        .task_error(format!("flow cleanup on reload: {err}"));
                }
                kui_lua::root_moved(&self.lua);
                if self.load_error.take().is_some() {
                    eprintln!("kui: reloaded");
                }
            }
            Err(e) => {
                eprintln!("kui: {e}");
                self.load_error = Some(e.to_string());
            }
        }
    }

    /// `kui.devtools(on)`, and the panel's Log tab: what the app printed
    /// and logged, and the runner's errors, in Kit's log.
    fn devtools(&mut self, ui: &mut Ui<'_>) {
        if let Some((want, tab)) = self.shared.devtools.lock().unwrap().take() {
            let core = ui.core();
            let shown = core.devtools() && core.devtools_dock() != kui_core::DevtoolsDock::Off;
            core.set_devtools(want.unwrap_or(!shown));
            if let Some(tab) = tab {
                // The runner's own tab by its short name; the panel's by theirs.
                let name = if tab == "log" {
                    "kui:log".to_string()
                } else {
                    tab
                };
                self.devtools_tab = Some(name);
            }
        }
        // Hidden (on, docked nowhere, waiting for F12): no tab to fill.
        if !ui.core().devtools() || ui.core().devtools_dock() == kui_core::DevtoolsDock::Off {
            return;
        }
        let rev = crate::modules::log::revision();
        if rev != self.log_rev {
            use kui_core::channel::{Channel, Column};
            let (time, level, message) = crate::modules::log::columns();
            let cols = vec![
                ("time".to_string(), Column::strs(time)),
                ("level".to_string(), Column::strs(level)),
                ("message".to_string(), Column::strs(message)),
            ];
            self.log = match &self.log {
                Some(ch) => ch.publish(cols).ok(),
                None => Channel::table(cols).ok(),
            };
            self.log_rev = rev;
        }
        let rows = self.log.as_ref().map_or(Value::Null, |c| c.handle());
        // A tab asked for is chosen once the panel knows it — the runner's
        // own from the frame after its first declaration.
        if let Some(tab) = &self.devtools_tab
            && ui.core().set_devtools_tab(tab)
        {
            self.devtools_tab = None;
        }
        ui.devtools_tab_with("kui:log", "Log", |ui| {
            ui.with_keyed(
                "kui:log",
                NodeSpec::column()
                    .width(kui_core::Sizing::Grow(1.0))
                    .height(kui_core::Sizing::Grow(1.0)),
                |ui| {
                    ui.component(
                        "kit/log",
                        &Value::map([
                            ("rows", rows),
                            ("follow", Value::Bool(true)),
                            ("grow", Value::Bool(true)),
                            ("wrap", Value::Bool(true)),
                        ]),
                    );
                },
            );
        });
    }

    fn overlay(&mut self, ui: &mut Ui<'_>) {
        let errors = self.shared.errors.lock().unwrap();
        let fresh = errors.total.saturating_sub(self.dismissed);
        let text = match (&self.load_error, fresh) {
            (Some(e), _) => {
                format!("The app failed to load; the last code that loaded is running.\n\n{e}")
            }
            (None, 0) => return,
            (None, n) => {
                let last = errors.entries.last().cloned().unwrap_or_default();
                if n > 1 {
                    format!("{last}\n\n(and {} more, printed to the terminal)", n - 1)
                } else {
                    last
                }
            }
        };
        drop(errors);
        let theme = ui.theme();
        // Along the window's foot, over the app.
        let float =
            kui_core::FloatConfig::viewport().inside(kui_core::Align::Start, kui_core::Align::End);
        ui.with_keyed(
            "kui:errors",
            NodeSpec::column()
                .float(float)
                .width(kui_core::Sizing::Grow(1.0))
                .pad(14.0)
                .gap(8.0)
                .bg(Color::hex(0x2a0f0fee))
                .label("kui error"),
            |ui| {
                ui.text(
                    &text,
                    TextStyle::new(12.5).color(Color::hex(0xffd6d6ff)).mono(),
                );
                if self.load_error.is_none() {
                    ui.leaf(
                        NodeSpec::row()
                            .pad(6.0)
                            .bg(theme.surface)
                            .on_click(Value::map([("kui", Value::str("dismiss"))]))
                            .label("Dismiss"),
                    );
                }
            },
        );
    }
}

impl App for Runner {
    fn setup(&mut self, waker: kui_native::Waker) {
        let waker = Mutex::new(waker);
        self.shared
            .ops
            .set_wake(Box::new(move || waker.lock().unwrap().wake()));
    }

    // A request the app's own server queued, or a reply a task is waiting
    // on, is answered as the wake arrives rather than at the frame it asks
    // for, which waits for the display: a task requesting its own server
    // took two refreshes a round trip.
    fn on_wake(&mut self) {
        // A wake is the app's own work arriving: its state may move.
        kui_lua::root_moved(&self.lua);
        if let Err(e) = modules::drain(&self.lua) {
            self.shared.task_error(e.to_string());
        }
    }

    fn before_frame(&mut self, core: &mut kui_core::Core) {
        if self.watch.as_ref().is_some_and(Watch::take) {
            self.reload();
        }
        if self.watch.is_some() && self.rebuilt.insert(core.env.window.id) {
            core.invalidate_views();
        }
        match modules::drain(&self.lua) {
            Ok(true) => kui_lua::root_moved(&self.lua),
            Ok(false) => {}
            Err(e) => {
                kui_lua::root_moved(&self.lua);
                self.shared.task_error(e.to_string());
            }
        }
        if self.shared.ops.take_frame() {
            kui_lua::root_moved(&self.lua);
            if let Err(error) = self
                .lua
                .globals()
                .get::<mlua::Table>("kui")
                .and_then(|k| k.get::<mlua::Function>("__prepare_frame"))
                .and_then(|f| f.call::<()>(()))
            {
                self.shared.task_error(error.to_string());
            }
        }
        if core.env.window.id == WindowId::MAIN
            && let Some(shot) = &mut self.shot
        {
            shot.advance(core);
        }
        if self.shared.exit.lock().unwrap().is_some() && !self.closing {
            self.closing = true;
            core.push_window_command(WindowCommand::Close(WindowId::MAIN));
        }
    }

    fn view(&mut self, ui: &mut Ui<'_>) {
        ui.configure_root(NodeSpec::column().fill());
        crate::kit::seed(ui, self.kit);
        // Core resets frame requests at the beginning of every layout pass.
        if ui.core().env.window.id == WindowId::MAIN
            && let Some(at) = self.shot.as_ref().and_then(|s| s.request)
        {
            ui.request_frame_at(at);
        }
        self.default_menu(ui);
        self.devtools(ui);
        self.overlay(ui);
        self.app_root.place(ui);
    }

    /// The app's state as the frames see it (backlog C138): the script's
    /// revision, which the runner moves with every wake, every event and
    /// every drain that did something.
    fn view_state(&self) -> Option<u64> {
        if self.shot.is_some() {
            None
        } else {
            kui_lua::root_rev(&self.lua)
        }
    }

    fn on_event(&mut self, ev: UiEvent) {
        kui_lua::root_moved(&self.lua);
        match ev.payload.get_str("kui") {
            Some("dismiss") => self.dismissed = self.shared.errors.lock().unwrap().total,
            // The default menu's Toggle Developer Tools: on at the Log tab
            // when hidden, away when shown.
            Some("menu") if ev.data().and_then(|d| d.get_str("item")) == Some("kui:devtools") => {
                *self.shared.devtools.lock().unwrap() = Some((None, None));
                self.shared.ops.poke();
            }
            _ => {}
        }
        if ev.payload.get_str("kui") == Some("shot")
            && let Some(shot) = &self.shot
            && shot.awaiting_write
            && let kui_core::Event::Capture(result) = ev.read()
            && result.path == shot.path.to_string_lossy()
        {
            self.shot = None;
            match result.phase {
                kui_core::CapturePhase::Saved => {
                    eprintln!("kui: wrote {}", result.path);
                    self.shared.exit.lock().unwrap().get_or_insert(0);
                }
                kui_core::CapturePhase::Failed => {
                    eprintln!(
                        "kui: capturing to {}: {}",
                        result.path,
                        result.error.as_deref().unwrap_or("write failed")
                    );
                    *self.shared.exit.lock().unwrap() = Some(1);
                }
            }
        }
    }

    /// The app's `on_exit()` first — it may save, or stop what it started
    /// gently — then whatever it spawned that still runs, then its servers.
    fn teardown(&mut self) {
        self.watch.take();
        if let Some(shot) = self.shot.take() {
            self.shared.task_error(format!(
                "app closed before capture completed: {}",
                shot.path.display()
            ));
        }
        finish(&self.lua, &self.shared);
    }
}

pub fn finish(lua: &Lua, shared: &Shared) {
    if shared.ops.closed() {
        return;
    }
    if let Ok(f) = lua.globals().get::<mlua::Function>("on_exit")
        && let Err(e) = f.call::<()>(())
    {
        shared.task_error(format!("on_exit: {e}"));
    }
    modules::audio::close_all(lua);
    shared.shutdown();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lua_view_redraws_mid_save_and_receives_the_file_callback() {
        use std::sync::mpsc::channel;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("large"), b"old").unwrap();
        std::fs::write(
            dir.path().join("main.lua"),
            r#"
          calls = 0
          function save()
            job = kui.fs.start({op="write", path="large", progress=true,
                                data=string.rep("x", 16 * 1024 * 1024)},
              function(ok, result)
                assert(ok and result == true)
                calls = calls + 1
              end)
          end
          function view()
            label = "ready"
            if job then
              local done, total = job:progress()
              if calls == 1 then label = "saved"
              elseif job:pending() and done > 0 and done < total then label = "saving" end
            end
            return text(label)
          end
        "#,
        )
        .unwrap();
        let project = crate::project::find(dir.path()).unwrap();
        let shared = Shared::new(project.dir.clone(), None);
        let (ext, baseline, err) = load_app(&project, shared.clone(), false).unwrap();
        let lua = ext.lua().clone();
        let (mut host, mut extensions) = Runner::new(
            (ext, crate::kit::extension().unwrap()),
            shared.clone(),
            &project,
            baseline,
            None,
            err,
            None,
        )
        .unwrap();
        let mut core = kui_core::Core::new();
        let mut draw = |expected: &str| {
            host.before_frame(&mut core);
            core.build_settled(
                kui_core::Size::new(160., 80.),
                1.,
                Some(&mut extensions),
                |ui| host.view(ui),
            );
            assert_eq!(lua.globals().get::<String>("label").unwrap(), expected);
        };
        draw("ready");
        // Hold the first worker wake until the view shows partial progress,
        // independent of the speed of the filesystem or the test machine.
        let (started, wait) = channel();
        let (resume, pause) = channel();
        let pause = Mutex::new(Some(pause));
        let owner = std::thread::current().id();
        let timeout = Duration::from_secs(5);
        shared.ops.set_wake(Box::new(move || {
            if std::thread::current().id() != owner
                && let Some(ack) = pause.lock().unwrap().take()
            {
                started.send(()).unwrap();
                ack.recv_timeout(timeout).unwrap();
            }
        }));
        lua.load("save()").exec().unwrap();
        wait.recv_timeout(timeout).unwrap();
        draw("saving");
        assert_eq!(std::fs::read(dir.path().join("large")).unwrap(), b"old");
        resume.send(()).unwrap();
        assert!(shared.ops.wait_idle(timeout));
        draw("saved");
        assert_eq!(lua.globals().get::<u32>("calls").unwrap(), 1);
        assert_eq!(
            dir.path().join("large").metadata().unwrap().len(),
            16 * 1024 * 1024
        );
        host.teardown();
    }

    #[test]
    fn a_repeat_layout_cannot_consume_next_frame_work_or_advance_capture() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("main.lua"),
            r#"
          count=0
          function view()
            if not scheduled then
              scheduled=true
              kui.next_frame(function() count=count+1 end)
            end
            return text("ready")
          end
        "#,
        )
        .unwrap();
        let project = crate::project::find(dir.path()).unwrap();
        let shared = Shared::new(project.dir.clone(), None);
        let (ext, baseline, err) = load_app(&project, shared.clone(), false).unwrap();
        let lua = ext.lua().clone();
        let shot = Shot::new(dir.path().join("shot.png"), 0.0).fixed_time(Some(100.0));
        let (mut host, mut extensions) = Runner::new(
            (ext, crate::kit::extension().unwrap()),
            shared,
            &project,
            baseline,
            None,
            err,
            Some(shot),
        )
        .unwrap();
        let mut core = kui_core::Core::new();
        for i in 0..4 {
            host.before_frame(&mut core);
            for _ in 0..2 {
                core.build_settled(
                    kui_core::Size::new(160., 80.),
                    1.,
                    Some(&mut extensions),
                    |ui| host.view(ui),
                );
                assert_eq!(lua.globals().get::<i32>("count").unwrap(), i32::from(i > 0));
            }
            assert_eq!(core.now(), 0.1);
            assert_eq!(core.take_capture_commands().len(), usize::from(i == 3));
        }
        host.teardown();
    }
}
