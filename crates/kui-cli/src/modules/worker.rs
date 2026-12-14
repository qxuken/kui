//! `kui.worker(path)` (ADR 0064, decision 7): a module run in a Lua state
//! of its own on a thread of its own, with every module but the UI. The
//! app's `w:dispatch(msg)` reaches the worker's `on_message`; the worker's
//! `kui.dispatch(msg)` reaches the app. Messages cross as plain values; a
//! channel handle inside one crosses without its rows (ADR 0065).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use mlua::{Lua, Table};

use crate::ops::{Inbound, Ops};

use super::{Shared, fail, shared, try_fn};

/// What the app holds of a worker it started.
pub struct Handle {
    ops: Ops,
    stop: Arc<AtomicBool>,
    join: std::thread::JoinHandle<()>,
    activate: Option<std::sync::mpsc::Sender<()>>,
}

pub fn install(lua: &Lua, kui: &Table) -> mlua::Result<()> {
    kui.set(
        "__try_worker_start",
        try_fn(lua, |lua, (path, staged): (String, bool)| {
            let app = shared(lua);
            let file = app.path(&path);
            let file = if file.extension().is_none() && !file.exists() {
                file.with_extension("lua")
            } else {
                file
            };
            if !file.exists() {
                return Err(super::fail_as(
                    "not_found",
                    format!("kui.worker: no file {}", file.display()),
                ));
            }
            let id = app.ops.id();
            let dir = file
                .parent()
                .map(|d| d.to_path_buf())
                .unwrap_or_else(|| app.dir.clone());
            let inner = Shared::in_run(dir, Some((id, app.ops.clone())), app.run.clone());
            let stop = Arc::new(AtomicBool::new(false));
            // A candidate can send messages to the worker while loading.
            // Dropping its activation sender aborts before any user code.
            let (activate, gate) = if staged {
                let (tx, rx) = std::sync::mpsc::channel();
                (Some(tx), Some(rx))
            } else {
                (None, None)
            };
            let ops = inner.ops.clone();
            let stopped = stop.clone();
            let to_app = app.ops.clone();
            let join = std::thread::Builder::new()
                .name(format!(
                    "kui-worker-{}",
                    file.file_stem().unwrap_or_default().to_string_lossy()
                ))
                .spawn(move || {
                    if let Some(gate) = gate
                        && gate.recv().is_err()
                    {
                        return;
                    }
                    let result = run(&file, inner, &stop);
                    let error = if stop.load(Ordering::Relaxed) {
                        None
                    } else {
                        result.err()
                    };
                    to_app.send(Inbound::WorkerExit { id, error });
                })
                .map_err(|e| fail(format!("kui.worker: {e}")))?;
            app.workers.lock().unwrap().insert(
                id,
                Handle {
                    ops,
                    stop: stopped,
                    join,
                    activate,
                },
            );
            Ok(id)
        })?,
    )?;
    kui.set(
        "__worker_activate",
        lua.create_function(|lua, id: u64| {
            if let Some(tx) = shared(lua)
                .workers
                .lock()
                .unwrap()
                .get_mut(&id)
                .and_then(|w| w.activate.take())
            {
                let _ = tx.send(());
            }
            Ok(())
        })?,
    )?;
    kui.set(
        "__try_worker_send",
        try_fn(
            lua,
            |lua, (id, msg, defer): (u64, mlua::Value, Option<bool>)| {
                let msg = kui_lua::QueuedValue::from_lua(&msg)?;
                let ops = match shared(lua).workers.lock().unwrap().get(&id) {
                    Some(w) if !w.ops.closed() => w.ops.clone(),
                    _ => return Err(super::fail_as("closed", "the worker has stopped")),
                };
                if defer == Some(true) {
                    let mut pending = Some(msg);
                    return lua
                        .create_function_mut(move |_, ()| {
                            if let Some(msg) = pending.take() {
                                ops.send(Inbound::Message(msg));
                            }
                            Ok(())
                        })
                        .map(Some);
                }
                ops.send(Inbound::Message(msg));
                Ok(None)
            },
        )?,
    )?;
    kui.set(
        "__worker_stop",
        lua.create_function(|lua, id: u64| {
            if let Some(w) = shared(lua).workers.lock().unwrap().remove(&id) {
                w.ops.close();
                w.stop.store(true, Ordering::Relaxed);
                // The unactivated thread returns without a WorkerExit event.
                let unstarted = w.activate.is_some();
                drop(w.activate);
                let _ = w.join.join();
                return Ok(unstarted);
            }
            Ok(false)
        })?,
    )?;
    kui.set(
        "__to_app",
        lua.create_function(|lua, msg: mlua::Value| {
            let s = shared(lua);
            let Some((id, app)) = &s.worker else {
                return Err(fail("kui.__to_app outside a worker".into()));
            };
            app.send(Inbound::WorkerDispatch {
                from: *id,
                msg: kui_lua::QueuedValue::from_lua(&msg)?,
            });
            Ok(())
        })?,
    )?;
    Ok(())
}

/// The worker's life: its state built, its module run, then its inbox
/// drained until it is stopped, or has nothing left to do — no
/// `on_message` to wait for and no task waiting.
fn run(file: &std::path::Path, shared: Arc<Shared>, stop: &Arc<AtomicBool>) -> Result<(), String> {
    struct Descendants<'a>(&'a Shared);
    impl Drop for Descendants<'_> {
        fn drop(&mut self) {
            self.0.ops.close();
            self.0.timers.shutdown();
            stop_all(self.0);
            self.0.servers.lock().unwrap().clear();
            self.0.run.retire(&self.0.ops);
        }
    }
    let _descendants = Descendants(&shared);
    let lua = Lua::new();
    let stop_hook = stop.clone();
    lua.set_global_hook(
        mlua::HookTriggers {
            every_nth_instruction: Some(10000),
            ..Default::default()
        },
        move |_, _| {
            if stop_hook.load(Ordering::Relaxed) {
                Err(mlua::Error::runtime("worker stopped"))
            } else {
                Ok(mlua::VmState::Continue)
            }
        },
    )
    .map_err(|e| e.to_string())?;
    let setup = || -> mlua::Result<()> {
        kui_lua::install_data(&lua)?;
        crate::project::add_path(&lua, &shared.dir)?;
        super::install_loader(&lua)?;
        crate::teal::install(&lua)?;
        super::install(&lua, shared.clone())?;
        let source =
            std::fs::read_to_string(file).map_err(|e| fail(format!("{}: {e}", file.display())))?;
        let source = crate::teal::source_for(file, &source)?;
        lua.load(&source)
            .set_name(format!("@{}", file.display()))
            .exec()
    };
    setup().map_err(|e| e.to_string())?;
    lua.globals()
        .get::<Table>("kui")
        .and_then(|k| k.get::<mlua::Function>("__instrument"))
        .and_then(|f| f.call::<()>(()))
        .map_err(|e| e.to_string())?;
    let listens = lua
        .globals()
        .get::<mlua::Value>("on_message")
        .map(|v| !v.is_nil())
        .unwrap_or(false);
    let pending = |lua: &Lua| -> usize {
        lua.globals()
            .get::<Table>("kui")
            .and_then(|k| k.get::<mlua::Function>("pending"))
            .and_then(|f| f.call::<usize>(()))
            .unwrap_or(0)
    };
    loop {
        super::drain(&lua).map_err(|e| e.to_string())?;
        if stop.load(Ordering::Relaxed) || shared.exit.lock().unwrap().is_some() {
            return Ok(());
        }
        if !listens && pending(&lua) == 0 {
            return Ok(());
        }
        shared.ops.wait_for_work();
    }
}

/// Stop and join owned workers before a case's resources disappear.
pub fn stop_all(shared: &Shared) {
    let workers = shared
        .workers
        .lock()
        .unwrap()
        .drain()
        .map(|(_, w)| w)
        .collect::<Vec<_>>();
    for w in &workers {
        w.ops.close();
        w.stop.store(true, Ordering::Relaxed);
    }
    // Run shutdown cancels shared clients; a worker's normal exit must not
    // close clients still used by its app and siblings.
    if shared.run.closed.load(Ordering::Relaxed) {
        shared.run.shutdown_http();
    }
    for w in workers {
        drop(w.activate);
        let _ = w.join.join();
        if shared.run.testing && !w.ops.wait_idle(Duration::from_secs(5)) {
            shared.error("worker operations did not stop during teardown".into());
        }
    }
}
