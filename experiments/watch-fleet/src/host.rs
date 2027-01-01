//! A display-free host for the actual runner's private watch implementation.
use mlua::{Lua, Table};
use std::time::{Duration, Instant};
#[path = "../../../crates/kui-cli/src/simulator.rs"]
pub(crate) mod simulator;
#[path = "../../../crates/kui-cli/src/modules"]
pub(crate) mod modules {
    pub mod watch;
    pub struct Shared {
        pub ops: crate::ops::Ops,
    }
    pub fn shared(lua: &mlua::Lua) -> mlua::AppDataRef<'_, Shared> {
        lua.app_data_ref::<Shared>().unwrap()
    }
}
pub(crate) mod ops {
    use std::{
        sync::{Arc, Condvar, Mutex},
        time::Duration,
    };
    pub enum Inbound {
        Dispatch(kui_core::Value),
    }
    #[derive(Clone, Default)]
    pub struct Ops(Arc<(Mutex<Vec<Inbound>>, Condvar)>);
    impl Ops {
        pub fn send(&self, msg: Inbound) {
            let (q, wake) = &*self.0;
            q.lock().unwrap().push(msg);
            wake.notify_one();
        }
        pub fn take(&self) -> ((), Vec<Inbound>) {
            ((), std::mem::take(&mut *self.0.0.lock().unwrap()))
        }
        pub fn wait_any(&self, d: Duration) {
            let (q, wake) = &*self.0;
            drop(
                wake.wait_timeout_while(q.lock().unwrap(), d, |q| q.is_empty())
                    .unwrap(),
            );
        }
    }
}
use modules::watch::{self, mux::auth};
#[path = "document.rs"]
mod document;
#[path = "rotation/mod.rs"]
mod rotation;
#[allow(dead_code)]
#[path = "../../../crates/kui-cli/src/session.rs"]
mod session;
#[path = "state.rs"]
mod state;
use mlua::{Function, ObjectLike};
use rustls::pki_types::UnixTime;
use std::{
    io::{self, BufRead, Write},
    net::SocketAddr,
    sync::{Arc, mpsc},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug)]
struct Offset(i64);
impl rustls::time_provider::TimeProvider for Offset {
    fn current_time(&self) -> Option<UnixTime> {
        let t = UnixTime::now().as_secs().checked_add_signed(self.0)?;
        Some(UnixTime::since_unix_epoch(Duration::from_secs(t)))
    }
}
pub fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [op, rest @ ..] = args.as_slice() {
        if op == "session" {
            let started = Instant::now();
            session::command(rest)?;
            if rest.first().is_some_and(|s| s == "enroll") {
                println!("enrollment_ms {}", started.elapsed().as_millis());
            }
            return Ok(());
        }
        if op == "document" {
            return document::run(rest);
        }
    }
    let _lock = state::lock()?;
    match args.as_slice() {
        [op] if op == "init" => state::generate()?,
        [op] if op == "tickets" => rotation::setup(false)?,
        [op] if op == "protected-tickets" => rotation::setup(true)?,
        [op, port, link] if op == "witness" => rotation::witness(port.parse()?, link.parse()?)?,
        [op, addr, link, port] if op == "protected-serve" => {
            rotation::run(addr.parse()?, link.parse()?, None, 120, Some(port.parse()?))?
        }
        [op, addr, link, port, offset] if op == "protected-read" => rotation::run(
            addr.parse()?,
            link.parse()?,
            Some(offset.parse()?),
            0,
            Some(port.parse()?),
        )?,
        [op, addr, link, interval] if op == "auto-serve" => {
            rotation::run(addr.parse()?, link.parse()?, None, interval.parse()?, None)?
        }
        [op, addr, link, offset] if op == "auto-read" => {
            rotation::run(addr.parse()?, link.parse()?, Some(offset.parse()?), 0, None)?
        }
        [op, s] if op == "enroll" => state::enroll(s.parse()?)?,
        [op, addr, profile] if op == "serve" => run(addr.parse()?, profile.parse()?, None)?,
        [op, addr, profile, offset] if op == "read" => {
            run(addr.parse()?, profile.parse()?, Some(offset.parse()?))?
        }
        _ => {
            return Err(concat!(
                "expected init | enroll ALICE_SECONDS | serve IP:PORT PROFILE | ",
                "read IP:PORT PROFILE WALL_OFFSET_SECONDS | tickets | ",
                "auto-serve IP:PORT PROFILE ROTATION_SECONDS | auto-read IP:PORT PROFILE WALL_OFFSET_SECONDS | ",
                "protected-tickets | witness WITNESS_IP:BASE PROFILE | ",
                "protected-serve IP:PORT PROFILE WITNESS_IP:BASE | ",
                "protected-read IP:PORT PROFILE WITNESS_IP:BASE WALL_OFFSET_SECONDS"
            )
            .into());
        }
    }
    Ok(())
}
fn run(addr: SocketAddr, link: u8, offset: Option<i64>) -> Result<()> {
    let lua = Lua::new();
    let ops = ops::Ops::default();
    lua.set_app_data(modules::Shared { ops: ops.clone() });
    let kui = lua.create_table()?;
    watch::install(&lua, &kui)?;
    let net: Table = kui.get("__watch")?;
    let session: Table = lua.load(include_str!("../../pulse/session.lua")).eval()?;
    let app: Table =
        lua.load(include_str!("../fleet.lua"))
            .call((net, session, addr.to_string(), link))?;
    let id = state::identity()?;
    let mut authority = None;
    if let Some(delta) = offset {
        let clock = Arc::new(Offset(delta));
        let pool = auth::fleet_pool(&lua, addr, &state::read("server.der")?, link, &id, clock)?;
        app.call_function::<()>("read", pool)?;
    } else {
        let registry = state::Registry::load()?;
        let server = auth::fleet_listener(
            &lua,
            addr,
            id,
            app.get("grants")?,
            link,
            registry.peers(),
            app.get("serve")?,
        )?;
        authority = Some((registry, server));
    }
    // Control input belongs to the operator's local stdin, never the socket.
    let (tx, rx) = mpsc::sync_channel(4);
    std::thread::spawn(move || {
        for line in io::stdin()
            .lock()
            .lines()
            .map_while(std::result::Result::ok)
        {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let update: Function = app.get("update")?;
    let tick: Function = app.get("tick")?;
    let start = Instant::now();
    let mut next = start;
    println!(
        "ready {} {} {} {}",
        app.get::<u64>("origin")?,
        offset.unwrap_or_default(),
        link,
        authority.as_ref().map_or(0, |(r, _)| r.expiry())
    );
    std::thread::scope(|scope| -> Result<()> {
        type Commit<'a> =
            std::thread::ScopedJoinHandle<'a, io::Result<(state::Registry, Vec<u8>, String)>>;
        let mut pending: Option<Commit<'_>> = None;
        while start.elapsed() < Duration::from_secs(180) {
            if Instant::now() >= next {
                next = Instant::now() + Duration::from_millis(25);
                if let Some((r, _)) = &authority {
                    r.check()?;
                }
                if pending.as_ref().is_some_and(|j| j.is_finished()) {
                    let (saved, cert, cmd) = pending
                        .take()
                        .unwrap()
                        .join()
                        .map_err(|_| "writer stopped")??;
                    let (r, server) = authority.as_mut().unwrap();
                    *r = saved;
                    if cmd != "revoke" {
                        assert!(
                            server.call_method::<bool>("end_session", lua.create_string(&cert)?)?
                        );
                    }
                    println!(
                        "applied {cmd} {} {}",
                        r.expiry(),
                        app.get::<u64>("watermark")?
                    );
                }
                if pending.is_none() {
                    match rx.try_recv() {
                        Ok(cmd) if cmd == "quit" => break,
                        Ok(cmd) => {
                            let (r, server) = authority.as_mut().ok_or("reader has no commands")?;
                            match cmd.as_str() {
                                "crash" => std::process::exit(86),
                                "revoke" if r.revoked() => {}
                                "drop" => server.call_method::<()>("disconnect", ())?,
                                "stall" => server.call_method::<()>("stall", ())?,
                                _ => {
                                    let ttl = if cmd == "revoke" {
                                        None
                                    } else {
                                        Some(
                                            cmd.strip_prefix("renew ")
                                                .ok_or("invalid command")?
                                                .parse()?,
                                        )
                                    };
                                    // The homelab's durable write can outlast the
                                    // two-second publisher freshness window.
                                    // Stop serving when we dequeue revoke. Only
                                    // the later applied ACK promises persistence.
                                    if ttl.is_none() {
                                        assert!(server.call_method::<bool>(
                                            "end_session",
                                            lua.create_string(r.active_cert())?
                                        )?);
                                    }
                                    let mut writer = r.clone();
                                    pending = Some(scope.spawn(move || {
                                        let cert = writer.transition(ttl)?;
                                        Ok((writer, cert, cmd))
                                    }));
                                    continue;
                                }
                            }
                            println!("applied {cmd} {}", app.get::<u64>("watermark")?);
                        }
                        Err(mpsc::TryRecvError::Disconnected) => break,
                        Err(_) => {}
                    }
                }
                tick.call::<()>(())?;
                io::stdout().flush()?;
            }
            ops.wait_any(next.saturating_duration_since(Instant::now()));
            for ops::Inbound::Dispatch(v) in ops.take().1 {
                update.call::<()>(kui_core::lua::to_lua(&lua, &v)?)?;
            }
        }
        if pending.is_some() {
            return Err("timeout during persistence, restart to verify outcome".into());
        }
        Ok(())
    })
}
