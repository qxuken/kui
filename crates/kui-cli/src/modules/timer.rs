//! `kui.sleep`'s clock: one thread holding every deadline in order, which
//! answers each sleep's operation when its time comes — so a hundred timers
//! are one thread, not a hundred. `kui.timer.after` and `every` are Lua over
//! `kui.sleep` (lua/runtime.lua).

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use kui_core::Value;
use mlua::{Lua, Table};

use crate::ops::Ops;

use super::shared;

enum Command {
    Schedule(Instant, u64),
    Cancel(u64),
}

struct Clock {
    send: mpsc::Sender<Command>,
    thread: std::thread::JoinHandle<()>,
}

/// Owned by one Lua state, including a short-lived worker.
pub struct Timers {
    ops: Ops,
    clock: Mutex<Option<Clock>>,
}

impl Timers {
    pub fn new(ops: Ops) -> Self {
        Self {
            ops,
            clock: Mutex::default(),
        }
    }

    fn after(&self, id: u64, ms: f64) -> mlua::Result<()> {
        let at = Duration::try_from_secs_f64(ms / 1000.0)
            .ok()
            .and_then(|delay| Instant::now().checked_add(delay))
            .ok_or_else(|| mlua::Error::runtime("sleep deadline out of range"))?;
        let mut clock = self.clock.lock().unwrap();
        if clock.is_none() {
            let (send, recv) = mpsc::channel();
            let ops = self.ops.clone();
            let thread = std::thread::Builder::new()
                .name("kui-timers".into())
                .spawn(move || run(recv, ops))?;
            *clock = Some(Clock { send, thread });
        }
        clock
            .as_ref()
            .unwrap()
            .send
            .send(Command::Schedule(at, id))
            .map_err(|_| mlua::Error::runtime("timer thread stopped"))
    }

    fn cancel(&self, id: u64) {
        if let Some(clock) = self.clock.lock().unwrap().as_ref() {
            let _ = clock.send.send(Command::Cancel(id));
        }
    }

    pub fn shutdown(&self) {
        if let Some(Clock { send, thread }) = self.clock.lock().unwrap().take() {
            drop(send);
            let _ = thread.join();
        }
    }
}

impl Drop for Timers {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run(recv: mpsc::Receiver<Command>, ops: Ops) {
    // The id index allows cancellation without scanning all other timers.
    let mut deadlines = BTreeSet::<(Instant, u64)>::new();
    let mut by_id = HashMap::new();
    loop {
        let cmd = match deadlines.first() {
            Some(d) => {
                let wait = d.0.saturating_duration_since(Instant::now());
                if wait.is_zero() {
                    let (_, id) = deadlines.pop_first().unwrap();
                    by_id.remove(&id);
                    ops.answer(id, Ok(Value::Null));
                    continue;
                }
                match recv.recv_timeout(wait) {
                    Ok(cmd) => cmd,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => break,
                }
            }
            None => match recv.recv() {
                Ok(cmd) => cmd,
                Err(_) => break,
            },
        };
        match cmd {
            Command::Schedule(at, id) => {
                deadlines.insert((at, id));
                by_id.insert(id, at);
            }
            Command::Cancel(id) => {
                if let Some(at) = by_id.remove(&id) {
                    deadlines.remove(&(at, id));
                }
            }
        }
    }
}

pub fn install(lua: &Lua, kui: &Table) -> mlua::Result<()> {
    kui.set(
        "__cancel_sleep",
        lua.create_function(|lua, id: u64| {
            let s = shared(lua);
            if s.run.clock.virtual_time().is_some() {
                s.run.clock.cancel(&s.ops, id);
            } else {
                s.timers.cancel(id);
            }
            Ok(())
        })?,
    )?;
    kui.set(
        "__sleep",
        lua.create_function(|lua, ms: f64| {
            let s = shared(lua);
            let id = s.ops.id();
            if !ms.is_finite() || ms < 0.0 {
                return Err(mlua::Error::runtime(
                    "sleep needs finite nonnegative milliseconds",
                ));
            }
            if s.run.clock.virtual_time().is_some() {
                s.run.clock.schedule(&s.ops, id, ms, Ok(Value::Null));
            } else {
                s.timers.after(id, ms)?;
            }
            Ok(id)
        })?,
    )?;
    Ok(())
}
