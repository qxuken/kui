//! Local enrollment is an application decision. A built-in session is a
//! time-bounded subset of sources bound to the exact mTLS client leaf.
//! The TLS private key stays in a native userdata, never in a watch frame.
use super::*;
use rustls::{
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    server::{WebPkiClientVerifier, danger::ClientCertVerifier},
};

pub(super) const FLEET: &[u8] = b"kui-watch/2-mtls";
const PROTOCOL: &[u8] = b"kui-watch/1-mtls";
const BASIC: &[u8] = b"kui-watch/1";
pub(super) const MAX_SESSION_MS: u64 = 900_000;
const MAX_PEERS: usize = 8;

#[derive(Clone)]
pub(crate) struct Identity {
    cert: CertificateDer<'static>,
    signer: Arc<rustls::sign::SingleCertAndKey>,
}
impl Identity {
    fn new() -> io::Result<Self> {
        let pair = rcgen::generate_simple_self_signed(vec!["localhost".into()]).map_err(invalid)?;
        let cert = pair.cert.der().clone();
        Self::from_parts(cert.to_vec(), pair.signing_key.serialize_der())
    }
    pub(crate) fn from_parts(cert: Vec<u8>, key: Vec<u8>) -> io::Result<Self> {
        let cert = CertificateDer::from(cert);
        let signing = rustls::sign::CertifiedKey::from_der(
            vec![cert.clone()],
            PrivatePkcs8KeyDer::from(key).into(),
            &provider(),
        )
        .map_err(invalid)?;
        Ok(Self {
            cert,
            signer: Arc::new(signing.into()),
        })
    }
}
impl UserData for Identity {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("certificate", |lua, this, ()| {
            lua.create_string(this.cert.as_ref())
        });
        m.add_method(
            "pool",
            |_, this, (addr, der, link): (String, mlua::LuaString, u8)| {
                Ok(pool(&addr, &der.as_bytes(), link, Some(this))?)
            },
        );
    }
}

pub(super) fn pool(
    addr: &str,
    der: &[u8],
    link: u8,
    identity: Option<&Identity>,
) -> io::Result<Pool> {
    build_pool(
        addr.parse().map_err(invalid)?,
        der,
        link,
        Mode::Loopback(identity),
    )
}

pub(crate) fn lan(addr: SocketAddr) -> bool {
    matches!(addr.ip(),std::net::IpAddr::V4(ip) if ip.is_private() || ip.is_loopback())
        && addr.port() != 0
}
enum Mode<'a> {
    Loopback(Option<&'a Identity>),
    Fleet(&'a Identity, Clock),
}
type Clock = Arc<dyn rustls::time_provider::TimeProvider>;

// Only the native lab host supplies endpoint credentials and a test clock.
// No remote constructors or filesystem access in the runner's Lua API.
#[allow(dead_code)]
pub(crate) fn fleet_pool(
    lua: &Lua,
    addr: SocketAddr,
    der: &[u8],
    link: u8,
    id: &Identity,
    clock: Clock,
) -> mlua::Result<mlua::AnyUserData> {
    lua.create_userdata(build_pool(addr, der, link, Mode::Fleet(id, clock))?)
}

fn build_pool(addr: SocketAddr, der: &[u8], link: u8, mode: Mode<'_>) -> io::Result<Pool> {
    let (allowed, identity, clock, alpn, pin) = match mode {
        Mode::Loopback(id) => (
            addr.ip().is_loopback(),
            id,
            None,
            protocol(id.is_some()),
            None,
        ),
        Mode::Fleet(id, clock) => (lan(addr), Some(id), Some(clock), FLEET, Some(der.to_vec())),
    };
    if !allowed || der.len() > 16384 {
        return Err(invalid("invalid pool"));
    }
    profile(link)?;
    let mut config = client_tls(der, identity, alpn)?;
    if let Some(clock) = clock {
        config.time_provider = clock;
    }
    Ok(Pool {
        addr,
        pin,
        config: Arc::new(config),
        link,
        current: None,
        connections: 0,
    })
}
pub(crate) fn client_tls(
    der: &[u8],
    identity: Option<&Identity>,
    alpn: &[u8],
) -> io::Result<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots.add(der.to_vec().into()).map_err(invalid)?;
    let builder = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(invalid)?
        .with_root_certificates(roots);
    let mut config = match identity {
        Some(id) => builder.with_client_cert_resolver(id.signer.clone()),
        None => builder.with_no_client_auth(),
    };
    config.alpn_protocols = vec![alpn.to_vec()];
    config.resumption = rustls::client::Resumption::disabled();
    Ok(config)
}

pub(crate) fn pairing_tls(id: &Identity, alpn: &[u8]) -> io::Result<ServerConfig> {
    let mut config = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(invalid)?
        .with_no_client_auth()
        .with_cert_resolver(id.signer.clone());
    config.alpn_protocols = vec![alpn.to_vec()];
    config.send_tls13_tickets = 0;
    Ok(config)
}

pub(crate) fn server_tls(
    id: &Identity,
    verifier: Arc<dyn ClientCertVerifier>,
) -> io::Result<ServerConfig> {
    let mut config = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(invalid)?
        .with_client_cert_verifier(verifier)
        .with_cert_resolver(id.signer.clone());
    config.send_tls13_tickets = 0;
    Ok(config)
}

pub(crate) fn client_verifier(roots: RootCertStore) -> io::Result<Arc<dyn ClientCertVerifier>> {
    WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider())
        .build()
        .map_err(invalid)
}

pub(super) fn protocol(private: bool) -> &'static [u8] {
    if private { PROTOCOL } else { BASIC }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Enrollment {
    der: ByteBuf,
    sources: Vec<usize>,
    until_ms: u64,
}
pub(super) struct Session {
    spec: Enrollment,
    fleet: Option<Arc<std::sync::atomic::AtomicU64>>,
    revoked: AtomicBool,
}
#[derive(Serialize, Deserialize)]
pub(super) enum Admission {
    Accepted(u64),
    Denied,
}
impl Session {
    pub(super) fn admission(&self) -> Admission {
        if self.active() {
            Admission::Accepted(if self.remote() {
                self.until().saturating_sub(now())
            } else {
                self.spec.until_ms
            })
        } else {
            Admission::Denied
        }
    }

    pub(super) fn remote(&self) -> bool {
        self.fleet.is_some()
    }
    fn until(&self) -> u64 {
        self.fleet.as_ref().map_or(self.spec.until_ms, |limit| {
            self.spec.until_ms.min(limit.load(Ordering::Acquire))
        })
    }
    pub(super) fn active(&self) -> bool {
        !self.revoked.load(Ordering::Acquire) && now() < self.until()
    }
    pub(super) fn remaining(&self) -> Duration {
        Duration::from_millis(self.until().saturating_sub(now()))
    }
}
#[derive(Default, Clone)]
pub(super) struct Policy(Vec<Arc<Session>>, Option<(SocketAddr, Identity)>);
impl Policy {
    fn new(entries: Vec<Enrollment>) -> io::Result<Self> {
        if !(1..=MAX_PEERS).contains(&entries.len()) {
            return Err(invalid("expected 1 to 8 session entries"));
        }
        let mut peers = Self::default();
        for spec in entries {
            if spec.der.is_empty()
                || spec.der.len() > 16384
                || spec.until_ms <= now()
                || spec.until_ms > now() + MAX_SESSION_MS
                || peers.find(&spec.der).is_some()
                || !(1..=LIMIT).contains(&spec.sources.len())
                || spec
                    .sources
                    .iter()
                    .enumerate()
                    .any(|(i, n)| *n == 0 || spec.sources[..i].contains(n))
            {
                return Err(invalid("invalid session enrollment"));
            }
            peers.0.push(Arc::new(Session {
                spec,
                fleet: None,
                revoked: AtomicBool::new(false),
            }));
        }
        Ok(peers)
    }
    pub(super) fn protocol(&self) -> &'static [u8] {
        if self.1.is_some() {
            FLEET
        } else {
            protocol(self.private())
        }
    }
    pub(super) fn listener(&self, count: usize) -> io::Result<(ServerConfig, Vec<u8>, SocketAddr)> {
        let verifier = self.verifier(count)?;
        if let Some((addr, id)) = &self.1 {
            let config = server_tls(id, verifier.ok_or_else(|| invalid("missing fleet policy"))?)?;
            Ok((config, id.cert.to_vec(), *addr))
        } else {
            let (config, cert) = server_config(verifier)?;
            Ok((config, cert, ([127, 0, 0, 1], 0).into()))
        }
    }
    fn find(&self, der: &[u8]) -> Option<&Arc<Session>> {
        self.0.iter().find(|s| s.spec.der.as_slice() == der)
    }
    pub(super) fn revoke(&self, der: &[u8]) -> bool {
        self.find(der)
            .is_some_and(|s| !s.revoked.swap(true, Ordering::AcqRel))
    }
    pub(super) fn private(&self) -> bool {
        !self.0.is_empty()
    }
    pub(super) fn verifier(&self, count: usize) -> io::Result<Option<Arc<dyn ClientCertVerifier>>> {
        if !self.private() {
            return Ok(None);
        }
        let mut roots = RootCertStore::empty();
        for s in &self.0 {
            if s.spec.sources.iter().any(|&i| i > count) {
                return Err(invalid("session source out of range"));
            }
            roots.add(s.spec.der.to_vec().into()).map_err(invalid)?;
        }
        Ok(Some(client_verifier(roots)?))
    }
    // Never let the peer select a session by sending a name or index.
    pub(super) fn bind(
        &self,
        conn: &ServerConnection,
        sources: Arc<Vec<Arc<Hub>>>,
    ) -> io::Result<Access> {
        if conn.alpn_protocol() != Some(self.protocol()) {
            return Err(invalid("protocol mismatch"));
        }
        if !self.private() {
            return Ok(Access {
                sources,
                session: None,
            });
        }
        let session = conn
            .peer_certificates()
            .and_then(|certs| certs.first())
            .and_then(|c| self.find(c.as_ref()))
            .ok_or_else(|| invalid("client not enrolled"))?
            .clone();
        let subset = session
            .spec
            .sources
            .iter()
            .map(|&i| sources[i - 1].clone())
            .collect();
        Ok(Access {
            sources: Arc::new(subset),
            session: Some(session),
        })
    }
}

pub(crate) struct Peer {
    pub der: Vec<u8>,
    pub sources: Vec<usize>,
    // Issuer-local cutoff. Zero disables a pre-enrolled credential.
    pub deadline: Arc<std::sync::atomic::AtomicU64>,
}

impl Peer {
    fn enroll(&self, grants: &[Grant]) -> Enrollment {
        // A session shares a deadline across its own allowed subset.
        let until_ms = self
            .sources
            .iter()
            .map(|i| {
                i.checked_sub(1)
                    .and_then(|n| grants.get(n))
                    .map_or(0, |g| g.scope.until)
            })
            .min()
            .unwrap_or(0);
        Enrollment {
            der: self.der.clone().into(),
            sources: self.sources.clone(),
            until_ms,
        }
    }
}

pub(crate) fn check_pin(pin: &[u8], certs: Option<&[CertificateDer<'_>]>) -> io::Result<()> {
    if certs.and_then(|chain| chain.first()).map(|c| c.as_ref()) != Some(pin) {
        return Err(invalid("wrong issuer"));
    }
    Ok(())
}
#[allow(dead_code)]
pub(crate) fn fleet_listener(
    lua: &Lua,
    addr: SocketAddr,
    id: Identity,
    v: mlua::Value,
    link: u8,
    peers: Vec<Peer>,
    seed: mlua::Function,
) -> mlua::Result<mlua::AnyUserData> {
    if !lan(addr) {
        return Err(invalid("expected a private IPv4 address and port").into());
    }
    let grants: Vec<Grant> = lua.from_value(v)?;
    let policy = fleet_policy(&grants, peers, addr, id)?;
    // Do not turn a retry racing startup into a terminal withdrawal.
    let (ready, wait) = oneshot::channel();
    let (server, pubs, _, _) = listen_many(grants, link, policy, Some(wait))?;
    seed.call::<()>(lua.create_sequence_from(pubs)?)?;
    ready.send(()).map_err(|_| invalid("listener stopped"))?;
    lua.create_userdata(server)
}

fn fleet_policy(
    grants: &[Grant],
    peers: Vec<Peer>,
    addr: SocketAddr,
    id: Identity,
) -> io::Result<Policy> {
    let entries = peers.iter().map(|p| p.enroll(grants)).collect();
    let mut policy = Policy::new(entries)?;
    for (s, peer) in policy.0.iter_mut().zip(peers) {
        Arc::get_mut(s).unwrap().fleet = Some(peer.deadline);
    }
    policy.1 = Some((addr, id));
    Ok(policy)
}

// Native-only lab interface. No Lua access to key material or enrollment.
#[allow(dead_code)]
pub(crate) struct Live {
    addr: SocketAddr,
    grants: Vec<Grant>,
    current: Arc<std::sync::RwLock<Option<AdmissionConfig>>>,
    server: Server,
}
#[allow(dead_code)]
impl Live {
    pub(crate) fn listen(
        lua: &Lua,
        addr: SocketAddr,
        v: mlua::Value,
        link: u8,
        seed: mlua::Function,
    ) -> mlua::Result<Self> {
        if !lan(addr) {
            return Err(invalid("expected private endpoint").into());
        }
        let grants: Vec<Grant> = lua.from_value(v)?;
        let current = Arc::new(std::sync::RwLock::new(None::<AdmissionConfig>));
        let slot = current.clone();
        let (server, pubs, _) = listen_bound(
            grants.clone(),
            link,
            addr,
            Policy::default(),
            None,
            move || slot.read().unwrap().clone(),
        )?;
        seed.call::<()>(lua.create_sequence_from(pubs)?)?;
        Ok(Self {
            addr,
            grants,
            current,
            server,
        })
    }

    pub(crate) fn disconnect(&self) {
        self.server.cut.send_replace(false);
    }
    pub(crate) fn clear(&self) {
        *self.current.write().unwrap() = None;
        self.server.changed.send_replace(());
    }

    pub(crate) fn publish(&self, id: Identity, peers: Vec<Peer>) -> io::Result<()> {
        let next = if peers.is_empty() {
            None
        } else {
            let policy = fleet_policy(&self.grants, peers, self.addr, id)?;
            Some(configured(policy, self.grants.len())?.0)
        };
        *self.current.write().unwrap() = next;
        self.server.changed.send_replace(());
        Ok(())
    }
}

pub(super) fn cutoff(
    admission: Admission,
    start: u64,
    current: u64,
    remote: bool,
) -> io::Result<u64> {
    if let Admission::Accepted(n) = admission {
        // Charge all connection setup time to the reader. Reserve 1% for
        // relative clock rate error plus 10ms for timer quantization.
        let until = if remote {
            start.saturating_add(n.saturating_sub(n / 100 + 10))
        } else {
            n
        };
        if (!remote || n <= MAX_SESSION_MS)
            && until > current
            && until <= current.saturating_add(MAX_SESSION_MS)
        {
            return Ok(until);
        }
    }
    Err(io::ErrorKind::PermissionDenied.into())
}

pub(super) struct Access {
    pub(super) sources: Arc<Vec<Arc<Hub>>>,
    pub(super) session: Option<Arc<Session>>,
}
pub(super) fn install(lua: &Lua, api: &Table) -> mlua::Result<()> {
    api.set(
        "identity",
        lua.create_function(|_, ()| Ok(Identity::new()?))?,
    )?;
    // Separate constructor so missing or malformed policy never selects
    // grant-only mode.
    api.set(
        "listen_authenticated",
        lua.create_function(|lua, (v, link, peers): (mlua::Value, u8, Table)| {
            let policy = Policy::new(lua.from_value(mlua::Value::Table(peers))?)?;
            listen_lua(lua, v, link, policy)
        })?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earliest_expiry_uses_only_enrolled_sources() {
        let mut grants = [
            super::super::super::tests::grant(),
            super::super::super::tests::grant(),
        ];
        grants[0].scope.until = now() + 50;
        let mut peer = Peer {
            der: vec![1],
            sources: vec![2],
            deadline: Default::default(),
        };
        assert_eq!(peer.enroll(&grants).until_ms, grants[1].scope.until);
        peer.sources.push(1);
        assert_eq!(peer.enroll(&grants).until_ms, grants[0].scope.until);
        peer.sources.push(0);
        assert!(Policy::new(vec![peer.enroll(&grants)]).is_err());
    }
    #[test]
    fn remote_constructor_boundary() {
        let id = Identity::new().unwrap();
        let cert = id.cert.as_ref();
        let chain = [Identity::new().unwrap().cert, id.cert.clone()];
        assert!(check_pin(cert, Some(&chain)).is_err());
        assert!(check_pin(cert, None).is_err());
        assert!(check_pin(cert, Some(&chain[1..])).is_ok());
        let clock = Arc::new(rustls::time_provider::DefaultTimeProvider);
        for addr in ["0.0.0.0:1", "192.0.2.1:80", "10.1.1.1:0", "[::]:80"] {
            assert!(
                build_pool(
                    addr.parse().unwrap(),
                    cert,
                    0,
                    Mode::Fleet(&id, clock.clone())
                )
                .is_err()
            );
        }
        assert!(pool("10.1.1.1:99", cert, 0, Some(&id)).is_err());
        assert!(pool("10.1.1.1:99", cert, 0, None).is_err());
    }

    #[test]
    fn only_matching_fleet_credentials_and_alpn_admit() {
        let issuer = Identity::new().unwrap();
        let reader = Identity::new().unwrap();
        let other = Identity::new().unwrap();
        let until = now() + 30000;
        let mut policy = Policy::new(vec![Enrollment {
            der: reader.cert.to_vec().into(),
            sources: vec![1],
            until_ms: until,
        }])
        .unwrap();
        policy.1 = Some(("127.0.0.1:1".parse().unwrap(), issuer.clone()));
        let (mut config, cert, _) = policy.listener(1).unwrap();
        config.alpn_protocols = vec![policy.protocol().to_vec()];
        let config = Arc::new(config);
        let clock = Arc::new(rustls::time_provider::DefaultTimeProvider);
        let try_peer = |mode: Mode<'_>, pin: &[u8]| {
            let socket = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = socket.local_addr().unwrap();
            let cfg = config.clone();
            let pool = build_pool(addr, pin, 0, mode).unwrap();
            let receiver = thread::spawn(move || -> io::Result<ServerConnection> {
                let (mut tcp, _) = socket.accept()?;
                configure(&tcp)?;
                let mut server = ServerConnection::new(cfg).map_err(invalid)?;
                server.complete_io(&mut tcp)?;
                Ok(server)
            });
            let mut client =
                ClientConnection::new(pool.config.clone(), "localhost".try_into().unwrap())
                    .unwrap();
            let mut tcp = TcpStream::connect(addr).unwrap();
            configure(&tcp).unwrap();
            let ok = client.complete_io(&mut tcp).is_ok();
            drop(tcp);
            let result = receiver.join().unwrap();
            ok && result.is_ok_and(|conn| {
                policy
                    .bind(&conn, Arc::new(vec![Arc::new(Hub::default())]))
                    .is_ok()
            })
        };
        assert!(try_peer(Mode::Fleet(&reader, clock.clone()), &cert));
        assert!(!try_peer(Mode::Loopback(Some(&reader)), &cert));
        assert!(!try_peer(Mode::Fleet(&other, clock.clone()), &cert));
        assert!(!try_peer(Mode::Fleet(&reader, clock), other.cert.as_ref()));
    }
}
