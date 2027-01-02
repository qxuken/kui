//! A visitor owns a workspace, never an account. A separate authenticated
//! connection can issue a short-lived assertion for one application scope.
#[path = "visitor/pipe.rs"]
mod pipe;
use super::*;
pub(super) use pipe::{ASSERT, Policy, handoff};
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Mutex};

const BANNER: &[u8; 8] = b"KUI-PUB1";
pub(super) const BULK: &[u8] = b"kui-bulk/1";
const BROWSE: &[u8] = b"kui-visitor/1";
pub(super) const APPROVE: &[u8] = b"kui-approval/1";
const SIGNIN: &str = "sign-in";
const DEVICE: &str = "enrolled-device/1";
const OPERATOR: &str = "operator/1";
const TTL: u64 = 300_000;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub(super) fn fingerprint(data: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, data).as_ref())
}
fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| bad("random unavailable"))?;
    Ok(bytes)
}
fn visitor_id(token: &[u8; 32]) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    format!(
        "g{}",
        URL_SAFE_NO_PAD.encode(&digest::digest(&digest::SHA256, token).as_ref()[..16])
    )
}
pub(super) fn parse(name: &str) -> io::Result<(Authority, &str)> {
    let (host, pin) = name
        .split_once("#sha256=")
        .ok_or_else(|| bad("expected public server link"))?;
    validate_pin(pin)?;
    Ok((Authority::parse(host)?, pin))
}
pub(super) fn validate_pin(pin: &str) -> io::Result<()> {
    if pin.len() != 64
        || !pin
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    {
        return Err(bad("invalid server fingerprint"));
    }
    Ok(())
}
pub(super) fn address(addr: SocketAddr, dns: Option<&str>, cert: &[u8]) -> io::Result<String> {
    let host = match dns {
        None => addr.to_string(),
        Some(h) => match Authority::parse(&format!("{h}:{}", addr.port()))? {
            Authority::Dns(host, port) if addr.ip().is_loopback() == (host == "localhost") => {
                format!("{host}:{port}")
            }
            _ => return Err(bad("expected localhost for loopback or a DNS name for LAN")),
        },
    };
    Ok(format!("kui://{host}#sha256={}", fingerprint(cert)))
}
pub(super) fn link(path: &Path, args: &[String]) -> io::Result<()> {
    let Profile {
        addr,
        role: Role::Server {
            visitors: true,
            pipe,
            ..
        },
    } = load(path)?
    else {
        return Err(bad("expected visitor host"));
    };
    if let [flag, host] = args
        && flag == "--wss"
    {
        if !pipe.as_ref().is_some_and(Policy::public_browser) {
            return Err(bad(
                "public links require browser-only delegation and an HTTPS issuer",
            ));
        }
        let pin = fingerprint(&fs::read(path.join("cert.der"))?);
        let (dns, _) = web::parse(&format!("{host}:443#wss={pin}"))?;
        println!("kui://{dns}:443#wss={pin}");
        return Ok(());
    }
    if args.len() > 1 {
        return Err(bad(HELP));
    }
    println!(
        "{}",
        address(
            addr,
            args.first().map(String::as_str),
            &fs::read(path.join("cert.der"))?
        )?
    );
    Ok(())
}
// One cache per loaded visitor, shared only by clones for reconnect.
// TLS tickets are never persisted or used as authorization.
#[derive(Default)]
struct Tickets {
    edge: std::sync::OnceLock<TlsConnector>,
    document: std::sync::OnceLock<TlsConnector>,
}
#[derive(Clone)]
pub(super) struct Guest {
    tickets: Arc<Tickets>,
    origin: Option<Arc<Mutex<Option<Arc<origin::Origin>>>>>,
    target: String,
    workspace: bool,
    pin: String,
    web: Option<String>,
    portal: Option<String>,
    token: [u8; 32],
}
#[cfg(test)]
pub(super) fn test_guest(addr: SocketAddr) -> Client {
    Client {
        name: addr.to_string(),
        host: None,
        addr,
        actor: visitor_id(&[0; 32]),
        pin: Vec::new(),
        route: Route::Guest(Guest {
            tickets: Arc::default(),
            origin: None,
            target: String::new(),
            workspace: false,
            pin: String::new(),
            web: None,
            portal: None,
            token: [0; 32],
        }),
    }
}
pub(super) fn client(name: &str) -> io::Result<Client> {
    let (authority, pin) = parse(name)?;
    guest(authority, pin, None)
}
impl Client {
    pub(super) fn web_guest(name: &str) -> io::Result<Self> {
        let (host, pin) = web::parse(name)?;
        let mut client = guest(Authority::Dns(host.clone(), 443), pin, Some(host.clone()))?;
        // Optional operator DNS override. SNI, certificate, pin and port stay fixed.
        if let Ok(record) = std::env::var("KUI_PUBLIC_RESOLVE")
            && let Some((dns, ip)) = record.split_once('=')
            && dns == host
        {
            let ip = ip.parse::<std::net::Ipv4Addr>().map_err(bad)?;
            let addr = SocketAddr::from((ip, 443));
            if !web::public(addr) {
                return Err(bad("expected public IPv4"));
            }
            client.addr = addr;
        }
        Ok(client)
    }
    // A public client must also finish HTTPS and the WebSocket upgrade.
    // The server still limits its own admission to WAIT.
    pub(super) fn dial_budget(&self) -> Duration {
        if matches!(&self.route, Route::Guest(g) if g.web.is_some()) {
            WAIT * 2
        } else {
            WAIT
        }
    }
    pub(super) async fn socket(&self) -> io::Result<tokio::net::TcpStream> {
        if let Route::Guest(g) = &self.route
            && let Some(host) = &g.web
        {
            if web::public(self.addr) {
                return tokio::net::TcpStream::connect(self.addr).await;
            }
            let addrs = authority::lookup(host, self.addr, true).await?;
            return web::dial(&addrs).await;
        }
        let addr = authority::resolve(self.host.as_deref(), self.addr).await?;
        tokio::net::TcpStream::connect(addr).await
    }
}
fn guest(authority: Authority, pin: &str, web: Option<String>) -> io::Result<Client> {
    let namespace = if web.is_some() { "wss=" } else { "" };
    let id = fingerprint(format!("{}#{namespace}{pin}", authority.name()).as_bytes());
    let dir = root()?.join(".visitors").join(id);
    enroll::durable_dir(&dir)?;
    let file = dir.join("key.der");
    if !file.try_exists()?
        && let Err(e) = save(&dir, "key.der", &random::<32>()?)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e);
    }
    let token = private_bytes(&dir)?
        .try_into()
        .map_err(|_| bad("invalid visitor key"))?;
    // An unspecified address selects the LAN resolver class only.
    // The socket always uses an eligible DNS answer for named hosts.
    let (host, addr) = match &authority {
        Authority::Numeric(a) => (None, *a),
        Authority::Dns(h, p) => (
            Some(h.clone()),
            SocketAddr::from((
                if h == "localhost" {
                    [127, 0, 0, 1]
                } else {
                    [0, 0, 0, 0]
                },
                *p,
            )),
        ),
    };
    Ok(Client {
        name: authority.name(),
        host,
        addr,
        actor: visitor_id(&token),
        pin: Vec::new(),
        route: Route::Guest(Guest {
            tickets: Arc::default(),
            origin: None,
            target: String::new(),
            workspace: false,
            pin: pin.into(),
            portal: match &web {
                Some(host) => Some(format!("https://{host}")),
                None => pipe::portal(&authority, pin).ok(),
            },
            web,
            token,
        }),
    })
}
impl Client {
    pub fn select_document(&mut self, name: &str) -> io::Result<()> {
        let Route::Guest(g) = &mut self.route else {
            return Err(bad("expected guest origin"));
        };
        if !(1..=24).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(bad("bad document name"));
        }
        g.target = format!("doc/{name}");
        g.origin.get_or_insert_with(Arc::default);
        Ok(())
    }
    pub fn select_workspace(&mut self, name: &str) -> io::Result<()> {
        self.select_document(name)?;
        if let Route::Guest(g) = &mut self.route {
            g.workspace = true;
        }
        Ok(())
    }

    // An Origin can own this dialer without retaining its own pool.
    pub(super) fn detached(&self) -> Self {
        let mut client = self.clone();
        if let Route::Guest(g) = &mut client.route {
            g.origin = None;
        }
        client
    }

    // UI callers must never block on the lock held by a concurrent dial.
    pub fn workspace_origin(&self) -> io::Result<Arc<origin::Origin>> {
        let Route::Guest(g) = &self.route else {
            return Err(bad("expected guest origin"));
        };
        g.origin
            .as_ref()
            .and_then(|o| o.try_lock().ok())
            .and_then(|o| o.clone())
            .filter(|o| !o.closed())
            .ok_or_else(|| bad("workspace disconnected"))
    }

    pub fn open_selected(&self, join: GuestJoin) -> io::Result<Option<(Connection, Handshake)>> {
        let Route::Guest(g) = &self.route else {
            return Ok(None);
        };
        let Some(shared) = &g.origin else {
            return Ok(None);
        };
        let mut slot = shared.lock().map_err(|_| bad("origin closed"))?;
        if slot.as_ref().is_none_or(|o| o.closed()) {
            *slot = Some(Arc::new(origin::Origin::connect(
                self,
                if g.workspace {
                    join.profile
                } else {
                    Default::default()
                },
            )?));
        }
        let origin = slot.as_ref().unwrap().clone();
        drop(slot);
        // A workspace shapes the whole origin. A single window shapes
        // subsequent DOC1 traffic in Link and delays the open separately.
        if !g.workspace {
            runtime()?.block_on(enroll::delay(join.profile, 96));
        }
        origin
            .open(&g.target, join.cursor)
            .map(|c| Some((c, origin.handshake)))
    }

    pub fn is_guest(&self) -> bool {
        matches!(self.route, Route::Guest(_))
    }
    pub fn device_label(&self) -> Option<String> {
        let Route::Guest(g) = &self.route else {
            return None;
        };
        if g.web.is_some() {
            return None;
        }
        let saved = enroll::saved(&Authority::parse(&self.name).ok()?).ok()?;
        (fingerprint(&saved.pin) == g.pin).then_some(saved.actor)
    }
    pub fn sign_in(&self, code: &str, account: &str) -> io::Result<()> {
        let Route::Guest(g) = &self.route else {
            return Err(bad("expected visitor"));
        };
        if g.web.is_some() {
            return Err(bad("browser only"));
        }
        approve_as(
            &format!("kui://{}#sha256={}", self.name, g.pin),
            &[code.into()],
            Some((account, g.token)),
        )
    }
}
impl Guest {
    pub(super) async fn dial(
        &self,
        tcp: tokio::net::TcpStream,
        join: Option<GuestJoin>,
        bulk: bool,
    ) -> io::Result<(web::Stream, Handshake)> {
        let (mut tls, edge) = self.open(tcp, if bulk { BULK } else { BROWSE }).await?;
        let document = tls.get_ref().1.handshake_kind() == Some(rustls::HandshakeKind::Resumed);
        let mut start = self.token.to_vec();
        if let Some(GuestJoin { profile, cursor }) = join {
            // Only the canonical, read-only Join for this token can be batched.
            // No witness, actions, or buffered operations before the binding.
            let mut join = json!({"client":visitor_id(&self.token)});
            if let Some(cursor) = cursor {
                join["cursor"] = json!(cursor);
            }
            let request = serde_json::to_vec(&json!({"Join":join})).map_err(bad)?;
            enroll::delay(profile, request.len() + 4).await;
            start.extend_from_slice(b"KUI-DOC1");
            start.extend_from_slice(&(request.len() as u32).to_le_bytes());
            start.extend_from_slice(&request);
        }
        tls.write_all(&start).await?;
        tls.flush().await?;
        Ok((tls, Handshake { edge, document }))
    }
    async fn open(
        &self,
        tcp: tokio::net::TcpStream,
        protocol: &[u8],
    ) -> io::Result<(web::Stream, bool)> {
        let (mut tcp, edge): (web::Socket, bool) = if let Some(host) = &self.web {
            web::open(host, &self.pin, tcp, &self.tickets.edge).await?
        } else {
            let mut tcp = tcp;
            tcp.write_all(BANNER).await?;
            (Box::new(tcp), false)
        };
        // This public certificate preface has no authority. Only the
        // fingerprint from the approved link can select the TLS trust root.
        let n = tcp.read_u16().await? as usize;
        if !(1..=2048).contains(&n) {
            return Err(bad("invalid public certificate"));
        }
        let mut cert = vec![0; n];
        tcp.read_exact(&mut cert).await?;
        if fingerprint(&cert) != self.pin {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "server fingerprint differs",
            ));
        }
        let connector = if protocol == BROWSE {
            let slot = &self.tickets.document;
            if slot.get().is_none() {
                let mut config = auth::client_tls(&cert, None, protocol)?;
                config.resumption = rustls::client::Resumption::in_memory_sessions(1);
                let _ = slot.set(TlsConnector::from(Arc::new(config)));
            }
            slot.get().unwrap().clone()
        } else {
            TlsConnector::from(Arc::new(auth::client_tls(&cert, None, protocol)?))
        };
        let tls = connector
            .connect("localhost".try_into().unwrap(), tcp)
            .await?;
        auth::check_pin(&cert, tls.get_ref().1.peer_certificates())?;
        if tls.get_ref().1.alpn_protocol() != Some(protocol) {
            return Err(bad("expected visitor protocol"));
        }
        Ok((tls, edge))
    }
}

struct Request {
    code: String,
    method: &'static str,
    scope: String,
    until: u64,
    account: Option<String>,
    proof: Option<pipe::Proof>,
}
#[derive(Default)]
struct Pending(HashMap<String, Request>);
impl Pending {
    fn available(&mut self, id: &str, time: u64) -> bool {
        self.0.retain(|_, r| r.until > time);
        self.0.len() < 64 || self.0.contains_key(id)
    }
    fn begin(&mut self, id: &str, method: &str, scope: &str, time: u64) -> io::Result<()> {
        let method = match method {
            SIGNIN => SIGNIN,
            DEVICE => DEVICE,
            OPERATOR => OPERATOR,
            _ => return Err(bad("unsupported authentication method")),
        };
        if scope.is_empty() || scope.len() > 128 {
            return Err(bad("invalid authorization scope"));
        }
        // The next projection reports capacity, including a race between
        // offering a method and the user selecting it.
        if !self.available(id, time) {
            return Ok(());
        }
        let code = hex(&random::<6>()?);
        if self.0.values().any(|r| r.code == code) {
            return Err(bad("retry authorization"));
        }
        self.0.insert(
            id.into(),
            Request {
                code,
                method,
                scope: scope.into(),
                until: time + TTL,
                account: None,
                proof: None,
            },
        );
        Ok(())
    }
    fn approve(
        &mut self,
        code: &str,
        method: &'static str,
        account: &str,
        visitor: [u8; 24],
        time: u64,
    ) -> bool {
        let Some((_, r)) = self.0.iter_mut().find(|(id, r)| {
            (method == OPERATOR || binding(id) == visitor)
                && r.code == code
                && (r.method == method || r.method == SIGNIN)
                && r.account.is_none()
                && time < r.until
        }) else {
            return false;
        };
        r.method = method;
        r.proof = None;
        r.account = Some(account.into());
        r.until = time + TTL;
        true
    }
}
pub(super) struct Site {
    path: PathBuf,
    cert: Vec<u8>,
    tls: Arc<rustls::ServerConfig>,
    actors: Vec<String>,
    devices: Mutex<Vec<String>>,
    pending: Mutex<Pending>,
    pipe: Option<(Policy, Arc<rustls::ServerConfig>)>,
}
impl Site {
    pub(super) fn new(
        path: &Path,
        id: &auth::Identity,
        actors: Vec<String>,
        policy: Option<Policy>,
    ) -> io::Result<Self> {
        let cert = fs::read(path.join("cert.der"))?;
        let mut tls = auth::pairing_tls(id, BROWSE)?;
        tls.alpn_protocols.push(BULK.to_vec());
        // Stateful TLS 1.3 resumption, scoped to the lifetime of this site.
        // Every handshake still presents a visitor token and checks the grant.
        tls.session_storage = rustls::server::ServerSessionMemoryCache::new(64);
        tls.send_tls13_tickets = 1;
        let pipe = if let Some(p) = policy {
            tls.alpn_protocols.push(p.protocol().to_vec());
            let cfg = p.server(id, &cert)?;
            Some((p, cfg))
        } else {
            None
        };
        Ok(Self {
            path: path.into(),
            cert,
            pipe,
            tls: Arc::new(tls),
            actors,
            devices: Mutex::default(),
            pending: Mutex::default(),
        })
    }
    pub(super) fn delegated(&self) -> bool {
        self.pipe.is_some()
    }
    pub(super) async fn accept(
        &self,
        mut tcp: tokio::net::TcpStream,
    ) -> io::Result<(
        tokio_rustls::server::TlsStream<tokio::net::TcpStream>,
        Member,
    )> {
        let mut preamble = [0; 8];
        tcp.read_exact(&mut preamble).await?;
        if &preamble != BANNER {
            return Err(bad("bad visitor preface"));
        }
        tcp.write_u16(self.cert.len().try_into().map_err(bad)?)
            .await?;
        tcp.write_all(&self.cert).await?;
        let mut tls = tokio_rustls::TlsAcceptor::from(self.tls.clone())
            .accept(tcp)
            .await?;
        let handoff = self
            .pipe
            .as_ref()
            .is_some_and(|(policy, _)| tls.get_ref().1.alpn_protocol() == Some(policy.protocol()));
        if !handoff && !matches!(tls.get_ref().1.alpn_protocol(), Some(BROWSE | BULK)) {
            return Err(bad("visitor protocol mismatch"));
        }
        let mut token = [0; 32];
        tls.read_exact(&mut token).await?;
        if handoff {
            self.issue(&mut tls, &visitor_id(&token)).await?;
            return Err(bad("end of handoff"));
        }
        Ok((
            tls,
            Member {
                name: visitor_id(&token),
                der: Vec::new(),
                revoked: Arc::default(),
                marker: self.path.join("visitors-disabled"),
            },
        ))
    }
    pub(super) fn enrolled(&self, members: &[Member]) {
        *self.devices.lock().unwrap() = members.iter().map(|m| m.name.clone()).collect();
    }
    fn methods(&self) -> Vec<&'static str> {
        let mut methods = Vec::new();
        if self.devices.lock().unwrap().iter().any(|a| self.allowed(a)) {
            methods.push(DEVICE);
        }
        if self.operator_available() {
            methods.push(OPERATOR);
        }
        methods
    }
    fn allowed(&self, actor: &str) -> bool {
        self.actors.iter().any(|a| a == actor)
            && !marker(&self.path, actor).try_exists().unwrap_or(true)
    }
    pub(super) async fn verify(
        &self,
        hello: tokio_rustls::StartHandshake<tokio::net::TcpStream>,
        id: &auth::Identity,
        members: Arc<Vec<Member>>,
    ) -> io::Result<()> {
        let mut roots = rustls::RootCertStore::empty();
        if !self.delegated() {
            roots.add(self.cert.clone().into()).map_err(bad)?;
        }
        for der in members.iter().map(|m| &m.der) {
            roots.add(der.clone().into()).map_err(bad)?;
        }
        let mut config = auth::server_tls(id, auth::client_verifier(roots)?)?;
        config.alpn_protocols = vec![APPROVE.to_vec()];
        let mut tls = hello.into_stream(Arc::new(config)).await?;
        let mut code = [0; 12];
        let mut requested = [0; 24];
        tls.read_exact(&mut code).await?;
        tls.read_exact(&mut requested).await?;
        let mut visitor = [0; 32];
        tls.read_exact(&mut visitor).await?;
        let peer = tls.get_ref().1.peer_certificates();
        // The host operator signs with the host key. A device can speak
        // only for its own enrolled actor, regardless of payload.
        let (method, actor) = if !self.delegated() && auth::check_pin(&self.cert, peer).is_ok() {
            let name = self
                .actors
                .iter()
                .find(|n| binding(n) == requested)
                .ok_or_else(|| bad("unknown account"))?;
            (OPERATOR, name)
        } else {
            let m = members
                .iter()
                .find(|m| auth::check_pin(&m.der, peer).is_ok() && requested == binding(&m.name))
                .ok_or_else(|| bad("unknown device"))?;
            (DEVICE, &m.name)
        };
        let ok = self.allowed(actor)
            && self.pending.lock().unwrap().approve(
                std::str::from_utf8(&code).map_err(bad)?,
                method,
                actor,
                binding(&visitor_id(&visitor)),
                now(),
            );
        tls.write_u8(u8::from(ok)).await?;
        tls.shutdown().await
    }
}

impl Grant {
    pub fn visitor(&self) -> bool {
        self.site.is_some()
    }
    pub fn context(&self) -> io::Result<Value> {
        let site = self
            .site
            .as_ref()
            .ok_or_else(|| bad("no visitor context"))?;
        let mut state = site.pending.lock().unwrap();
        let methods = site.methods();
        let busy = !state.available(self.actor(), now());
        let mut ctx = json!({"visitor":self.actor(),"can_sign_in":!methods.is_empty(),"methods":methods,"busy":busy});
        if let Some(r) = state.0.get(self.actor()) {
            if (r.method == SIGNIN && methods.is_empty())
                || (r.method != SIGNIN && !methods.contains(&r.method))
                || r.account.as_ref().is_some_and(|a| !site.allowed(a))
            {
                state.0.remove(self.actor());
            } else if let Some(account) = &r.account {
                ctx["grant"] =
                    json!({"account":account,"scope":r.scope,"method":r.method,"proof":r.code});
            } else {
                // An explicit legacy operator request can only be fulfilled
                // by the delegated browser on a Desktop site. Never broaden
                // an explicit request to the other available methods.
                if r.method == SIGNIN || (r.method == OPERATOR && site.delegated()) {
                    let mut offers: Vec<_> = methods
                        .iter()
                        .filter(|m| r.method == SIGNIN || **m == r.method)
                        .map(|m| {
                            if *m == OPERATOR
                                && let Some((policy, _)) = &site.pipe
                            {
                                policy.offer()
                            } else {
                                *m
                            }
                        })
                        .collect();
                    if offers.contains(&"browser/2") {
                        offers.push("browser-channel/1");
                    }
                    ctx["interaction"] = json!({"kind":"sign-in","id":r.code,"offers":offers});
                }
                ctx["pending"] = json!({"code":r.code,"scope":r.scope,"method":r.method});
            }
        }
        Ok(ctx)
    }
    pub fn request(&self, method: &str, scope: &str) -> io::Result<()> {
        let site = self
            .site
            .as_ref()
            .ok_or_else(|| bad("no visitor context"))?;
        let mut state = site.pending.lock().unwrap();
        if method == "cancel" {
            state.0.remove(self.actor());
            return Ok(());
        }
        let offers = site.methods();
        if offers.is_empty() || (method != SIGNIN && !offers.contains(&method)) {
            return Ok(());
        }
        state.begin(self.actor(), method, scope, now())
    }
}

pub(super) fn approve(name: &str, args: &[String]) -> io::Result<()> {
    approve_as(name, args, None)
}

fn approve_as(
    name: &str,
    args: &[String],
    expected_device: Option<(&str, [u8; 32])>,
) -> io::Result<()> {
    let (args, level) = match args {
        [_, _] if name.contains("://") => args.split_at(1),
        _ => (args, &[][..]),
    };
    let link = enroll::profile(level)?;
    let (host, addr, pin, config, account, visitor, code) = match args {
        [code, who] => {
            let path = dir(name)?;
            let Profile {
                addr,
                role: Role::Server { visitors: true, .. },
            } = load(&path)?
            else {
                return Err(bad("expected visitor host"));
            };
            let pin = fs::read(path.join("cert.der"))?;
            let cfg = auth::client_tls(&pin, Some(&identity(&path)?), APPROVE)?;
            (None, addr, pin, cfg, actor(who)?, [0; 32], code)
        }
        [code] => {
            let url = desktop_url(name).map_err(bad)?;
            let name = &url[6..];
            let (authority, expected) = parse(name)?;
            let c = enroll::saved(&authority)?;
            if fingerprint(&c.pin) != expected {
                return Err(bad("approval server differs"));
            }
            // Prove possession of the guest credential as well as the
            // device key. An actor label alone is public.
            let visitor = if let Some((account, token)) = expected_device {
                if c.actor != account {
                    return Err(bad("device changed"));
                }
                token
            } else {
                let Route::Guest(guest) = client(name)?.route else {
                    unreachable!()
                };
                guest.token
            };
            let Route::Private(tls) = c.route else {
                return Err(bad(HELP));
            };
            let mut cfg = tls.config().as_ref().clone();
            cfg.alpn_protocols = vec![APPROVE.to_vec()];
            (c.host, c.addr, c.pin, cfg, c.actor, visitor, code)
        }
        _ => return Err(bad(HELP)),
    };
    if code.len() != 12 || !code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad("expected 12 hex characters"));
    }
    runtime()?.block_on(async {
        timeout(WAIT, async {
            let target = authority::resolve(host.as_deref(), addr).await?;
            let tcp = tokio::net::TcpStream::connect(target).await?;
            let mut tls = TlsConnector::from(Arc::new(config))
                .connect("localhost".try_into().unwrap(), tcp)
                .await?;
            auth::check_pin(&pin, tls.get_ref().1.peer_certificates())?;
            if tls.get_ref().1.alpn_protocol() != Some(APPROVE) {
                return Err(bad("approval not supported"));
            }
            enroll::delay(link, 12 + 24 + 32).await;
            tls.write_all(code.to_ascii_lowercase().as_bytes()).await?;
            tls.write_all(&binding(&account)).await?;
            tls.write_all(&visitor).await?;
            tls.flush().await?;
            let status = tls.read_u8().await?;
            enroll::delay(link, 1).await;
            if status != 1 {
                return Err(bad("approval expired or declined"));
            }
            Ok(())
        })
        .await?
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_broker_keeps_live_requests_and_recovers_capacity() {
        let mut p = Pending::default();
        for i in 0..64 {
            p.begin(&i.to_string(), OPERATOR, "quote", 0).unwrap();
        }
        assert!(p.available("0", 1));
        assert!(!p.available("new", 1));
        p.begin("new", DEVICE, "quote", 1).unwrap();
        assert!(!p.0.contains_key("new"));
        assert!(p.available("new", TTL));
    }
    #[test]
    fn only_selected_proof_can_complete_one_live_request() {
        let mut p = Pending::default();
        assert!(p.begin("v", "unknown/2", "one", 0).is_err());
        p.begin("v", DEVICE, "one", 0).unwrap();
        let code = p.0["v"].code.clone();
        assert!(!p.approve(&code, OPERATOR, "Bob", [0; 24], 1));
        assert!(!p.approve(&code, DEVICE, "Bob", binding("other"), 1));
        assert!(!p.approve(&code, DEVICE, "Bob", binding("v"), TTL));
        p.begin("v", OPERATOR, "two", 2).unwrap();
        assert!(!p.approve(&code, DEVICE, "Alice", binding("v"), 3));
        let code = p.0["v"].code.clone();
        assert!(p.approve(&code, OPERATOR, "Bob", [0; 24], 4));
        assert!(!p.approve(&code, OPERATOR, "Alice", [0; 24], 5));
        assert_eq!(p.0["v"].account.as_deref(), Some("Bob"));
    }
}
