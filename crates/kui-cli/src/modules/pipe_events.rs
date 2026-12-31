//! Private GUI pipes experiment. Darwin fans out a content-free signal.
//! The publisher has already replaced the file before it signals. Readers
//! subscribe before their initial read, then rearm before each notified read.
use std::ffi::{CString, c_char, c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueGlobalPriority, GlobalQueueIdentifier};
use kui_core::Value;
use mlua::{Lua, Table, UserData, UserDataMethods};
use ring::digest;

use crate::ops::{Inbound, Ops};

// macOS notify.h, linked by libSystem. The queue and block are retained
// by libnotify for the lifetime of the returned registration.
unsafe extern "C" {
    fn notify_register_dispatch(
        name: *const c_char,
        token: *mut c_int,
        queue: *const c_void,
        handler: *mut c_void,
    ) -> u32;
    fn notify_post(name: *const c_char) -> u32;
    fn notify_cancel(token: c_int) -> u32;
}

fn channel(path: &str) -> mlua::Result<CString> {
    if !std::path::Path::new(path).is_absolute() {
        return Err(mlua::Error::runtime("expected absolute pipe path"));
    }
    // Bounded names, no path text in the OS namespace. This is routing, not
    // authentication. All participants use the same spelling of the path.
    let hash = digest::digest(&digest::SHA256, path.as_bytes());
    let mut name = String::from("dev.kui.gui-pipes.");
    for byte in hash.as_ref() {
        use std::fmt::Write;
        write!(name, "{byte:02x}").unwrap();
    }
    Ok(CString::new(name).unwrap())
}

static NEXT_ID: AtomicI64 = AtomicI64::new(1);

struct Gate {
    id: i64,
    ops: Ops,
    queued: AtomicBool,
}

impl Gate {
    fn rearm(&self, id: i64) -> bool {
        self.id == id && self.queued.swap(false, Ordering::AcqRel)
    }

    fn changed(&self) {
        if !self.queued.swap(true, Ordering::AcqRel) {
            self.ops.send(Inbound::Dispatch(Value::map([
                ("kind", Value::Str("pipe_changed".into())),
                ("registration", Value::Int(self.id)),
            ])));
        }
    }
}

struct Subscription {
    token: c_int,
    gate: Arc<Gate>,
}

impl Subscription {
    fn register(name: &CString, ops: Ops) -> mlua::Result<Self> {
        let gate = Arc::new(Gate {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            ops,
            queued: AtomicBool::new(false),
        });
        let weak = Arc::downgrade(&gate);
        let handler = RcBlock::new(move |_: c_int| {
            // This runs off the Lua thread. A callback already submitted at
            // teardown can only ring its own inbox, never touch a Lua state.
            if let Some(gate) = weak.upgrade() {
                gate.changed();
            }
        });
        let queue = DispatchQueue::global_queue(GlobalQueueIdentifier::Priority(
            DispatchQueueGlobalPriority::Default,
        ));
        let mut token = -1;
        // SAFETY: name, output storage, the system queue and the heap
        // block (void (^)(int)) are live for the duration of registration.
        let status = unsafe {
            notify_register_dispatch(
                name.as_ptr(),
                &mut token,
                std::ptr::from_ref(&*queue).cast(),
                RcBlock::as_ptr(&handler).cast(),
            )
        };
        if status != 0 {
            return Err(mlua::Error::runtime(format!(
                "notify_register_dispatch: {status}"
            )));
        }
        Ok(Self { token, gate })
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        // SAFETY: each successful registration owns exactly one token.
        unsafe {
            notify_cancel(self.token);
        }
    }
}

impl UserData for Subscription {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("rearm", |_, this, id: i64| Ok(this.gate.rearm(id)));
    }
}

pub fn install(lua: &Lua, kui: &Table) -> mlua::Result<()> {
    kui.set(
        "__pipe_watch",
        lua.create_function(|lua, path: String| {
            Subscription::register(&channel(&path)?, super::shared(lua).ops.clone())
        })?,
    )?;
    kui.set(
        "__pipe_post",
        lua.create_function(|_, path: String| {
            let name = channel(&path)?;
            // SAFETY: notify_post borrows the NUL-terminated name for this call.
            let status = unsafe { notify_post(name.as_ptr()) };
            if status != 0 {
                return Err(mlua::Error::runtime(format!("notify_post: {status}")));
            }
            Ok(())
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn coalesces_until_own_wake_is_consumed() {
        let gate = Gate {
            id: 9,
            ops: Ops::default(),
            queued: AtomicBool::new(false),
        };
        for _ in 0..10_000 {
            gate.changed();
        }
        assert!(!gate.rearm(8));
        gate.changed();
        assert_eq!(gate.ops.take().1.len(), 1);
        assert!(gate.rearm(9));
        assert!(!gate.rearm(9));
        gate.changed();
        assert_eq!(gate.ops.take().1.len(), 1);
    }

    #[test]
    fn shared_fanout_is_scoped_and_survives_cancel() {
        assert!(channel("relative").is_err());
        let path = format!("/kui-notify-test/{}", std::process::id());
        let name = channel(&path).unwrap();
        let other = channel(&format!("{path}.other")).unwrap();
        let listen = |key| Subscription::register(key, Ops::default()).unwrap();
        let a = listen(&name);
        let b = listen(&name);
        let c = listen(&other);
        let post = || {
            // SAFETY: the name outlives this synchronous call.
            assert_eq!(unsafe { notify_post(name.as_ptr()) }, 0);
        };
        let receive = |s: &Subscription| {
            s.gate.ops.wait_any(Duration::from_secs(2));
            assert_eq!(s.gate.ops.take().1.len(), 1);
            assert!(s.gate.rearm(s.gate.id));
        };
        post();
        receive(&a);
        receive(&b);
        let retired = a.gate.ops.clone();
        drop(a);
        post();
        receive(&b);
        assert!(retired.take().1.is_empty());
        assert!(c.gate.ops.take().1.is_empty());
    }
}
