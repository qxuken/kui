//! Prototype. Can the viewer keep drawing when a guest stops answering?
//! One outstanding frame, no blocking pipe calls or child waits on the UI.
use super::super::{invalid, packet, read_packet};
use super::surface::{self, Source};
use mlua::{Function, Lua, LuaString, UserData, UserDataMethods};
use std::{
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
    rc::Rc,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

const FRAME: usize = 2 << 20;
const TICK: usize = 4096;
pub(super) const SEMANTIC: usize = 512 << 10;
const PACK: usize = 8 << 20;
enum Watch {
    Running,
    Idle,
    Stop,
}

struct Worker {
    limit: usize,
    tx: mpsc::SyncSender<(Instant, Vec<u8>, bool, bool)>,
    rx: mpsc::Receiver<(Vec<u8>, f64)>,
    watch: mpsc::Sender<Watch>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.watch.send(Watch::Stop);
    }
}
impl Worker {
    fn launch(
        pack: Arc<[u8]>,
        wake: Option<kui_native::Waker>,
        limit: usize,
        reply_limit: usize,
        config: Option<std::ffi::OsString>,
    ) -> Self {
        let (tx, inputs) = mpsc::sync_channel::<(Instant, Vec<u8>, bool, bool)>(1);
        let (outputs, rx) = mpsc::sync_channel(1);
        let (watch, events) = mpsc::channel();
        let timer = watch.clone();
        thread::spawn(move || {
            let run = || -> io::Result<()> {
                let mut command = Command::new(std::env::current_exe()?);
                command.arg("__surface-worker").env_clear();
                if let Some(path) = config {
                    command.env("KUI_DOCUMENT_CONFIG", path);
                }
                let mut child = command
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()?;
                let mut input = child.stdin.take().unwrap();
                let mut output = child.stdout.take().unwrap();
                eprintln!("kui worker: started pid {}", child.id());
                thread::spawn(move || {
                    let pump = || -> io::Result<()> {
                        input.write_all(&packet(&pack, PACK)?)?;
                        for (start, bytes, early, slow) in inputs {
                            if slow {
                                thread::sleep(Duration::from_millis(120));
                            }
                            timer.send(Watch::Running).map_err(invalid)?;
                            input.write_all(&packet(&bytes, limit)?)?;
                            let reply = read_packet(&mut output, reply_limit)?;
                            if limit == SEMANTIC && reply == super::reducer::retained::FAULT {
                                eprintln!("kui worker: injecting crash before edit reply");
                                timer.send(Watch::Stop).map_err(invalid)?;
                                // Keep the pipe open until the supervisor has killed the child.
                                let _ = read_packet(&mut output, FRAME);
                                break;
                            }
                            timer.send(Watch::Idle).map_err(invalid)?;
                            outputs
                                .try_send((reply, start.elapsed().as_secs_f64() * 1000.))
                                .map_err(invalid)?;
                            if early && let Some(w) = &wake {
                                w.wake();
                            }
                        }
                        Ok(())
                    };
                    if let Err(e) = pump() {
                        eprintln!("kui worker: pipe closed ({e})");
                    }
                    let _ = timer.send(Watch::Stop);
                    drop(outputs);
                    if let Some(w) = wake {
                        w.wake();
                    }
                });
                let mut active = false;
                loop {
                    let event = if active {
                        match events.recv_timeout(Duration::from_millis(500)) {
                            Ok(v) => v,
                            Err(_) => {
                                eprintln!("kui worker: 500 ms frame deadline exceeded");
                                break;
                            }
                        }
                    } else {
                        events.recv().unwrap_or(Watch::Stop)
                    };
                    match event {
                        Watch::Stop => break,
                        Watch::Running => active = true,
                        Watch::Idle => active = false,
                    }
                }
                let _ = child.kill();
                let status = child.wait()?;
                eprintln!("kui worker: reaped pid {} ({status})", child.id());
                Ok(())
            };
            if let Err(e) = run() {
                eprintln!("kui worker: {e}");
            }
        });
        Self {
            tx,
            rx,
            watch,
            limit,
        }
    }
}

impl UserData for Worker {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method(
            "send",
            |_, s, (bytes, early, slow): (LuaString, Option<bool>, Option<bool>)| {
                if bytes.as_bytes().len() > s.limit {
                    return Err(mlua::Error::runtime("oversized guest tick"));
                }
                s.tx.try_send((
                    Instant::now(),
                    bytes.as_bytes().to_vec(),
                    early.unwrap_or(false),
                    slow.unwrap_or(false),
                ))
                .map_err(mlua::Error::external)
            },
        );
        methods.add_method("poll", |lua, s, ()| match s.rx.try_recv() {
            Ok((bytes, ms)) => Ok((Some(lua.create_string(bytes)?), ms)),
            Err(mpsc::TryRecvError::Empty) => Ok((None, 0.0)),
            Err(mpsc::TryRecvError::Disconnected) => Err(mlua::Error::runtime("guest stopped")),
        });
        methods.add_method("stop", |_, s, ()| {
            let _ = s.watch.send(Watch::Stop);
            Ok(())
        });
    }
}

pub(super) fn install(lua: &Lua, pack: Arc<[u8]>) -> mlua::Result<()> {
    lua.globals().set(
        "launch_worker",
        lua.create_function(move |lua, ()| {
            Ok(Worker::launch(
                pack.clone(),
                lua.app_data_ref::<kui_native::Waker>().map(|v| v.clone()),
                TICK,
                FRAME,
                None,
            ))
        })?,
    )?;
    lua.load(include_str!("worker-client.lua"))
        .set_name("@surface/client")
        .exec()
}

pub(super) fn semantic(lua: &Lua, pack: Arc<[u8]>) -> mlua::Result<Function> {
    lua.create_function(move |lua, ()| {
        Ok(Worker::launch(
            pack.clone(),
            lua.app_data_ref::<kui_native::Waker>().map(|w| w.clone()),
            SEMANTIC,
            FRAME,
            None,
        ))
    })
}

// The child receives the exact inspected bytes. Only document workers may be granted a private settings file.
pub(crate) fn child() -> mlua::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let pack = Source::pack(read_packet(&mut input, PACK)?)?;
    let (_, runtime) = pack.identity()?;
    if runtime == "lua-document" {
        return super::host::local::run(pack, input, output);
    }
    let mut reducer = if runtime.ends_with("-reducer") {
        Some(super::reducer::Adapter::new(&pack)?)
    } else {
        None
    };
    if runtime.starts_with("wasm") {
        #[cfg(feature = "surface-wasm")]
        return super::wasm::run(
            pack,
            input,
            output,
            runtime == "wasm-components" || reducer.is_some(),
            reducer,
        )
        .map_err(|e| mlua::Error::runtime(e.to_string()));
        #[cfg(not(feature = "surface-wasm"))]
        return Err(mlua::Error::runtime("Wasm support disabled"));
    }

    let lua = Lua::new();
    lua.set_memory_limit(24 << 20)?;
    let (tick, limit): (Function, usize) = if runtime == "lua-components" || reducer.is_some() {
        // No host modules, filesystem, network, require or debug library.
        let env = lua.create_table()?;
        for k in [
            "assert", "error", "ipairs", "pairs", "tostring", "tonumber", "math", "table",
            "string", "utf8",
        ] {
            env.set(k, lua.globals().get::<mlua::Value>(k)?)?;
        }
        (
            lua.load(pack.member("main.lua", 256 << 10)?)
                .set_environment(env)
                .set_mode(mlua::chunk::ChunkMode::Text)
                .set_name("@pack/main.lua")
                .eval()?,
            SEMANTIC,
        )
    } else {
        surface::runtime(&lua, Rc::new(pack))?;
        (
            lua.load(include_str!("worker-guest.lua"))
                .set_name("@surface/guest")
                .eval()?,
            TICK,
        )
    };
    while let Ok(bytes) = read_packet(&mut input, limit) {
        let input = if let Some(r) = &mut reducer {
            r.input(&bytes)?
        } else {
            bytes
        };
        let reply: LuaString = tick.call(lua.create_string(input)?)?;
        if let Some(r) = &mut reducer {
            output.write_all(&packet(&r.output(&reply.as_bytes())?, FRAME)?)?;
        } else {
            output.write_all(&packet(&reply.as_bytes(), FRAME)?)?;
        }
        output.flush()?;
    }
    Ok(())
}

pub(super) fn input_hook(lua: &Lua) -> Option<Function> {
    lua.globals().get::<Function>("new_worker").ok()?;
    lua.globals().get("surface_input").ok()
}

pub(super) fn dispatch(hook: Option<&Function>, core: &mut kui_core::Core) {
    if let Some(f) = hook
        && let Some(key) = core.key_of("guest-canvas")
    {
        let p = core.pointer_in(key).unwrap_or_default();
        if let Err(e) = f.call::<()>((core.now(), p.x, p.y, p.w, p.h)) {
            eprintln!("kui surface: {e}");
        }
    }
}

// Pace actual pointer input and record when the matching guest result has
// been built by the viewer. Drive uses the native layout path without a GPU.
pub(crate) fn bench(path: &Path) -> Result<i32, String> {
    use kui_native::{App, Core, NodeSpec, Ui, Value, testing::Drive};
    use std::cell::Cell;
    struct Page(Option<Function>);
    impl App for Page {
        fn after_input(&mut self, core: &mut kui_core::Core) {
            dispatch(self.0.as_ref(), core);
        }
        fn view(&mut self, ui: &mut Ui<'_>) {
            ui.configure_root(NodeSpec::column().fill().pad(30.));
            ui.leaf_keyed("header", NodeSpec::row().height(80.));
            ui.component(
                "guest/surface",
                &Value::map([("id", Value::str("Solar-Shift")), ("online", true.into())]),
            );
        }
    }
    fn summary(mut x: Vec<f64>) -> String {
        x.sort_by(f64::total_cmp);
        if x.is_empty() {
            return "-".into();
        }
        format!("{:.3}/{:.3}", x[x.len() / 2], x[(x.len() * 95 - 1) / 100])
    }
    let (_, runtime) = Source::open(path)
        .map_err(|e| e.to_string())?
        .identity()
        .map_err(|e| e.to_string())?;
    if runtime.ends_with("-components") || runtime.ends_with("-reducer") {
        return super::components::bench(path);
    }
    for (hz, mode) in [
        (120, "polled"),
        (120, "early"),
        (120, "inline"),
        (60, "inline"),
        (60, "early"),
        (60, "polled"),
    ] {
        let isolated = mode != "inline";
        if std::env::var_os("KUI_BENCH_EARLY_ONLY").is_some() && mode != "early" {
            continue;
        }
        if runtime == "wasm32" && !isolated {
            continue;
        }
        let ext =
            surface::configured("Solar-Shift", path, false, isolated).map_err(|e| e.to_string())?;
        let lua = ext.lua().clone();
        let sample = Rc::new(Cell::new(None));
        let latest = sample.clone();
        let report = lua
            .create_function(move |_, v: (usize, f64, usize)| {
                latest.set(Some(v));
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        let globals = lua.globals();
        globals
            .set("surface_sample", report)
            .map_err(|e| e.to_string())?;
        globals.set("surface_seq", 0).map_err(|e| e.to_string())?;
        let mut d = Drive::new(Core::new(), 1060., 730.);
        d.extension("guest", ext)?;
        let mut page = Page(if mode == "early" {
            input_hook(&lua)
        } else {
            None
        });
        d.frame(&mut page);
        let key = d
            .key_named("Play Solar Shift")
            .ok_or("expected shop surface")?;
        d.click_key(&mut page, key);
        d.frame(&mut page);
        let key = d
            .key_named("Play without saves")
            .or_else(|| d.key_named("Start game"))
            .ok_or("missing guest prompt")?;
        d.click_key(&mut page, key);
        d.frame(&mut page);
        let label = if isolated { "guest-canvas" } else { "flight" };
        let until = Instant::now() + Duration::from_secs(2);
        while d.key_of(label).is_none() {
            if Instant::now() > until {
                return Err(format!("no canvas {:?}", d.warnings()));
            }
            thread::sleep(Duration::from_millis(2));
            d.frame(&mut page);
        }
        let key = d.key_of(label).unwrap();
        let rect = d.rect_of(key).ok_or("no play area")?;
        d.click_key(&mut page, key);
        d.frame(&mut page);
        let mut inputs = vec![Instant::now()];
        let mut age = vec![];
        let mut cost = vec![];
        let mut ipc = vec![];
        let mut bytes = vec![];
        let clock = Instant::now();
        let mut same = 0;
        let mut leads = vec![];
        let lead = std::env::var("KUI_BENCH_LEAD_MS")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(2.)
            .clamp(0., 7.)
            / 1000.;
        let warmup = hz / 2;
        let samples = 3 * hz;
        for i in 1..=warmup + samples {
            let dt = 1. / hz as f64;
            let deadline = clock + Duration::from_secs_f64(dt * i as f64);
            thread::sleep(
                (deadline - Duration::from_secs_f64(lead))
                    .saturating_duration_since(Instant::now()),
            );
            d.advance(dt - lead);
            globals.set("surface_seq", i).map_err(|e| e.to_string())?;
            let y = rect.y + rect.h * (0.32 + 0.09 * (i as f32 * dt as f32 * 8.).sin());
            sample.set(None);
            let begin = Instant::now();
            inputs.push(begin);
            d.move_to(&mut page, rect.x + rect.w * 0.5, y);
            let input = begin.elapsed();
            // Only the synthetic harness paces its two independent events.
            thread::sleep(Duration::from_secs_f64(lead).saturating_sub(input));
            d.advance(lead);
            let paint = Instant::now();
            d.frame(&mut page);
            let end = Instant::now();
            if i > warmup {
                leads.push((paint - begin).as_secs_f64() * 1000.);
                cost.push((input + (end - paint)).as_secs_f64() * 1000.);
                if let Some((index, ms, len)) = sample.get() {
                    same += usize::from(index == i);
                    age.push((end - inputs[index]).as_secs_f64() * 1000.);
                    if isolated {
                        ipc.push(ms);
                        bytes.push(len as f64);
                    }
                }
            }
        }
        if !d
            .texts_under("surface-frame")
            .iter()
            .any(|line| line == "CLICK TO PAUSE")
        {
            return Err(format!(
                "expected an active flight, got {:?}",
                d.texts_under("surface-frame")
            ));
        }
        println!(
            "{} {hz} Hz, same paint {same}/{samples}, results {}/{samples}, median/p95 ms, UI {}, input-to-output {}, round trip {}, response B {}, lead ms {}",
            mode,
            age.len(),
            summary(cost),
            summary(age),
            summary(ipc),
            summary(bytes),
            summary(leads)
        );
        let key = d.key_named("Stop").ok_or("missing stop")?;
        d.click_key(&mut page, key);
        d.frame(&mut page);
        let warnings = d.warnings();
        if !warnings.is_empty() {
            return Err(format!("{warnings:?}"));
        }
    }
    Ok(0)
}

// A viewer-owned surface with no DOC1 client, server, or reconnect loop.
pub(crate) fn standalone(path: &Path) -> Result<i32, String> {
    use kui_native::{App, NodeSpec, Ui, Value};
    struct Local {
        id: String,
        vm: Lua,
        hook: Option<Function>,
    }
    impl App for Local {
        fn setup(&mut self, w: kui_native::Waker) {
            self.vm.set_app_data(w);
        }
        fn after_input(&mut self, core: &mut kui_core::Core) {
            dispatch(self.hook.as_ref(), core);
        }
        fn view(&mut self, ui: &mut Ui<'_>) {
            ui.configure_root(
                NodeSpec::column()
                    .fill()
                    .pad(18.)
                    .bg(kui_core::Color::hex(0x100e24ff)),
            );
            ui.component(
                "guest/surface",
                &Value::map([
                    ("id", Value::str(&self.id)),
                    ("standalone", true.into()),
                    ("fresh", true.into()),
                ]),
            );
        }
    }
    let source = Source::open(path).map_err(|e| e.to_string())?;
    let (id, runtime) = source.identity().map_err(|e| e.to_string())?;
    if runtime == "lua-document" {
        return super::viewer::standalone(source);
    }
    let ext = surface::configured(&id, path, true, true).map_err(|e| e.to_string())?;
    let semantic = ext
        .lua()
        .globals()
        .get::<bool>("component_guest")
        .unwrap_or(false);
    let vm = ext.lua().clone();
    let hook = input_hook(&vm);
    let mut extensions = kui_core::Extensions::new();
    extensions.push_as("guest", Box::new(ext))?;
    kui_native::app(&format!("Kui  /  {id}  /  Local"))
        .size(if semantic { 660. } else { 1060. }, 730.)
        .with_extensions(extensions)
        .run(Local { id, vm, hook })
        .map_err(|e| e.to_string())?;
    Ok(0)
}

// Follow and Invoke each consume one credit. The response itself returns it,
// so a synchronous pipe needs neither Applied messages nor a socket heartbeat.
type Decode = Box<dyn FnMut(&[u8]) -> io::Result<super::resources::Frame>>;
pub(super) struct Document {
    worker: Worker,
    queued: std::collections::VecDeque<Vec<u8>>,
    busy: bool,
    decode: Decode,
}
impl Document {
    pub fn launch(pack: Arc<[u8]>, wake: Option<kui_native::Waker>) -> Self {
        Self {
            worker: Worker::launch(
                pack,
                wake,
                super::MAX_INPUT,
                super::PACKED_LIMIT,
                std::env::var_os("KUI_DOCUMENT_CONFIG"),
            ),
            queued: Default::default(),
            busy: false,
            decode: Box::new(super::resources::decoder(None)),
        }
    }
    pub fn busy(&self) -> bool {
        self.busy
    }
    fn pump(&mut self) -> io::Result<()> {
        if !self.busy
            && let Some(bytes) = self.queued.pop_front()
        {
            self.worker
                .tx
                .try_send((Instant::now(), bytes, true, false))
                .map_err(invalid)?;
            self.busy = true;
        }
        Ok(())
    }
    pub fn send(&mut self, r: super::Request) -> io::Result<()> {
        if matches!(r, super::Request::Applied(_)) {
            return Ok(());
        }
        let bytes = super::packed(&r)?;
        if bytes.len() > super::MAX_INPUT || self.queued.len() >= 64 {
            return Err(invalid("worker request budget exceeded"));
        }
        self.queued.push_back(bytes);
        self.pump()
    }
    pub fn poll(&mut self) -> io::Result<Option<(usize, super::resources::Frame)>> {
        match self.worker.rx.try_recv() {
            Ok((bytes, _)) => {
                let frame = (self.decode)(&bytes)?;
                self.busy = false;
                self.pump()?;
                Ok(Some((bytes.len() + 4, frame)))
            }
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(invalid("document worker stopped")),
        }
    }
}
