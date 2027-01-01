//! Automatic provisioning and rolling watch configuration, private lab only.
use super::{Offset, auth, modules, ops, state, watch};
use mlua::{Function, Lua, ObjectLike, Table};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{
    io::{self, BufRead, Write},
    net::SocketAddr,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
mod recovery;
pub use recovery::{Witness, serve as witness};
mod server;
mod wire;
pub use server::setup;
type Result<T> = super::Result<T>;
fn care(msg: &'static str) -> io::Error {
    io::Error::other(msg)
}

#[derive(Clone, Serialize, Deserialize)]
struct Key {
    cert: Vec<u8>,
    pk: Vec<u8>,
}
impl Key {
    fn new() -> io::Result<Self> {
        let k = rcgen::generate_simple_self_signed(vec!["localhost".into()])
            .map_err(io::Error::other)?;
        Ok(Self {
            cert: k.cert.der().to_vec(),
            pk: k.signing_key.serialize_der(),
        })
    }
    fn local() -> io::Result<Self> {
        Ok(Self {
            cert: state::read("local.der")?,
            pk: state::read("local.pk8")?,
        })
    }
    fn identity(&self) -> io::Result<auth::Identity> {
        auth::Identity::from_parts(self.cert.clone(), self.pk.clone())
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Pin {
    epoch: u64,
    cert: Vec<u8>,
    sources: u8,
}
impl Pin {
    fn check(&self, next: &Self) -> io::Result<()> {
        if next.epoch < self.epoch
            || next.sources != self.sources
            || ((next.epoch == self.epoch) != (next.cert == self.cert))
        {
            return Err(care("issuer rollback, inconsistent pin or scope change"));
        }
        Ok(())
    }
}
enum Attempt {
    Denied,
    Later,
    Pool(Pin, Key, u64, String),
    Conflict,
}
fn renew(
    addr: SocketAddr,
    link: u8,
    offset: i64,
    witness: Option<Witness>,
    fence: Arc<AtomicU64>,
) -> io::Result<Attempt> {
    use wire::{Answer, Request, exchange};
    let head = witness.map(|w| w.observe(offset)).transpose()?;
    let registrar = if let Some(h) = &head {
        fence.fetch_max(h.emergency, Ordering::Release);
        if !h.remember()? {
            println!("checkpoint rollback");
            return Ok(Attempt::Conflict);
        }
        h.leaf.to_vec()
    } else {
        state::read("registrar.der")?
    };
    if std::path::Path::new("invitation").try_exists()? {
        let req = Request::Pair(
            state::read("invitation")?.into(),
            state::read("local.der")?.into(),
        );
        match exchange(addr, link, offset, req, &registrar)? {
            Answer::Paired => {
                std::fs::remove_file("invitation")?;
                std::fs::File::open(".")?.sync_all()?;
                println!("enrolled");
            }
            Answer::Busy => return Ok(Attempt::Later),
            _ => return Ok(Attempt::Denied),
        }
    }
    let key = Key::new()?;
    match exchange(
        addr,
        link,
        offset,
        Request::Issue(key.cert.clone().into()),
        &registrar,
    )? {
        Answer::Granted {
            issuer,
            epoch,
            serial,
            instance,
            sources,
        } if epoch > 0 && (1..=2).contains(&sources) => {
            if let Some(h) = head
                && (h.epoch != epoch || h.issuer != issuer)
            {
                return Ok(Attempt::Later);
            }
            let pin = Pin {
                epoch,
                sources,
                cert: issuer.into_vec(),
            };
            let file = "current.json";
            if std::path::Path::new(file).try_exists()? {
                let old: Pin = serde_json::from_slice(&state::read(file)?)?;
                if old.check(&pin).is_err() {
                    return Ok(Attempt::Conflict);
                }
                if pin != old {
                    state::persist(file, &serde_json::to_vec(&pin)?, true)?;
                }
            } else {
                state::persist(file, &serde_json::to_vec(&pin)?, false)?;
            }
            Ok(Attempt::Pool(pin, key, serial, instance))
        }
        Answer::Busy => Ok(Attempt::Later),
        _ => Ok(Attempt::Denied),
    }
}

#[derive(Default)]
struct Client {
    job: Option<thread::JoinHandle<io::Result<Attempt>>>,
    next: u64,
    witness: Option<Witness>,
    fence: Arc<AtomicU64>,
    seen: u64,
}
impl Client {
    fn check_fence(&mut self, app: &Table) -> Result<()> {
        let observed = self.fence.load(Ordering::Acquire);
        if observed > self.seen {
            app.call_function::<()>("reset", ())?;
            self.seen = observed;
        }
        Ok(())
    }
    fn tick(
        &mut self,
        lua: &Lua,
        app: &Table,
        addr: SocketAddr,
        link: u8,
        offset: i64,
    ) -> Result<()> {
        if self.job.as_ref().is_some_and(|j| j.is_finished()) {
            let outcome = self
                .job
                .take()
                .unwrap()
                .join()
                .map_err(|_| "registrar job failed")?;
            self.check_fence(app)?;
            self.next = watch::now() + 750;
            match outcome {
                Ok(Attempt::Conflict) => {
                    println!("pin conflict");
                    app.call_function::<()>("deny", ())?;
                    self.next = u64::MAX;
                }
                Ok(Attempt::Denied) => {
                    app.call_function::<()>("deny", ())?;
                    self.next = u64::MAX;
                }
                Ok(Attempt::Pool(pin, key, serial, instance)) => {
                    let pool = auth::fleet_pool(
                        lua,
                        addr,
                        &pin.cert,
                        link,
                        &key.identity()?,
                        Arc::new(Offset(offset)),
                    )?;
                    app.call_function::<()>(
                        "stage",
                        (pool, pin.epoch, serial, pin.sources, instance),
                    )?;
                    self.next = watch::now() + 5300;
                }
                Ok(Attempt::Later) => println!("retry busy"),
                Err(e) => println!("retry {:?}", e.kind()),
            }
        }
        if self.job.is_none() && watch::now() >= self.next {
            let witness = self.witness;
            let fence = self.fence.clone();
            self.job = Some(thread::spawn(move || {
                renew(addr, link, offset, witness, fence)
            }));
        }
        Ok(())
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            let _ = job.join();
        }
    }
}

pub fn run(
    addr: SocketAddr,
    link: u8,
    offset: Option<i64>,
    interval: u64,
    witness_addr: Option<SocketAddr>,
) -> Result<()> {
    if !auth::lan(addr) || addr.port() > 65533 || link > 2 {
        return Err("expected private IPv4, port <=65533, link 0..2".into());
    }
    let lua = Lua::new();
    let ops = ops::Ops::default();
    lua.set_app_data(modules::Shared { ops: ops.clone() });
    let kui = lua.create_table()?;
    watch::install(&lua, &kui)?;
    let net: Table = kui.get("__watch")?;
    let session: Table = lua
        .load(include_str!("../../../pulse/session.lua"))
        .eval()?;
    let app: Table = lua.load(include_str!("../../fleet.lua")).call((
        net.clone(),
        session.clone(),
        addr.to_string(),
        link,
    ))?;
    let mut authority = None;
    let witness = witness_addr.map(|addr| Witness { addr, link });
    if witness.is_none()
        && (std::path::Path::new("witness.der").try_exists()?
            || std::path::Path::new("observed.json").try_exists()?)
    {
        return Err("protected directory requires witness".into());
    };
    let mut client = Client {
        witness,
        job: None,
        next: 0,
        seen: 0,
        fence: Arc::default(),
    };
    if offset.is_none() {
        use ring::rand::SecureRandom;
        let mut nonce = [0; 16];
        ring::rand::SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| care("random source"))?;
        let instance = format!("{:032x}", u128::from_be_bytes(nonce));
        let grants: Table = app.get("grants")?;
        for grant in grants.sequence_values::<Table>() {
            grant?
                .get::<Table>("scope")?
                .set("epoch", instance.as_str())?;
        }
        let live = auth::Live::listen(
            &lua,
            addr,
            mlua::Value::Table(grants),
            link,
            app.get("serve")?,
        )?;
        authority = Some(server::Server::new(
            addr, link, live, interval, instance, witness,
        )?);
    } else {
        lua.load(include_str!("../../rolling.lua")).call::<()>((
            app.clone(),
            net,
            session,
            addr.to_string(),
            link,
        ))?;
    }
    let (tx, rx) = mpsc::sync_channel(4);
    thread::spawn(move || {
        for s in io::stdin()
            .lock()
            .lines()
            .map_while(std::result::Result::ok)
        {
            if tx.send(s).is_err() {
                break;
            }
        }
    });
    let update: Function = app.get("update")?;
    let tick: Function = app.get("tick")?;
    let start = Instant::now();
    let mut next = start;
    println!(
        "ready {} {} {} 0",
        app.get::<u64>("origin")?,
        offset.unwrap_or_default(),
        link
    );
    let mut queued = None;
    while start.elapsed() < Duration::from_secs(180) {
        if Instant::now() >= next {
            next = Instant::now() + Duration::from_millis(25);
            if queued.is_none() {
                match rx.try_recv() {
                    Ok(c) if c == "quit" => break,
                    Ok(c) => {
                        let s = authority.as_mut().ok_or("client command")?;
                        if c == "revoke" {
                            s.suspend()?;
                        }
                        if c == "recover" {
                            s.fence();
                        }
                        queued = Some(c);
                    }
                    Err(mpsc::TryRecvError::Disconnected) => break,
                    _ => {}
                }
            }
            if let Some(s) = &mut authority {
                if !s.busy()
                    && let Some(cmd) = queued.take()
                {
                    s.command(&cmd)?;
                }
                s.tick(queued.is_some())?;
            }
            if let Some(delta) = offset {
                client.check_fence(&app)?;
                if witness.is_some() && app.get::<Option<bool>>("lost")? == Some(true) {
                    app.set("lost", false)?;
                    if client.job.is_none() && client.next != u64::MAX {
                        client.next = 0
                    }
                }
                client.tick(&lua, &app, addr, link, delta)?;
            }
            tick.call::<()>(())?;
            io::stdout().flush()?;
        }
        ops.wait_any(next.saturating_duration_since(Instant::now()));
        for ops::Inbound::Dispatch(v) in ops.take().1 {
            if offset.is_some() {
                client.check_fence(&app)?;
            }
            update.call::<()>(kui_core::lua::to_lua(&lua, &v)?)?;
        }
    }
    if queued.is_some() || authority.as_ref().is_some_and(|s| s.busy()) {
        return Err("exit with pending transition".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_epoch_jumps_but_no_rollback_or_scope_drift() {
        let pin = |epoch, byte, sources| Pin {
            epoch,
            cert: vec![byte],
            sources,
        };
        let old = pin(2, 8, 1);
        assert!(old.check(&old).is_ok());
        assert!(old.check(&pin(9, 7, 1)).is_ok());
        for other in [pin(1, 7, 1), pin(2, 7, 1), pin(3, 8, 1), pin(4, 7, 2)] {
            assert!(old.check(&other).is_err());
        }
    }

    #[test]
    fn handoff_keeps_the_floor_after_loss() -> mlua::Result<()> {
        let lua = Lua::new();
        let harness: Function = lua.load(include_str!("../../handoff-test.lua")).eval()?;
        let session: Table = lua
            .load(include_str!("../../../pulse/session.lua"))
            .eval()?;
        harness.call((
            lua.load(include_str!("../../rolling.lua"))
                .into_function()?,
            session,
        ))
    }
}
