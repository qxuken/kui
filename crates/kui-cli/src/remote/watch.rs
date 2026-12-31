//! Private loopback read experiment. Each binding has a data connection and an optional independent revocation connection. No
//! connection pool, resumable sessions, executable payloads or writes.
use super::{
    invalid,
    link::{Lane, Profile},
};
use crate::ops::{Inbound, Ops};
use kui_core::Value;
use mlua::{Lua, LuaSerdeExt, Table, UserData, UserDataMethods};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const VERSION: &[u8; 4] = b"KW01";
const MAX: usize = 128 * 1024;
// Reserve space for the largest ticket, ordinal and envelope.
const MAX_VALUE: usize = MAX - 64;
use serde_bytes::ByteBuf;
const LEASE: u64 = 5000;
const TIMEOUT: Duration = Duration::from_secs(5);

// Same machine in this trial. Darwin's CLOCK_MONOTONIC advances over sleep.
fn now() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is writable for the duration of the call.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) },
        0
    );
    ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
struct Scope {
    recipient: String,
    meaning: String,
    issuer: String,
    dataset: String,
    epoch: String,
    until: u64,
}
#[derive(Serialize, Deserialize, Clone)]
struct Grant {
    secret: String,
    scope: Scope,
}

#[derive(Serialize, Deserialize, Clone)]
struct Credit {
    ticket: u64,
    control: bool,
    open: Option<Grant>,
}
#[derive(Serialize, Deserialize, Clone)]
enum Reply<T = ByteBuf> {
    Replace(u64, u64, T),
    Confirm(u64, u64),
    StillOpen(u64),
    Denied,
    Incompatible,
    Withdrawn,
}
fn pack(value: &impl Serialize) -> io::Result<Vec<u8>> {
    let body = rmp_serde::to_vec(value).map_err(invalid)?;
    if body.len() > MAX {
        return Err(invalid("record too large"));
    }
    let mut buf = VERSION.to_vec();
    buf.extend((body.len() as u32).to_be_bytes());
    buf.extend(body);
    Ok(buf)
}
fn read<T: serde::de::DeserializeOwned>(
    input: &mut impl Read,
    max: usize,
) -> io::Result<(T, usize)> {
    let mut version = [0; 4];
    input.read_exact(&mut version)?;
    if &version != VERSION {
        return Err(invalid("watch version"));
    }
    let mut size = [0; 4];
    input.read_exact(&mut size)?;
    let n = u32::from_be_bytes(size) as usize;
    if n == 0 || n > max {
        return Err(invalid("record size"));
    }
    let mut bytes = vec![0; n];
    input.read_exact(&mut bytes)?;
    let mut cursor = io::Cursor::new(bytes);
    let value = rmp_serde::from_read(&mut cursor).map_err(invalid)?;
    if cursor.position() != n as u64 {
        return Err(invalid("extra bytes"));
    }
    Ok((value, n + 8))
}
fn configure(socket: &TcpStream) -> io::Result<()> {
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(TIMEOUT))?;
    socket.set_write_timeout(Some(TIMEOUT))
}
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

#[derive(Default)]
struct State {
    grants: Vec<Grant>,
    latest: Option<Arc<ByteBuf>>,
    ordinal: u64,
    fresh_until: u64,
    stopped: bool,
}
#[derive(Default)]
struct Hub {
    state: Mutex<State>,
    changed: Condvar,
    active: AtomicUsize,
}
struct Publisher(Arc<Hub>, SocketAddr);

impl Hub {
    fn serve(&self, socket: TcpStream, config: Arc<ServerConfig>) -> io::Result<()> {
        configure(&socket)?;
        let mut tls = StreamOwned::new(ServerConnection::new(config).map_err(invalid)?, socket);
        let mut binding = None;
        let mut control = false;
        let mut sent = 0;
        for ticket in 1u64.. {
            let (credit, _) = read::<Credit>(&mut tls, 2048)?;
            if credit.ticket != ticket || credit.open.is_some() != (ticket == 1) {
                return Err(invalid("credit"));
            }
            if ticket == 1 {
                binding = credit.open;
                control = credit.control;
            } else if control != credit.control {
                return Err(invalid("lane changed"));
            }
            let grant = binding.as_ref().unwrap();
            let state = self.state.lock().unwrap();
            let (state, _) = self
                .changed
                .wait_timeout_while(state, Duration::from_millis(900), |s| {
                    !s.stopped
                        && (control || sent == s.ordinal)
                        && s.latest.is_some()
                        && now() < s.fresh_until
                        && s.grants.iter().any(|g| {
                            g.secret == grant.secret
                                && g.scope == grant.scope
                                && now() < g.scope.until
                        })
                })
                .unwrap();
            let agreed = state
                .grants
                .iter()
                .find(|g| g.secret == grant.secret && now() < g.scope.until);
            let status: Option<Reply> = match agreed {
                None => Some(Reply::Denied),
                Some(g) if g.scope != grant.scope => Some(Reply::Incompatible),
                _ if state.stopped || state.latest.is_none() || now() >= state.fresh_until => {
                    Some(Reply::Withdrawn)
                }
                _ => None,
            };
            if let Some(end) = status {
                drop(state);
                tls.write_all(&pack(&end)?)?;
                return tls.flush();
            }
            if control {
                drop(state);
                tls.write_all(&pack(&Reply::<ByteBuf>::StillOpen(ticket))?)?;
                tls.flush()?;
                continue;
            }
            let cut = state.latest.clone().unwrap();
            let ordinal = state.ordinal;
            drop(state);
            let reply = if sent == ordinal {
                Reply::Confirm(ticket, sent)
            } else {
                sent = ordinal;
                Reply::Replace(ticket, sent, &*cut)
            };
            tls.write_all(&pack(&reply)?)?;
            tls.flush()?;
        }
        Ok(())
    }
}
fn listen(grants: Vec<Grant>) -> io::Result<(Publisher, Vec<u8>)> {
    let Some(first) = grants.first() else {
        return Err(invalid("missing grant"));
    };
    if grants.len() > 8
        || grants.iter().enumerate().any(|(i, g)| {
            let a = &first.scope;
            let b = &g.scope;
            g.secret.len() < 32
                || g.secret.len() > 128
                || b.recipient.is_empty()
                || b.until <= now()
                || b.until > now() + 900000
                || [&b.meaning, &b.issuer, &b.dataset, &b.epoch, &b.recipient]
                    .iter()
                    .any(|v| v.is_empty() || v.len() > 128)
                || (&a.meaning, &a.issuer, &a.dataset, &a.epoch)
                    != (&b.meaning, &b.issuer, &b.dataset, &b.epoch)
                || grants[..i]
                    .iter()
                    .any(|other| other.secret == g.secret || other.scope.recipient == b.recipient)
        })
    {
        return Err(invalid("invalid grants for a single watch source"));
    }
    let pair = rcgen::generate_simple_self_signed(vec!["localhost".into()]).map_err(invalid)?;
    let cert = pair.cert.der().clone();
    let config = Arc::new(
        ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(invalid)?
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(pair.signing_key.serialize_der())
                    .into(),
            )
            .map_err(invalid)?,
    );
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let hub = Arc::new(Hub::default());
    hub.state.lock().unwrap().grants = grants;
    let server = hub.clone();
    thread::Builder::new().spawn(move || {
        for incoming in listener.incoming() {
            if server.state.lock().unwrap().stopped {
                break;
            }
            let Ok(socket) = incoming else { break };
            if server.active.load(Ordering::Relaxed) >= 32 {
                continue;
            }
            let h = server.clone();
            let c = config.clone();
            server.active.fetch_add(1, Ordering::Relaxed);
            if thread::Builder::new()
                .spawn(move || {
                    let _ = h.serve(socket, c);
                    h.active.fetch_sub(1, Ordering::Relaxed);
                })
                .is_err()
            {
                server.active.fetch_sub(1, Ordering::Relaxed);
            }
        }
    })?;
    Ok((Publisher(hub, addr), cert.to_vec()))
}
impl Drop for Publisher {
    fn drop(&mut self) {
        self.withdraw()
    }
}
impl Publisher {
    fn withdraw(&self) {
        {
            let mut state = self.0.state.lock().unwrap();
            if state.stopped {
                return;
            }
            state.stopped = true;
            state.latest = None;
        }
        self.0.changed.notify_all();
        let _ = TcpStream::connect_timeout(&self.1, Duration::from_millis(20));
    }
}
impl UserData for Publisher {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("publish", |_, this, value: mlua::LuaString| {
            let bytes = value.as_bytes();
            if bytes.is_empty() || bytes.len() > MAX_VALUE {
                return Err(mlua::Error::runtime("invalid value size"));
            }
            let mut s = this.0.state.lock().unwrap();
            if s.stopped || s.grants.is_empty() {
                return Err(mlua::Error::runtime("closed publisher"));
            }
            // A successful identical sample refreshes source freshness but
            // spends no extra bandwidth or application revision.
            s.fresh_until = now() + 2000;
            if s.latest
                .as_ref()
                .is_some_and(|last| last.as_slice() == bytes.as_ref())
            {
                return Ok(false);
            }
            s.ordinal += 1;
            s.latest = Some(Arc::new(ByteBuf::from(bytes.as_ref())));
            this.0.changed.notify_all();
            Ok(true)
        });
        m.add_method("revoke", |_, this, name: String| {
            let mut state = this.0.state.lock().unwrap();
            state.grants.retain(|g| g.scope.recipient != name);
            if state.grants.is_empty() {
                state.latest = None;
            }
            this.0.changed.notify_all();
            Ok(())
        });
        m.add_method("withdraw", |_, this, ()| {
            this.withdraw();
            Ok(())
        });
    }
}

// A single occupied slot per reader. Dispatch carries only an opaque wakeup.
// The next credit is issued after Lua has accepted the current projection.
fn failure(e: io::Error) -> &'static str {
    if e.kind() == io::ErrorKind::InvalidData {
        "invalid"
    } else {
        "lost"
    }
}
struct Inbox {
    slot: Mutex<Option<Delivery>>,
    sockets: Mutex<[Option<TcpStream>; 2]>,
    closed: AtomicBool,
    ops: Ops,
    generation: i64,
}
struct Delivery {
    status: &'static str,
    ticket: u64,
    ordinal: u64,
    expires: u64,
    size: usize,
    cut: Option<ByteBuf>,
}
impl Inbox {
    fn put(&self, d: Delivery) {
        let mut slot = self.slot.lock().unwrap();
        // A terminal response outranks any outstanding data. Once observed
        // by either thread, no late value can make this binding live again.
        if !self.closed.load(Ordering::Acquire) && !slot.as_ref().is_some_and(|v| v.ticket == 0) {
            *slot = Some(d);
            drop(slot);
            self.ops.send(Inbound::Dispatch(Value::map([
                ("kind", Value::Str("watch_ready".into())),
                ("generation", Value::Int(self.generation)),
            ])));
        }
    }
    fn delay(&self, lane: &mut Lane, bytes: usize, profile: Profile) -> io::Result<()> {
        let due = lane.due(Instant::now(), bytes, profile);
        while Instant::now() < due {
            if self.closed.load(Ordering::Acquire) {
                return Err(invalid("retired"));
            }
            thread::park_timeout(due.saturating_duration_since(Instant::now()));
        }
        Ok(())
    }
    fn run(
        &self,
        options: Options,
        cert: Vec<u8>,
        ack: Option<mpsc::Receiver<u64>>,
    ) -> io::Result<&'static str> {
        let control = ack.is_none();
        let mut roots = RootCertStore::empty();
        roots.add(cert.into()).map_err(invalid)?;
        let config = ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(invalid)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let addr = super::address(&options.addr).map_err(invalid)?;
        let socket = TcpStream::connect_timeout(&addr, TIMEOUT)?;
        configure(&socket)?;
        {
            let mut slot = self.sockets.lock().unwrap();
            if self.closed.load(Ordering::Acquire) {
                return Ok("closed");
            }
            slot[usize::from(control)] = Some(socket.try_clone()?);
        }
        let client = ClientConnection::new(Arc::new(config), "localhost".try_into().unwrap())
            .map_err(invalid)?;
        let mut tls = StreamOwned::new(client, socket);
        let (mut up, mut down) = (Lane::default(), Lane::default());
        let mut profile = Profile::default();
        for _ in 0..options.link % 3 {
            profile.adjust(3);
        }
        let mut seen = 0;
        let mut deadline = (options.started + LEASE).min(options.grant.scope.until);
        for ticket in 1u64.. {
            if self.closed.load(Ordering::Acquire) {
                return Ok("closed");
            }
            let expires = if ticket == 1 {
                deadline
            } else {
                (now() + LEASE).min(options.grant.scope.until)
            };
            let buf = pack(&Credit {
                ticket,
                control,
                open: (ticket == 1).then(|| options.grant.clone()),
            })?;
            self.delay(&mut up, buf.len(), profile)?;
            if now() >= deadline {
                return Ok("expired");
            }
            tls.write_all(&buf)?;
            tls.flush()?;
            let (reply, size) = read::<Reply>(&mut tls, if control { 256 } else { MAX })?;
            self.delay(&mut down, size, profile)?;
            if now() >= deadline {
                return Ok("expired");
            }
            let (status, cut) = match reply {
                Reply::Denied => return Ok("denied"),
                Reply::Incompatible => return Ok("incompatible"),
                Reply::Withdrawn => return Ok("withdrawn"),
                Reply::StillOpen(t) if control && t == ticket => {
                    // Extends only the control thread's own exchange timeout.
                    // Never touches the data lease or the reader's UI.
                    deadline = expires;
                    continue;
                }
                _ if control => return Ok("invalid"),
                Reply::Confirm(t, n) if t == ticket && n == seen && seen > 0 => ("confirm", None),
                Reply::Replace(t, n, c)
                    if t == ticket && n > seen && !c.is_empty() && c.len() <= MAX_VALUE =>
                {
                    seen = n;
                    ("replace", Some(c))
                }
                _ => return Ok("invalid"),
            };
            self.put(Delivery {
                status,
                ticket,
                ordinal: seen,
                expires,
                size,
                cut,
            });
            if ack
                .as_ref()
                .unwrap()
                .recv_timeout(Duration::from_millis(deadline.saturating_sub(now())))
                .ok()
                != Some(ticket)
                || now() >= deadline
            {
                return Ok("expired");
            }
            deadline = expires;
        }
        Ok("closed")
    }
}
#[derive(Deserialize, Clone)]
struct Options {
    control: bool,
    addr: String,
    grant: Grant,
    link: u8,
    generation: i64,
    started: u64,
}
struct Watch(Arc<Inbox>, mpsc::SyncSender<u64>, Vec<thread::Thread>);
impl Watch {
    fn close(&self) {
        self.0.closed.store(true, Ordering::Release);
        for sock in self
            .0
            .sockets
            .lock()
            .unwrap()
            .iter_mut()
            .filter_map(Option::take)
        {
            let _ = sock.shutdown(Shutdown::Both);
        }
        self.0.slot.lock().unwrap().take();
        let _ = self.1.try_send(0);
        for worker in &self.2 {
            worker.unpark();
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.close()
    }
}
impl UserData for Watch {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("terminal", |_, this, ()| {
            Ok(this
                .0
                .slot
                .lock()
                .unwrap()
                .as_ref()
                .filter(|v| v.ticket == 0)
                .map(|v| v.status))
        });
        m.add_method("take", |lua, this, ()| {
            let Some(d) = this.0.slot.lock().unwrap().take() else {
                return Ok(None);
            };
            let row = lua.create_table()?;
            if let Some(payload) = d.cut {
                row.set("payload", lua.create_string(payload.as_slice())?)?;
            }
            row.set("status", d.status)?;
            row.set("ticket", d.ticket)?;
            row.set("ordinal", d.ordinal)?;
            row.set("size", d.size)?;
            row.set("expires", d.expires)?;
            Ok(Some(row))
        });
        m.add_method("ack", |_, this, t: u64| Ok(this.1.try_send(t).is_ok()));
        m.add_method("close", |_, this, ()| {
            this.close();
            Ok(())
        });
    }
}
pub fn install(lua: &Lua, kui: &Table) -> mlua::Result<()> {
    let api = lua.create_table()?;
    // Optional application codec. Transport and credit operate on opaque bytes.
    api.set(
        "encode",
        lua.create_function(|lua, v: mlua::Value| {
            let data: serde_json::Value = lua.from_value(v)?;
            lua.create_string(rmp_serde::to_vec(&data).map_err(invalid)?)
        })?,
    )?;
    api.set(
        "decode",
        lua.create_function(|lua, b: mlua::LuaString| {
            let bytes = b.as_bytes();
            if bytes.len() > MAX_VALUE {
                return Err(mlua::Error::runtime("oversized payload"));
            }
            let mut cursor = io::Cursor::new(bytes.as_ref());
            let mut de = rmp_serde::Deserializer::new(&mut cursor);
            de.set_max_depth(12);
            let value = serde_json::Value::deserialize(&mut de).map_err(invalid)?;
            if cursor.position() != bytes.len() as u64 {
                return Err(mlua::Error::runtime("extra payload bytes"));
            }
            lua.to_value_with(
                &value,
                mlua::serde::SerializeOptions::new().set_array_metatable(false),
            )
        })?,
    )?;
    api.set("now", lua.create_function(|_, ()| Ok(now()))?)?;
    api.set(
        "listen",
        lua.create_function(|lua, value: mlua::Value| {
            let (publisher, cert) = listen(lua.from_value(value)?)?;
            let addr = publisher.1.to_string();
            Ok((publisher, addr, lua.create_string(&cert)?))
        })?,
    )?;
    api.set(
        "open",
        lua.create_function(|lua, (value, cert): (mlua::Value, mlua::LuaString)| {
            let options: Options = lua.from_value(value)?;
            let inbox = Arc::new(Inbox {
                slot: Mutex::default(),
                sockets: Mutex::default(),
                closed: AtomicBool::new(false),
                ops: crate::modules::shared(lua).ops.clone(),
                generation: options.generation,
            });
            let (tx, rx) = mpsc::sync_channel(1);
            let der = cert.as_bytes().to_vec();
            let mut handle = Watch(inbox, tx, vec![]);
            let lanes = if options.control {
                vec![Some(rx), None]
            } else {
                vec![Some(rx)]
            };
            for rx in lanes {
                let worker = handle.0.clone();
                let options = options.clone();
                let der = der.clone();
                let thread = thread::Builder::new().spawn(move || {
                    let status = worker.run(options, der, rx).unwrap_or_else(failure);
                    worker.put(Delivery {
                        status,
                        ticket: 0,
                        ordinal: 0,
                        expires: 0,
                        size: 0,
                        cut: None,
                    });
                })?;
                handle.2.push(thread.thread().clone());
            }
            Ok(handle)
        })?,
    )?;
    kui.set("__watch", api)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn framing_errors_are_terminal() {
        for body in [
            vec![0xc1],
            rmp_serde::to_vec("UnknownV2").unwrap(),
            vec![0xa6, b'D', b'e', b'n', b'i', b'e', b'd', 0],
        ] {
            let mut input = VERSION.to_vec();
            input.extend((body.len() as u32).to_be_bytes());
            input.extend(body);
            let err = read::<Reply>(&mut input.as_slice(), MAX).err().unwrap();
            assert_eq!(failure(err), "invalid");
        }
        for n in [0u32, MAX as u32 + 1] {
            let err = read::<Reply>(
                &mut [VERSION.as_slice(), &n.to_be_bytes()].concat().as_slice(),
                MAX,
            )
            .err()
            .unwrap();
            assert_eq!(failure(err), "invalid");
        }
        assert_eq!(failure(io::ErrorKind::UnexpectedEof.into()), "lost");
    }
    #[test]
    fn no_payload_after_close() {
        let inbox = Arc::new(Inbox {
            slot: Mutex::default(),
            sockets: Mutex::default(),
            closed: AtomicBool::new(false),
            ops: Ops::default(),
            generation: 2,
        });
        let (tx, _rx) = mpsc::sync_channel(1);
        let w = Watch(inbox.clone(), tx, vec![thread::current()]);
        w.close();
        inbox.put(Delivery {
            status: "late",
            ticket: 1,
            ordinal: 1,
            expires: 0,
            size: 0,
            cut: None,
        });
        assert!(inbox.slot.lock().unwrap().is_none());
        assert!(inbox.ops.take().1.is_empty());
    }
}
