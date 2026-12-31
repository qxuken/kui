//! Local enrollment is an application decision. A built-in session is a
//! time-bounded subset of sources bound to the exact mTLS client leaf.
//! The TLS private key stays in a native userdata, never in a watch frame.
use super::*;
use rustls::{
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    server::{WebPkiClientVerifier, danger::ClientCertVerifier},
};

const PROTOCOL: &[u8] = b"kui-watch/1-mtls";
const BASIC: &[u8] = b"kui-watch/1";
pub(super) const MAX_SESSION_MS: u64 = 900_000;
const MAX_PEERS: usize = 8;

pub(super) struct Identity {
    cert: CertificateDer<'static>,
    signer: Arc<rustls::sign::SingleCertAndKey>,
}
impl Identity {
    fn new() -> io::Result<Self> {
        let pair = rcgen::generate_simple_self_signed(vec!["localhost".into()]).map_err(invalid)?;
        let cert = pair.cert.der().clone();
        let signing = rustls::sign::CertifiedKey::from_der(
            vec![cert.clone()],
            PrivatePkcs8KeyDer::from(pair.signing_key.serialize_der()).into(),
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
    let addr: SocketAddr = addr.parse().map_err(invalid)?;
    if !addr.ip().is_loopback() || der.len() > 16384 {
        return Err(invalid("invalid pool"));
    }
    profile(link)?;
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
    config.alpn_protocols = vec![protocol(identity.is_some()).to_vec()];
    config.resumption = rustls::client::Resumption::disabled();
    Ok(Pool {
        addr,
        config: Arc::new(config),
        link,
        current: None,
        connections: 0,
    })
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
            Admission::Accepted(self.spec.until_ms)
        } else {
            Admission::Denied
        }
    }

    pub(super) fn active(&self) -> bool {
        !self.revoked.load(Ordering::Acquire) && now() < self.spec.until_ms
    }
    pub(super) fn remaining(&self) -> Duration {
        Duration::from_millis(self.spec.until_ms.saturating_sub(now()))
    }
}
#[derive(Default, Clone)]
pub(super) struct Policy(Vec<Arc<Session>>);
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
                revoked: AtomicBool::new(false),
            }));
        }
        Ok(peers)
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
        let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider())
            .build()
            .map_err(invalid)?;
        Ok(Some(verifier))
    }
    // Never let the peer select a session by sending a name or index.
    pub(super) fn bind(
        &self,
        conn: &ServerConnection,
        sources: Arc<Vec<Arc<Hub>>>,
    ) -> io::Result<Access> {
        if conn.alpn_protocol() != Some(protocol(self.private())) {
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
