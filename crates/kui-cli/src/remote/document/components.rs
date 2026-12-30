//! Worker-backed local controls. The viewer owns the grant and draft files.
use super::super::{address, link::Profile};
use super::{
    service::{Channel, Event, TlsTcp, Transport},
    surface::Source,
};
use mlua::{Lua, LuaSerdeExt, LuaString};
use std::{cell::RefCell, io::Write, path::PathBuf, rc::Rc};

#[derive(Default)]
struct Broker {
    prefetch: Option<super::shared::Prefetch>,
    session: Option<Box<dyn Channel>>,
    profile: Profile,
}
pub(super) fn install(
    lua: &Lua,
    source: &Source,
    digest: &str,
    runtime: &str,
    sync: bool,
) -> mlua::Result<()> {
    let g = lua.globals();
    let host = lua.create_table()?;
    let retained = runtime.ends_with("-reducer") && std::env::var_os("KUI_FOLIO_RETAIN").is_some();
    host.set("retained", retained)?;
    // Route viewer controls separately from action names chosen by the pack.
    let mut tag = [0u8; 16];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut tag)
        .map_err(|_| mlua::Error::runtime("control id unavailable"))?;
    host.set("control", format!("{:032x}", u128::from_le_bytes(tag)))?;
    let endpoint = std::env::var("KUI_DEMO_SERVICE")
        .ok()
        .filter(|_| sync)
        .map(|a| address(&a))
        .transpose()
        .map_err(mlua::Error::runtime)?;
    host.set("endpoint", endpoint.map(|a| a.to_string()))?;
    host.set(
        "user",
        std::env::var("KUI_DEMO_USER").unwrap_or_else(|_| "Local".into()),
    )?;
    let transport: Option<Box<dyn Transport>> = endpoint
        .map(|addr| -> mlua::Result<Box<dyn Transport>> {
            let file = std::env::var_os("KUI_DEMO_CA")
                .ok_or_else(|| mlua::Error::runtime("no service trust root"))?;
            Ok(Box::new(TlsTcp::new(addr, std::fs::read(file)?)?))
        })
        .transpose()?;
    let state = Rc::new(RefCell::new(Broker {
        prefetch: None,
        session: None,
        profile: Profile {
            latency: 350,
            jitter: 35,
            kbps: 256,
        },
    }));
    let b = state.clone();
    host.set(
        "connect",
        lua.create_function(move |lua, ()| {
            let wake = lua.app_data_ref::<kui_native::Waker>().map(|v| v.clone());
            let mut broker = b.borrow_mut();
            broker.session = transport.as_ref().map(|t| {
                let prefetch = broker
                    .prefetch
                    .get_or_insert_with(|| super::shared::Prefetch::start(super::shared::SERVICE))
                    .clone();
                t.open(wake, prefetch)
            });
            Ok(())
        })?,
    )?;
    let b = state.clone();
    host.set(
        "close",
        lua.create_function(move |_, allowed: bool| {
            if !allowed {
                b.borrow_mut().prefetch = None;
            }
            // Drop the real socket, scheduled inbound frames, and the old receiver.
            // An unfinished dial cannot publish a connection to a new grant.
            b.borrow_mut().session = None;
            Ok(())
        })?,
    )?;
    let b = state.clone();
    host.set(
        "profile",
        lua.create_function(move |_, advance: bool| {
            let mut b = b.borrow_mut();
            if advance {
                if b.profile.latency == 100 {
                    b.profile = Profile {
                        latency: 350,
                        jitter: 35,
                        kbps: 256,
                    }
                } else {
                    b.profile.adjust(3);
                }
            }
            let p = b.profile;
            Ok(if p.kbps == 0 {
                "Local".into()
            } else {
                format!("{} ± {} ms · {} kbps", p.latency, p.jitter, p.kbps)
            })
        })?,
    )?;
    let b = state.clone();
    host.set(
        "poll",
        lua.create_function(move |lua, ()| {
            let mut b = b.borrow_mut();
            let p = b.profile;
            Ok(match b.session.as_mut().map(|s| s.poll(p)) {
                Some(Event::Open) => ("open", None, None),
                Some(Event::Data(bytes)) => ("data", Some(lua.create_string(bytes)?), None),
                Some(Event::Closed) => ("closed", None, None),
                Some(Event::Idle(delay)) => ("idle", None, delay),
                None => ("idle", None, None),
            })
        })?,
    )?;
    host.set(
        "send",
        lua.create_function(move |_, bytes: LuaString| {
            let mut b = state.borrow_mut();
            let p = b.profile;
            let Some(l) = b.session.as_mut() else {
                return Ok(false);
            };
            Ok(l.send(&bytes.as_bytes(), p))
        })?,
    )?;
    if (!runtime.ends_with("-reducer") || source.wants_storage()?)
        && let Some(root) = std::env::var_os("KUI_DEMO_DRAFTS")
    {
        let path = PathBuf::from(root).join(digest);
        std::fs::create_dir_all(path.parent().unwrap())?;
        let mut journal = super::checkpoint::Journal::default();
        let delta = std::env::var("KUI_STORE_ENGINE").is_ok_and(|e| e.ends_with("-delta"));
        let mut store = super::shared::Store::open(&path)?;
        let initial = match &mut store {
            Some(db) => db
                .read()?
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound)),
            None => std::fs::read(&path),
        };
        match initial {
            Ok(data) if data.starts_with(b"KED3") => {
                journal = super::checkpoint::Journal::open(&data)?;
                host.set("initial", lua.create_string(journal.recovery())?)?;
            }
            Ok(data) => host.set("initial", lua.create_string(data)?)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        use std::sync::{
            Arc,
            atomic::{AtomicI64, Ordering},
            mpsc,
        };
        // Persist accepted snapshots off the input thread. Intermediate drafts
        // can be superseded, while a reported save always names an exact version.
        let finished = Arc::new(AtomicI64::new(0));
        let done = finished.clone();
        let writes = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let written = writes.clone();
        host.set(
            "written",
            lua.create_function(move |_, ()| Ok(writes.load(Ordering::Relaxed)))?,
        )?;
        // Take ownership before I/O. The latest pending edit supersedes its predecessor.
        type Save = (i64, Vec<u8>, Option<kui_native::Waker>);
        let latest = Arc::new(std::sync::Mutex::new(None::<Save>));
        let reader = latest.clone();
        let (tx, rx) = mpsc::sync_channel::<()>(1);
        std::thread::spawn(move || {
            while let Ok(()) = rx.recv() {
                let Some((id, data, wake)) = reader.lock().unwrap().take() else {
                    continue;
                };
                let mut save = || -> std::io::Result<usize> {
                    if let Some(db) = &mut store {
                        if delta {
                            return journal.append(&data, |index, bytes| db.segment(index, bytes));
                        }
                        return db.save(&data);
                    }
                    if retained {
                        return journal.write(&path, &data);
                    }
                    let mut f = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
                    f.write_all(&data)?;
                    f.persist(&path)?;
                    Ok(data.len())
                };
                let status = match save() {
                    Ok(n) => {
                        written.fetch_add(n as u64, Ordering::Relaxed);
                        id
                    }
                    Err(e) => {
                        eprintln!("kui draft: {e}");
                        -id
                    }
                };
                done.store(status, Ordering::Release);
                if let Some(w) = wake {
                    w.wake()
                }
            }
        });
        let mut serial = 0i64;
        host.set(
            "save",
            lua.create_function_mut(move |lua, bytes: LuaString| {
                serial += 1;
                let wake = lua.app_data_ref::<kui_native::Waker>().map(|w| w.clone());
                let data = bytes.as_bytes().to_vec();
                *latest.lock().unwrap() = Some((serial, data, wake));
                Ok(match tx.try_send(()) {
                    Err(mpsc::TrySendError::Disconnected(_)) => None,
                    _ => Some(serial),
                })
            })?,
        )?;
        host.set(
            "saved",
            lua.create_function(move |_, ()| Ok(finished.load(Ordering::Acquire)))?,
        )?;
    }
    let Source::Pack(_, bytes) = source else {
        return Err(mlua::Error::runtime("worker needs a pack"));
    };
    let label = if runtime.starts_with("lua") {
        "Lua"
    } else {
        "Wasm"
    };
    if runtime.ends_with("-reducer") {
        super::reducer::install(lua, &host, source, retained)?;
        host.set("runtime", format!("{label} · IR"))?;
    } else {
        let template: serde_json::Value =
            serde_json::from_slice(&source.member("controls.json", 32 << 10)?)
                .map_err(mlua::Error::external)?;
        host.set("template", lua.to_value(&template)?)?;
        host.set("runtime", label)?;
    }
    host.set("worker", super::worker::semantic(lua, bytes.clone())?)?;
    lua.load(include_str!("components.lua"))
        .set_name("@viewer/components")
        .call::<()>(host)?;
    g.set("component_guest", true)
}

// Exercise the same native control, change events, worker and private save
// path as the interactive app. Frame pacing is only in this headless driver.
pub(super) fn bench(path: &std::path::Path) -> Result<i32, String> {
    use kui_native::{App, NodeSpec, Ui, Value, testing::Drive};
    use std::{
        thread::sleep,
        time::{Duration, Instant},
    };
    struct Page;
    impl App for Page {
        fn view(&mut self, ui: &mut Ui<'_>) {
            ui.configure_root(NodeSpec::column().fill().pad(18.));
            ui.component(
                "guest/surface",
                &Value::map([
                    ("id", Value::str("Folio")),
                    ("standalone", true.into()),
                    ("fresh", true.into()),
                ]),
            );
        }
    }
    fn summary(mut a: Vec<f64>) -> [f64; 2] {
        a.sort_by(f64::total_cmp);
        if a.is_empty() {
            return [0.; 2];
        }
        [a[a.len() / 2], a[(a.len() * 95 - 1) / 100]]
    }
    let ext = super::surface::configured("Folio", path, false, true).map_err(|e| e.to_string())?;
    let probe: mlua::Function = ext
        .lua()
        .globals()
        .get("semantic_probe")
        .map_err(|e| e.to_string())?;
    let read = || {
        probe
            .call::<(String, u32, f64, u32, bool, String, bool)>(())
            .map_err(|e| e.to_string())
    };
    let traffic: mlua::Function = ext
        .lua()
        .globals()
        .get("traffic_probe")
        .map_err(|e| e.to_string())?;
    let sync_probe: mlua::Function = ext
        .lua()
        .globals()
        .get("sync_probe")
        .map_err(|e| e.to_string())?;
    let mut d = Drive::new(kui_core::Core::new(), 660., 730.);
    d.extension("guest", ext)?;
    let mut page = Page;
    let slow = std::env::var_os("KUI_BENCH_SLOW").is_some();
    let start = Instant::now();
    let settle = |d: &mut Drive, page: &mut Page| -> Result<(), String> {
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            d.advance(0.001);
            d.frame(page);
            let (_, seen, _, _, busy, _, saved) = read()?;
            if seen != 0 && !busy && (saved || std::env::var_os("KUI_DEMO_DRAFTS").is_none()) {
                return Ok(());
            }
            if Instant::now() > end {
                return Err(format!("guest not settled: {:?}", d.warnings()));
            }
            sleep(Duration::from_millis(1));
        }
    };
    settle(&mut d, &mut page)?;
    // Two headless native viewers, using the interactive broker and its
    // actual Lane delays. Time through acceptance of the worker response.
    if let Ok(role) = std::env::var("KUI_BENCH_SYNC") {
        let mut last = Instant::now();
        let mut wait =
            |d: &mut Drive, page: &mut Page, count, delay: Duration| -> Result<f64, String> {
                let begin = Instant::now();
                loop {
                    let now = Instant::now();
                    d.advance(now.duration_since(last).as_secs_f64());
                    last = now;
                    d.frame(page);
                    let (_, deliveries) = sync_probe
                        .call::<(u32, u32)>(())
                        .map_err(|e| e.to_string())?;
                    if deliveries >= count && begin.elapsed() >= delay {
                        return Ok(begin.elapsed().as_secs_f64() * 1000.);
                    }
                    if begin.elapsed() > Duration::from_secs(15) {
                        return Err(format!("waiting for delivery {count}, got {deliveries}"));
                    }
                    sleep(Duration::from_millis(4));
                }
            };
        let click = |d: &mut Drive, page: &mut Page, name: &str| -> Result<(), String> {
            let key = d.key_of(name).ok_or_else(|| format!("missing {name}"))?;
            d.click_key(page, key);
            Ok(())
        };
        click(&mut d, &mut page, "grant")?;
        let cold = wait(&mut d, &mut page, 1, Duration::ZERO)?;
        let edit = d.key_of("surface-editor").ok_or("missing edit")?;
        let initial = read()?.0;
        if role == "witness-reader" {
            let gate = PathBuf::from(std::env::var_os("KUI_BENCH_GATE").unwrap());
            click(&mut d, &mut page, "cut")?;
            wait(&mut d, &mut page, 1, Duration::from_millis(150))?;
            d.focus(&mut page, edit);
            d.text(&mut page, "?");
            wait(&mut d, &mut page, 1, Duration::from_millis(500))?;
            let local = read()?.0;
            if !local.contains('?') || local.contains('!') {
                return Err("bad offline draft".into());
            }
            std::fs::write(gate.join("draft"), &local).map_err(|e| e.to_string())?;
            let begin = Instant::now();
            while !gate.join("resume").exists() {
                wait(&mut d, &mut page, 1, Duration::from_millis(20))?;
                if begin.elapsed() > Duration::from_secs(30) {
                    return Err("Alice timed out".into());
                }
            }
            click(&mut d, &mut page, "cut")?;
            let elapsed = wait(&mut d, &mut page, 2, Duration::ZERO)?;
            wait(&mut d, &mut page, 2, Duration::from_millis(500))?;
            let (text, _, _, _, busy, detail, saved) = read()?;
            if busy
                || !saved
                || text != local
                || !detail.contains("Client saw")
                || d.core.edit_text(edit).as_ref() != Some(&local)
            {
                return Err(format!("expected saved, paused draft, got {detail}"));
            }
            println!(
                "{}",
                serde_json::json!({"app":"folio","cold_ms":cold,"blocked_ms":elapsed,"draft":true})
            );
            return Ok(0);
        }
        if role == "writer" {
            wait(&mut d, &mut page, 1, Duration::from_millis(600))?;
            d.focus(&mut page, edit);
            d.text(&mut page, "!");
        }
        let update = wait(&mut d, &mut page, 2, Duration::ZERO)?;
        let value = read()?.0;
        if value.len() != initial.len() + 1
            || !value.contains('!')
            || d.core.edit_text(edit).as_ref() != Some(&value)
        {
            return Err("sync failed to update native editor".into());
        }
        click(&mut d, &mut page, "cut")?;
        wait(&mut d, &mut page, 2, Duration::from_millis(150))?;
        click(&mut d, &mut page, "cut")?;
        let resume = wait(&mut d, &mut page, 3, Duration::ZERO)?;
        if read()?.0 != value
            || sync_probe
                .call::<(u32, u32)>(())
                .map_err(|e| e.to_string())?
                .0
                != 2
        {
            return Err("resume changed accepted revision".into());
        }
        let mut offline_ms = None;
        if std::env::var_os("KUI_BENCH_OFFLINE").is_some() {
            use kui_core::{EditKey, InputEvent, Mods};
            click(&mut d, &mut page, "cut")?;
            wait(&mut d, &mut page, 3, Duration::from_millis(200))?;
            d.focus(&mut page, edit);
            d.input(
                &mut page,
                InputEvent::Key(EditKey::SelectAll, Mods::default()),
            );
            let local = if role == "writer" {
                format!("α{value}")
            } else {
                format!("{value}界")
            };
            d.commit(&mut page, &local);
            wait(&mut d, &mut page, 3, Duration::from_millis(500))?;
            if read()?.0 != local || d.core.edit_text(edit).as_ref() != Some(&local) {
                return Err("offline input mismatch".into());
            }
            click(&mut d, &mut page, "cut")?;
            let begin = Instant::now();
            let expected = format!("α{value}界");
            let hold = std::env::var("KUI_BENCH_HOLD").ok();
            loop {
                wait(&mut d, &mut page, 4, Duration::from_millis(10))?;
                let (rev, _) = sync_probe
                    .call::<(u32, u32)>(())
                    .map_err(|e| e.to_string())?;
                if let Some(marker) = &hold {
                    let (text, _, _, _, busy, detail, saved) = read()?;
                    if !busy && saved && detail.contains(marker) {
                        if text != local || d.core.edit_text(edit).as_ref() != Some(&local) {
                            return Err("uncertain edit replaced the local draft".into());
                        }
                        offline_ms = Some(begin.elapsed().as_secs_f64() * 1000.);
                        // Include another debounce interval to catch accidental replay.
                        wait(&mut d, &mut page, 4, Duration::from_millis(500))?;
                        if read()?.0 != local {
                            return Err("draft changed while awaiting review".into());
                        }
                        break;
                    }
                } else if rev == 4
                    && read()?.0 == expected
                    && d.core.edit_text(edit).as_ref() == Some(&expected)
                {
                    offline_ms = Some(begin.elapsed().as_secs_f64() * 1000.);
                    break;
                }
                if begin.elapsed() > Duration::from_secs(25) {
                    return Err(format!("offline convergence timed out at {rev}"));
                }
            }
        }
        println!(
            "{}",
            serde_json::json!({"role":role,"cold_ms":cold,"update_ms":update,
            "resume_ms":resume,"offline_ms":offline_ms})
        );
        return Ok(0);
    }
    if let Ok(expected) = std::env::var("KUI_BENCH_RESTORE") {
        let key = d.key_of("surface-editor").ok_or("missing native edit")?;
        if d.core.edit_text(key).as_ref() != Some(&expected) || read()?.0 != expected {
            return Err("did not recover pending text".into());
        }
        println!("Recovered pending edit into native control");
        return Ok(0);
    }
    let startup = start.elapsed().as_secs_f64() * 1000.;
    if slow {
        let button = d.key_of("slow").ok_or("missing worker control")?;
        d.click_key(&mut page, button);
        d.frame(&mut page);
    }
    let key = d.key_of("surface-editor").ok_or("missing edit")?;
    d.focus(&mut page, key);
    let mut expected = "Folio draft with native input.\n".repeat(64);
    d.commit(&mut page, &expected);
    settle(&mut d, &mut page)?;
    let crash = std::env::var_os("KUI_BENCH_CRASH").is_some();
    let mut recovery_ms = None;
    if crash {
        let kill = d.key_of("arm").ok_or("missing crash button")?;
        d.click_key(&mut page, kill);
        d.frame(&mut page);
        d.focus(&mut page, key);
    }
    let mut last = read()?.1;
    let before = last;
    let (up0, down0, disk0, _) = traffic.call::<(usize, usize, usize, usize)>(()).unwrap();
    let mut input = Vec::new();
    let mut frames = Vec::new();
    let mut ipc = Vec::new();
    let begin = Instant::now();
    eprintln!("editor trace started");
    for i in 0..180 {
        let deadline = begin + Duration::from_secs_f64(i as f64 / 60.);
        sleep(deadline.saturating_duration_since(Instant::now()));
        d.advance(1. / 60.);
        let chunk = ["a", "b", " ", "é", "c", "d", "界", " "][(i / 2) % 8];
        let at = Instant::now();
        if i % 2 == 0 {
            d.text(&mut page, chunk);
        }
        let paint = Instant::now();
        d.frame(&mut page);
        let end = Instant::now();
        frames.push((end - paint).as_secs_f64() * 1000.);
        if i % 2 == 0 {
            input.push((end - at).as_secs_f64() * 1000.);
            expected.push_str(chunk);
        }
        if d.core.edit_text(key).as_deref() != Some(expected.as_str()) {
            return Err(format!("native buffer mismatch at {i}"));
        }
        let (text, n, ms, _, _, _, _) = read()?;
        if text != expected {
            return Err(format!("viewer binding mismatch at {i}"));
        }
        if n > last {
            if crash && recovery_ms.is_none() {
                recovery_ms = Some(end.duration_since(begin).as_secs_f64() * 1000.);
            }
            ipc.push(ms);
            last = n;
        }
    }
    settle(&mut d, &mut page)?;
    let (text, n, ms, stale, _, detail, _) = read()?;
    if n > last {
        ipc.push(ms);
    }
    if text != expected
        || !detail.starts_with(&format!("{} words ", expected.split_whitespace().count()))
    {
        return Err(format!("worker mismatch {detail}"));
    }
    let (up, down, disk, restarts) = traffic.call::<(usize, usize, usize, usize)>(()).unwrap();
    println!(
        "{}",
        serde_json::json!({"recovery_ms":recovery_ms,"written":disk-disk0,"restarts":restarts,"up":up-up0,"down":down-down0,"slow":slow,"startup":startup,"input":summary(input),"frame":summary(frames),"ipc":summary(ipc),"edits":90,"accepted":n-before,"discarded":stale,"bytes":text.len(),"detail":detail})
    );
    Ok(0)
}
