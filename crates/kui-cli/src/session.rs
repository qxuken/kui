//! Native-only admission for a single trusted document. Reuse watch TLS and
//! exact leaf checks, never a source grant or an application-supplied identity.
use crate::modules::watch::{mux::auth, now};
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::os::unix::{
    fs::{DirBuilderExt, PermissionsExt},
    net::UnixStream as LocalSocket,
};
use std::{
    fs,
    io::{self, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};
use tokio_rustls::TlsConnector;
#[cfg(unix)]
type Bridge = tokio::net::UnixStream;
#[cfg(windows)]
#[path = "session/windows.rs"]
mod windows;
#[cfg(windows)]
use windows::{Socket as LocalSocket, pair};
#[cfg(windows)]
type Bridge = tokio::io::DuplexStream;
#[path = "session/authority.rs"]
mod authority;
#[path = "session/enroll.rs"]
mod enroll;
#[path = "session/exchange.rs"]
pub mod exchange;
#[path = "session/origin.rs"]
pub mod origin;
#[path = "session/visitor.rs"]
mod visitor;
#[path = "session/web.rs"]
mod web;
use authority::Authority;
pub use authority::desktop_url;

const ALPN: &[u8] = b"kui-document/1-mtls";
const WAIT: Duration = Duration::from_secs(5);
const LEASE: Duration = Duration::from_secs(900);
const HELP: &str = "kui session init NAME
kui session host NAME APP IP:PORT [--shared] Alice [Bob ...]
kui session host NAME APP IP:PORT --visitors Alice [Bob ...]
kui session host NAME APP IP:PORT --visitors --pipe POLICY.json Alice [Bob ...]
kui session revoke-pipe NAME
kui session handoff kui://HOST:PORT#sha256=PIN CODE [0|1|2] (private stdout)
kui session visitor-id kui://HOST:PORT#sha256=PIN
kui session link NAME [DNS]
kui session link NAME --wss HOST
kui session approve NAME CODE ACCOUNT
kui session approve kui://HOST:PORT#sha256=PIN CODE [0|1|2]
kui session invite NAME Alice FILE.kui-invite [--host chat.lan]
kui session enroll kui://HOST:PORT[#sha256=PIN] FILE.kui-invite [0|1|2]
kui session host NAME APP IP:PORT [--shared] Alice=alice.der [Bob=bob.der ...]
kui session trust NAME IP:PORT Alice server.der
kui session revoke NAME Alice
Transfer the private one-use invitation securely. Manual setup exchanges public cert.der files. Each profile is dedicated to one role and one app. Private DNS must resolve to private IPv4 or loopback. Internet guest links use WSS on public IPv4 port 443.";
fn bad(e: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}
fn dir(name: &str) -> io::Result<PathBuf> {
    if !(1..=48).contains(&name.len())
        || !name.as_bytes()[0].is_ascii_lowercase()
        || !name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err(bad("expected a profile like kui://studio"));
    }
    Ok(root()?.join(name))
}
fn root() -> io::Result<PathBuf> {
    #[cfg(unix)]
    let fallback =
        || std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/kui/sessions"));
    #[cfg(windows)]
    let fallback =
        || std::env::var_os("LOCALAPPDATA").map(|h| PathBuf::from(h).join("Kui/sessions"));
    let root = std::env::var_os("KUI_SESSION_DIR")
        .map(PathBuf::from)
        .or_else(fallback)
        .filter(|r| r.is_absolute())
        .ok_or_else(|| bad("expected absolute session directory"))?;
    Ok(root)
}
fn actor(name: &str) -> io::Result<String> {
    if !(1..=24).contains(&name.len())
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err(bad("invalid session actor"));
    }
    Ok(name.into())
}
fn endpoint(s: &str) -> io::Result<SocketAddr> {
    s.parse()
        .ok()
        .filter(|a| auth::lan(*a))
        .ok_or_else(|| bad("expected private IPv4:PORT"))
}
fn private_dir() -> fs::DirBuilder {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(false);
    #[cfg(unix)]
    builder.mode(0o700);
    builder
}
#[cfg(unix)]
fn sync_dir(dir: &Path) -> io::Result<()> {
    fs::File::open(dir)?.sync_all()
}
#[cfg(windows)]
fn sync_dir(_: &Path) -> io::Result<()> {
    // Windows lacks a portable directory fsync. Flush individual files.
    Ok(())
}
fn save(dir: &Path, name: &str, data: &[u8]) -> io::Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    #[cfg(windows)]
    let protected;
    #[cfg(windows)]
    let data = if name == "key.der" {
        protected = windows::protect(data, true)?;
        &protected[..]
    } else {
        data
    };
    f.write_all(data)?;
    f.as_file().sync_all()?;
    f.persist_noclobber(dir.join(name)).map_err(|e| e.error)?;
    sync_dir(dir)
}
fn private_bytes(dir: &Path) -> io::Result<Vec<u8>> {
    let path = dir.join("key.der");
    #[cfg(unix)]
    for p in [dir, path.as_path()] {
        if fs::symlink_metadata(p)?.permissions().mode() & 0o077 != 0 {
            return Err(bad("private session directory and key required"));
        }
    }
    let key = fs::read(path)?;
    #[cfg(windows)]
    let key = windows::protect(&key, false)?;
    Ok(key)
}
fn identity(dir: &Path) -> io::Result<auth::Identity> {
    auth::Identity::from_parts(fs::read(dir.join("cert.der"))?, private_bytes(dir)?)
}
fn certificate(path: &str) -> io::Result<Vec<u8>> {
    let bytes = fs::read(path)?;
    if bytes.len() > 16384 {
        return Err(bad("oversize certificate"));
    }
    rustls::RootCertStore::empty()
        .add(bytes.clone().into())
        .map_err(bad)?;
    Ok(bytes)
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Role {
    Client {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        actor: String,
        pin: Vec<u8>,
    },
    Server {
        app: PathBuf,
        shared: bool,
        #[serde(default)]
        visitors: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pipe: Option<visitor::Policy>,
        peers: Vec<(String, Vec<u8>)>,
        #[serde(default)]
        slots: Vec<String>,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    addr: SocketAddr,
    role: Role,
}
fn load(path: &Path) -> io::Result<Profile> {
    let p: Profile = serde_json::from_slice(&fs::read(path.join("profile.json"))?)?;
    if !auth::lan(p.addr) {
        return Err(bad("invalid address"));
    }
    validate(&p.role)?;
    Ok(p)
}
fn validate(role: &Role) -> io::Result<()> {
    match role {
        Role::Client {
            actor: name, pin, ..
        } => {
            actor(name)?;
            if pin.is_empty() || pin.len() > 16384 {
                return Err(bad("invalid server certificate"));
            }
        }
        Role::Server {
            app,
            shared,
            visitors,
            pipe,
            peers,
            slots,
        } => {
            if let Some(p) = pipe {
                if !visitors {
                    return Err(bad("expected visitor host"));
                }
                p.validate(slots)?;
            }
            if *visitors && !peers.is_empty() {
                return Err(bad(
                    "visitor sites require invitation slots, not manual peers",
                ));
            }
            if (*visitors && *shared)
                || !app.is_absolute()
                || !(1..=if *shared || *visitors { 8 } else { 1 })
                    .contains(&(peers.len() + slots.len()))
            {
                return Err(bad(
                    "one owner required, or --shared or --visitors with 1 to 8 actors",
                ));
            }
            for (i, name) in slots.iter().enumerate() {
                actor(name)?;
                if slots[..i].contains(name) || peers.iter().any(|(n, _)| n == name) {
                    return Err(bad("duplicate actor"));
                }
            }
            for (i, (name, der)) in peers.iter().enumerate() {
                actor(name)?;
                if der.is_empty()
                    || der.len() > 16384
                    || peers[..i].iter().any(|(n, d)| n == name || d == der)
                {
                    return Err(bad("invalid or duplicate actor or certificate"));
                }
            }
        }
    }
    Ok(())
}
fn marker(path: &Path, name: &str) -> PathBuf {
    // Preserve case distinctions even on case-insensitive filesystems.
    path.join(format!("revoked-{:x?}", name.as_bytes()))
}
pub fn command(args: &[String]) -> io::Result<()> {
    if args.is_empty() || matches!(args,[flag] if flag=="--help"||flag=="-h") {
        println!("{HELP}");
        return Ok(());
    };
    let [op, name, rest @ ..] = args else {
        return Err(bad(HELP));
    };
    if op == "visitor-id" && rest.is_empty() {
        let c = exchange::visitor(name)?;
        println!("{}", c.actor);
        return Ok(());
    }
    if op == "enroll" {
        return enroll::client(name, rest);
    }
    if op == "handoff" {
        return visitor::handoff(name, rest);
    }
    if op == "approve" {
        return visitor::approve(name, rest);
    }
    let path = dir(name)?;
    if op == "link" {
        return visitor::link(&path, rest);
    }
    let (addr, role) = match (op.as_str(), rest) {
        ("init", []) => {
            private_dir()
                .recursive(true)
                .create(path.parent().unwrap())?;
            private_dir().create(&path)?;
            sync_dir(path.parent().unwrap())?;
            let pair = rcgen::generate_simple_self_signed(vec!["localhost".into()]).map_err(bad)?;
            save(&path, "key.der", &pair.signing_key.serialize_der())?;
            save(&path, "cert.der", pair.cert.der())?;
            println!("{}", path.join("cert.der").display());
            return Ok(());
        }
        ("host", [app, addr, peers @ ..]) => {
            let shared = peers.first().is_some_and(|s| s == "--shared");
            let visitors = peers.first().is_some_and(|s| s == "--visitors");
            let peers = &peers[usize::from(shared || visitors)..];
            let (pipe, peers) = match peers {
                [flag, file, rest @ ..] if visitors && flag == "--pipe" => {
                    let policy: visitor::Policy = enroll::read(Path::new(file))?;
                    policy.distinct_key(&fs::read(path.join("cert.der"))?)?;
                    (Some(policy), rest)
                }
                _ => (None, peers),
            };
            if !Path::new(app).is_dir() {
                return Err(bad("expected app directory"));
            }
            let mut entries = Vec::new();
            let mut slots = Vec::new();
            for entry in peers {
                if entry.starts_with("--") {
                    return Err(bad("expected one host mode followed by actor names"));
                }
                if let Some((name, file)) = entry.split_once('=') {
                    entries.push((actor(name)?, certificate(file)?))
                } else {
                    slots.push(actor(entry)?)
                }
            }
            (
                endpoint(addr)?,
                Role::Server {
                    app: fs::canonicalize(app)?,
                    shared,
                    visitors,
                    pipe,
                    peers: entries,
                    slots,
                },
            )
        }
        ("trust", [addr, name, file]) => (
            endpoint(addr)?,
            Role::Client {
                host: None,
                actor: actor(name)?,
                pin: certificate(file)?,
            },
        ),
        ("invite", [name, file]) => return enroll::issue(&path, name, Path::new(file), None),
        ("invite", [name, file, flag, host]) if flag == "--host" => {
            return enroll::issue(&path, name, Path::new(file), Some(host));
        }
        ("revoke-pipe", []) => {
            if !matches!(load(&path)?.role, Role::Server { pipe: Some(_), .. }) {
                return Err(bad("no assertion pipe"));
            }
            fs::File::create_new(path.join("pipe-disabled"))?.sync_all()?;
            return sync_dir(&path);
        }
        ("revoke", [name]) => {
            let _lock = enroll::lock(&path)?;
            let Role::Server { peers, slots, .. } = load(&path)?.role else {
                return Err(bad("expected server profile"));
            };
            if !peers.iter().any(|(n, _)| n == name) && !slots.contains(name) {
                return Err(bad("unknown actor"));
            }
            fs::File::create_new(marker(&path, name))?.sync_all()?;
            return sync_dir(&path);
        }
        _ => return Err(bad(HELP)),
    };
    validate(&role)?;
    identity(&path)?;
    save(
        &path,
        "profile.json",
        &serde_json::to_vec(&Profile { addr, role })?,
    )
}

#[derive(Clone)]
enum Route {
    Private(TlsConnector),
    Guest(visitor::Guest),
}
#[derive(Clone)]
pub struct Client {
    pub name: String,
    host: Option<String>,
    pub actor: String,
    pub addr: SocketAddr,
    pin: Vec<u8>,
    route: Route,
}
#[derive(Clone, Copy, Default)]
pub struct GuestJoin {
    pub profile: crate::simulator::Profile,
    pub cursor: Option<[u64; 2]>,
}
#[derive(Clone, Copy, Default)]
pub struct Handshake {
    pub edge: bool,
    pub document: bool,
}
impl Client {
    pub fn label(&self) -> &str {
        match self.route {
            Route::Guest(_) => "Guest",
            Route::Private(_) => &self.actor,
        }
    }
    pub fn load(name: &str) -> io::Result<Self> {
        if name.contains("#wss=") {
            return Self::web_guest(name);
        }
        if name.contains('#') {
            return visitor::client(name);
        }
        if name.contains(':') {
            return enroll::saved(&Authority::parse(name)?);
        }
        let path = dir(name)?;
        let Profile {
            addr,
            role:
                Role::Client {
                    host: None,
                    actor: name_on_server,
                    pin,
                },
        } = load(&path)?
        else {
            return Err(bad("expected client profile"));
        };
        let tls = auth::client_tls(&pin, Some(&identity(&path)?), ALPN)?;
        Ok(Self {
            name: name.into(),
            host: None,
            actor: actor(&name_on_server)?,
            addr,
            pin,
            route: Route::Private(Arc::new(tls).into()),
        })
    }
    async fn dial(&self, join: Option<GuestJoin>) -> io::Result<(web::Stream, Handshake)> {
        self.dial_for(join, false).await
    }
    async fn dial_for(
        &self,
        join: Option<GuestJoin>,
        bulk: bool,
    ) -> io::Result<(web::Stream, Handshake)> {
        let tcp = self.socket().await?;
        tcp.set_nodelay(true)?;
        let (mut tls, handshake) = match &self.route {
            Route::Guest(guest) => guest.dial(tcp, join, bulk).await?,
            Route::Private(connector) => {
                let tls = connector
                    .connect(
                        "localhost".try_into().unwrap(),
                        Box::new(tcp) as web::Socket,
                    )
                    .await?;
                let conn = tls.get_ref().1;
                auth::check_pin(&self.pin, conn.peer_certificates())?;
                if conn.alpn_protocol() != Some(ALPN) {
                    return Err(bad("document protocol mismatch"));
                }
                (tls, Handshake::default())
            }
        };
        // Server-selected principal, before the viewer can send even a witness.
        let mut bound = [0; 24];
        tls.read_exact(&mut bound).await?;
        if bound == [0; 24] {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "document enrollment revoked",
            ));
        }
        if bound != binding(&self.actor) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "unexpected session principal",
            ));
        }
        Ok((tls, handshake))
    }
    pub fn connect(self) -> io::Result<Connection> {
        self.connect_document(None).map(|(conn, _)| conn)
    }
    pub fn connect_document(self, join: Option<GuestJoin>) -> io::Result<(Connection, Handshake)> {
        if join.is_some() && !self.is_guest() {
            return Err(bad("only guest documents support a batched join"));
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let rt = runtime()?;
        std::thread::spawn(move || {
            rt.block_on(async move {
                let start = async {
                    let (tls, handshake) = timeout(self.dial_budget(), self.dial(join)).await??;
                    let (local, bridge, stop) = pair()?;
                    Ok::<_, io::Error>((local, bridge, stop, tls, handshake))
                }
                .await;
                match start {
                    Ok((local, bridge, stop, tls, handshake)) => {
                        if tx.send(Ok((local, handshake))).is_ok() {
                            pump(bridge, tls, stop, None).await
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                    }
                }
            })
        });
        rx.recv().map_err(bad)?
    }
}
fn runtime() -> io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}
fn binding(actor: &str) -> [u8; 24] {
    let mut buf = [0; 24];
    buf[..actor.len()].copy_from_slice(actor.as_bytes());
    buf
}
// Keep the existing blocking DOC1 reader and writer on a private socketpair.
// No loopback proxy. Stop both directions on the first EOF or cancellation.
pub struct Connection {
    pub socket: LocalSocket,
    pub stop: Arc<tokio::sync::Notify>,
}
type Stop = Arc<tokio::sync::Notify>;
#[cfg(unix)]
fn pair() -> io::Result<(Connection, Bridge, Stop)> {
    let (socket, bridge) = LocalSocket::pair()?;
    bridge.set_nonblocking(true)?;
    let stop = Arc::new(tokio::sync::Notify::new());
    Ok((
        Connection {
            socket,
            stop: stop.clone(),
        },
        tokio::net::UnixStream::from_std(bridge)?,
        stop,
    ))
}
async fn pump(
    local: Bridge,
    tls: impl tokio::io::AsyncRead + tokio::io::AsyncWrite,
    stop: Stop,
    grant: Option<Grant>,
) {
    let (mut r, mut w) = tokio::io::split(local);
    let (mut input, mut output) = tokio::io::split(tls);
    let expired = async {
        if let Some(g) = grant {
            while g.active() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        biased;
        _=stop.notified()=>{},
        _=expired=>{},
        _=tokio::io::copy(&mut r,&mut output)=>{},
        _=tokio::io::copy(&mut input,&mut w)=>{},
    }
}

#[test]
fn document_bridge_transfers_both_ways_and_wakes_on_cancel() {
    use std::io::Read;

    runtime().unwrap().block_on(async {
        let (connection, bridge, stop) = pair().unwrap();
        let (tls, mut peer) = tokio::io::duplex(64);
        let pump = tokio::spawn(pump(bridge, tls, stop, None));
        let (tx, rx) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let mut input = connection.socket;
            let mut output = input.try_clone().unwrap();
            let mut request = [0; 4];
            input.read_exact(&mut request).unwrap();
            assert_eq!(&request, b"ping");
            output.write_all(b"pong").unwrap();
            tx.send(input.read(&mut request).unwrap()).unwrap();
        });
        timeout(Duration::from_secs(5), async {
            peer.write_all(b"ping").await.unwrap();
            let mut response = [0; 4];
            peer.read_exact(&mut response).await.unwrap();
            assert_eq!(&response, b"pong");
            connection.stop.notify_one();
            pump.await.unwrap();
            assert_eq!(rx.await.unwrap(), 0);
            assert_eq!(peer.read(&mut response).await.unwrap(), 0);
        })
        .await
        .expect("document bridge stalled");
    });
}

#[derive(Clone)]
struct Member {
    name: String,
    der: Vec<u8>,
    revoked: Arc<AtomicBool>,
    marker: PathBuf,
}
impl Member {
    fn refresh(&self) {
        if self.marker.try_exists().unwrap_or(true) || !self.marker.parent().unwrap().is_dir() {
            self.revoked.store(true, Ordering::Release);
        }
    }
}
// One deadline shared by the host and the TLS pump. Both use the server's
// elapsed-time clock. An already expired admission can never be renewed.
struct Admission {
    until: u64,
    origin_period: u64,
}
impl Admission {
    fn new() -> Self {
        // The lab can shorten only the origin period. The initial admission
        // and all non-origin connections keep their normal lifetime.
        let seconds = std::env::var("KUI_DEMO_ORIGIN_LEASE_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .filter(|s| (4..=LEASE.as_secs()).contains(s))
            .unwrap_or(LEASE.as_secs());
        Self {
            until: now().saturating_add(LEASE.as_millis() as u64),
            origin_period: seconds * 1000,
        }
    }
    fn renew(&mut self, at: u64) -> io::Result<bool> {
        if self.until <= at {
            return Err(bad("origin admission expired"));
        }
        let due = self.until - at <= self.origin_period / 2;
        if due || self.until - at > self.origin_period {
            // The first probe can shorten a lab admission. Only extensions
            // count as renewals. Probes never accumulate future credit.
            self.until = at.saturating_add(self.origin_period);
        }
        Ok(due)
    }
}
#[derive(Clone)]
pub struct Grant {
    bulk: bool,
    site: Option<Arc<visitor::Site>>,
    member: Member,
    admission: Arc<Mutex<Admission>>,
}
impl Grant {
    pub fn bulk(&self) -> bool {
        self.bulk
    }
    pub fn actor(&self) -> &str {
        &self.member.name
    }
    pub fn active(&self) -> bool {
        self.admission
            .lock()
            .is_ok_and(|lease| now() < lease.until && !self.member.revoked.load(Ordering::Acquire))
    }
    /// Called only on a parent probe over this visitor's admitted TLS stream.
    /// No identity, account, expiry or new credential comes from the probe.
    /// Pending interactions and account approvals have separate lifetimes.
    pub fn renew_origin(&self) -> io::Result<bool> {
        if !self.visitor() {
            return Err(bad("expected a visitor origin"));
        }
        // Visitor members are connection-local, outside the device registry.
        // Repeat the same visitors-disabled and profile checks as admission.
        self.member.refresh();
        let mut lease = self
            .admission
            .lock()
            .map_err(|_| bad("invalid admission"))?;
        if self.member.revoked.load(Ordering::Acquire) {
            return Err(bad("visitor admission revoked"));
        }
        lease.renew(now())
    }
}
#[test]
fn origin_renewal_only_extends_a_live_admission_at_half_life() {
    let mut lease = Admission {
        until: 900_000,
        origin_period: 6_000,
    };
    assert!(!lease.renew(100).unwrap());
    assert_eq!(lease.until, 6_100);
    assert!(!lease.renew(3_099).unwrap());
    assert!(lease.renew(3_100).unwrap());
    assert_eq!(lease.until, 9_100);
    assert!(!lease.renew(3_100).unwrap());
    assert_eq!(lease.until, 9_100);
    assert!(lease.renew(9_100).is_err());
    assert!(lease.renew(10_000).is_err());
    assert_eq!(lease.until, 9_100);
}

#[test]
fn visitor_renewal_is_connection_scoped_and_revocation_is_sticky() {
    let tmp = tempfile::tempdir().unwrap();
    let host = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let cert = host.cert.der().to_vec();
    fs::write(tmp.path().join("cert.der"), &cert).unwrap();
    let id = auth::Identity::from_parts(cert, host.signing_key.serialize_der()).unwrap();
    let marker = tmp.path().join("visitors-disabled");
    let mut grant = Grant {
        bulk: false,
        site: None,
        member: Member {
            name: "visitor".into(),
            der: Vec::new(),
            revoked: Arc::default(),
            marker: marker.clone(),
        },
        admission: Arc::new(Mutex::new(Admission {
            until: now() + 60_000,
            origin_period: 900_000,
        })),
    };
    let original = grant.admission.lock().unwrap().until;
    assert!(grant.renew_origin().is_err());
    assert_eq!(grant.admission.lock().unwrap().until, original);
    grant.site = Some(Arc::new(
        visitor::Site::new(tmp.path(), &id, vec!["Alice".into()], None).unwrap(),
    ));
    let pump = grant.clone();
    assert!(grant.renew_origin().unwrap());
    assert!(pump.admission.lock().unwrap().until > original);
    fs::File::create_new(&marker).unwrap();
    assert!(grant.renew_origin().is_err());
    fs::remove_file(marker).unwrap();
    assert!(!pump.active());
    assert!(grant.renew_origin().is_err());
}

struct Pending {
    local: Connection,
    grant: Grant,
    ready: tokio::sync::oneshot::Sender<()>,
}
pub struct Listener {
    pub visitors: bool,
    rx: mpsc::Receiver<Pending>,
    pub shared: bool,
    _stop: tokio::sync::oneshot::Sender<()>,
}
/// Resolve profile paths and credentials before app setup. Start network
/// threads only after the runner has finished changing its environment.
pub struct Prepared {
    addr: SocketAddr,
    name: String,
    shared: bool,
    registry: Arc<enroll::Registry>,
}
impl Prepared {
    pub fn load(name: &str, app: &Path) -> io::Result<Self> {
        let path = dir(name)?;
        let Profile {
            addr,
            role:
                Role::Server {
                    app: expected,
                    shared,
                    visitors,
                    pipe,
                    peers,
                    slots,
                },
        } = load(&path)?
        else {
            return Err(bad("expected server profile"));
        };
        if expected != fs::canonicalize(app)? {
            return Err(bad("session belongs to another app"));
        }
        let registry = Arc::new(enroll::Registry::new(path, slots, peers, visitors, pipe)?);
        Ok(Self {
            addr,
            name: name.into(),
            shared,
            registry,
        })
    }
}
impl Listener {
    pub fn bind(prepared: Prepared) -> io::Result<Self> {
        let Prepared {
            addr,
            name,
            shared,
            registry,
        } = prepared;
        let visitors = registry.site.is_some();
        let rt = runtime()?;
        let tcp = std::net::TcpListener::bind(addr)?;
        tcp.set_nonblocking(true)?;
        let listener = {
            let _guard = rt.enter();
            tokio::net::TcpListener::from_std(tcp)?
        };
        let (tx, rx) = mpsc::sync_channel(8);
        let (stop, mut end) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            rt.block_on(async move {
                let slots = Arc::new(tokio::sync::Semaphore::new(16));
                let mut poll = tokio::time::interval(Duration::from_millis(200));
                loop {
                    let incoming = tokio::select! {
                        _ = &mut end => break,
                        _ = poll.tick() => {
                            registry.refresh();
                            continue;
                        }
                        result = listener.accept() => result,
                    };
                    let (tcp, _) = match incoming {
                        Ok(pair) => pair,
                        Err(e) => {
                            eprintln!("kui serve: accept: {e}");
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            continue;
                        }
                    };
                    let Ok(slot) = slots.clone().try_acquire_owned() else {
                        continue;
                    };
                    let (registry, tx) = (registry.clone(), tx.clone());
                    tokio::spawn(async move {
                        let _slot = slot;
                        if let Ok(Ok((local, stream, stop, grant))) =
                            timeout(WAIT, admit(tcp, registry, tx)).await
                        {
                            pump(local, stream, stop, Some(grant)).await;
                        }
                    });
                }
            })
        });
        eprintln!("kui serve: {addr} · authenticated document · {name}");
        Ok(Self {
            visitors,
            rx,
            shared,
            _stop: stop,
        })
    }
    pub fn accept(&self, busy: impl Fn(&Grant) -> bool) -> io::Result<(Connection, Grant)> {
        let p = self.rx.try_recv().map_err(|e| match e {
            mpsc::TryRecvError::Empty => io::Error::from(io::ErrorKind::WouldBlock),
            mpsc::TryRecvError::Disconnected => bad("session listener stopped"),
        })?;
        if !p.grant.active() || busy(&p.grant) || p.ready.send(()).is_err() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok((p.local, p.grant))
    }
}
async fn admit(
    tcp: tokio::net::TcpStream,
    registry: Arc<enroll::Registry>,
    tx: mpsc::SyncSender<Pending>,
) -> io::Result<(
    Bridge,
    tokio_rustls::server::TlsStream<tokio::net::TcpStream>,
    Stop,
    Grant,
)> {
    tcp.set_nodelay(true)?;
    let (mut stream, member, site) = if let Some(site) = registry.site.clone() {
        let mut byte = [0];
        if tcp.peek(&mut byte).await? == 1 && byte[0] == b'K' {
            let (stream, member) = site.accept(tcp).await?;
            (stream, member, Some(site))
        } else {
            // Visitor sites accept private enrollment and approval only.
            registry.accept(tcp).await?;
            return Err(bad("expected visitor protocol"));
        }
    } else {
        let (stream, members) = registry.accept(tcp).await?;
        let conn = stream.get_ref().1;
        if conn.alpn_protocol() != Some(ALPN) {
            return Err(bad("document protocol mismatch"));
        }
        let member = members
            .iter()
            .find(|m| auth::check_pin(&m.der, conn.peer_certificates()).is_ok())
            .ok_or_else(|| bad("unknown device"))?
            .clone();
        (stream, member, None)
    };
    member.refresh();
    let grant = Grant {
        bulk: site.is_some() && stream.get_ref().1.alpn_protocol() == Some(visitor::BULK),
        site,
        member: member.clone(),
        admission: Arc::new(Mutex::new(Admission::new())),
    };
    if !grant.active() {
        stream.write_all(&[0; 24]).await?;
        stream.shutdown().await?;
        return Err(bad("session revoked"));
    }
    let (local, bridge, stop) = pair()?;
    let (ready, accepted) = tokio::sync::oneshot::channel();
    tx.try_send(Pending {
        local,
        grant: grant.clone(),
        ready,
    })
    .map_err(bad)?;
    accepted.await.map_err(bad)?;
    if !grant.active() {
        return Err(bad("session ended"));
    }
    stream.write_all(&binding(&member.name)).await?;
    stream.flush().await?;
    Ok((bridge, stream, stop, grant))
}
