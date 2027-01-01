//! Lab control connections carry one bounded request and response each.
//! One-time pairing uses a pinned server. Renewals require a pinned device too.
use super::{Key, care, recovery::Head, state};
use crate::simulator::{Lane, Profile};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    server::WebPkiClientVerifier,
};
use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

const PAIR: &[u8] = b"kui-pair/1";
const LEASE: &[u8] = b"kui-lease/1";
const OBSERVE: &[u8] = b"kui-observe/1";
const COMMIT: &[u8] = b"kui-commit/1";
const WAIT: Duration = Duration::from_secs(12);
const MAX: usize = 4096;
#[derive(Serialize, Deserialize)]
pub enum Request {
    Pair(ByteBuf, ByteBuf),
    Issue(ByteBuf),
    Observe,
    Commit([u8; 32], Head),
}
impl Request {
    fn channel(&self) -> (&'static [u8], bool) {
        match self {
            Self::Pair(..) => (PAIR, false),
            Self::Issue(..) => (LEASE, true),
            Self::Observe => (OBSERVE, false),
            Self::Commit(..) => (COMMIT, true),
        }
    }
}
#[derive(Serialize, Deserialize)]
pub enum Answer {
    Observed(Head),
    Paired,
    Granted {
        issuer: ByteBuf,
        epoch: u64,
        serial: u64,
        instance: String,
        sources: u8,
    },
    Denied,
    Busy,
}
pub struct Call {
    pub expires: Instant,
    pub config: Arc<ServerConfig>,
    pub request: Request,
    pub device: Option<Vec<u8>>,
    pub reply: mpsc::SyncSender<Answer>,
}
fn write(out: &mut impl Write, v: &impl Serialize, link: u8) -> io::Result<()> {
    let body = rmp_serde::to_vec(v).map_err(io::Error::other)?;
    if body.len() > MAX {
        return Err(care("control frame too large"));
    }
    let mut p = Profile::default();
    for _ in 0..link {
        p.adjust(3);
    }
    let due = Lane::default().due(Instant::now(), body.len() + 4, p);
    thread::sleep(due.saturating_duration_since(Instant::now()));
    out.write_all(&(body.len() as u32).to_be_bytes())?;
    out.write_all(&body)?;
    out.flush()
}
fn read<T: serde::de::DeserializeOwned>(input: &mut impl Read) -> io::Result<T> {
    let mut n = [0; 4];
    input.read_exact(&mut n)?;
    let len = u32::from_be_bytes(n) as usize;
    if !(1..=MAX).contains(&len) {
        return Err(care("bad frame length"));
    }
    let mut data = vec![0; len];
    input.read_exact(&mut data)?;
    let mut cursor = io::Cursor::new(data);
    let mut decoder = rmp_serde::Deserializer::new(&mut cursor);
    decoder.set_max_depth(6);
    let result = T::deserialize(&mut decoder).map_err(io::Error::other)?;
    if cursor.position() != len as u64 {
        return Err(care("trailing control bytes"));
    }
    Ok(result)
}
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}
struct Timed(TcpStream, Instant);
impl Timed {
    fn remaining(&self) -> io::Result<Duration> {
        self.1
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or(io::ErrorKind::TimedOut.into())
    }
}
impl Read for Timed {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.0.set_read_timeout(Some(self.remaining()?))?;
        self.0.read(b)
    }
}
impl Write for Timed {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.set_write_timeout(Some(self.remaining()?))?;
        self.0.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
fn socket(tcp: TcpStream) -> io::Result<Timed> {
    tcp.set_nonblocking(false)?;
    tcp.set_nodelay(true)?;
    Ok(Timed(tcp, Instant::now() + WAIT))
}
fn endpoint(mut addr: SocketAddr, pair: bool) -> SocketAddr {
    addr.set_port(addr.port() + if pair { 1 } else { 2 });
    addr
}
pub fn exchange(
    addr: SocketAddr,
    link: u8,
    offset: i64,
    req: Request,
    pin: &[u8],
) -> io::Result<Answer> {
    let (proto, authenticated) = req.channel();
    let mut roots = RootCertStore::empty();
    roots.add(pin.to_vec().into()).map_err(io::Error::other)?;
    let cfg = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(io::Error::other)?
        .with_root_certificates(roots);
    let mut cfg = if !authenticated {
        cfg.with_no_client_auth()
    } else {
        cfg.with_client_auth_cert(
            vec![state::read("local.der")?.into()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(state::read("local.pk8")?).into(),
        )
        .map_err(io::Error::other)?
    };
    cfg.alpn_protocols = vec![proto.to_vec()];
    cfg.time_provider = Arc::new(super::Offset(offset));
    cfg.resumption = rustls::client::Resumption::disabled();
    let mut tls = ClientConnection::new(Arc::new(cfg), "localhost".try_into().unwrap())
        .map_err(io::Error::other)?;
    let mut tcp = socket(TcpStream::connect_timeout(
        &endpoint(addr, !authenticated),
        Duration::from_secs(3),
    )?)?;
    tls.complete_io(&mut tcp)?;
    if tls.alpn_protocol() != Some(proto)
        || tls
            .peer_certificates()
            .and_then(|c| c.first())
            .map(|c| c.as_ref())
            != Some(pin)
    {
        return Err(care("control server mismatch"));
    }
    let mut stream = StreamOwned::new(tls, tcp);
    write(&mut stream, &req, link)?;
    read(&mut stream)
}
fn config(key: &Key, devices: Option<&[Vec<u8>]>, proto: &[u8]) -> io::Result<Arc<ServerConfig>> {
    let b = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(io::Error::other)?;
    let b = if let Some(devices) = devices {
        let mut roots = RootCertStore::empty();
        for der in devices {
            roots.add(der.clone().into()).map_err(io::Error::other)?;
        }
        let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider())
            .build()
            .map_err(io::Error::other)?;
        b.with_client_cert_verifier(verifier)
    } else {
        b.with_no_client_auth()
    };
    let mut cfg = b
        .with_single_cert(
            vec![key.cert.clone().into()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(key.pk.clone()).into(),
        )
        .map_err(io::Error::other)?;
    cfg.alpn_protocols = vec![proto.to_vec()];
    cfg.send_tls13_tickets = 0;
    Ok(Arc::new(cfg))
}
fn serve(
    tcp: TcpStream,
    link: u8,
    cfg: Arc<ServerConfig>,
    tx: mpsc::SyncSender<Call>,
) -> io::Result<()> {
    let mut tcp = socket(tcp)?;
    let expires = tcp.1;
    let mut tls = ServerConnection::new(cfg.clone()).map_err(io::Error::other)?;
    tls.complete_io(&mut tcp)?;
    if tls.alpn_protocol() != Some(cfg.alpn_protocols[0].as_slice()) {
        return Err(care("wrong control ALPN"));
    }
    let device = tls
        .peer_certificates()
        .and_then(|c| c.first())
        .map(|c| c.to_vec());
    let mut stream = StreamOwned::new(tls, tcp);
    let request: Request = read(&mut stream)?;
    let (protocol, authenticated) = request.channel();
    if stream.conn.alpn_protocol() != Some(protocol) || authenticated != device.is_some() {
        return Err(care("wrong credential channel"));
    }
    let (reply, rx) = mpsc::sync_channel(1);
    tx.try_send(Call {
        config: cfg,
        expires,
        device,
        request,
        reply,
    })
    .map_err(|_| care("busy"))?;
    let answer = rx
        .recv_timeout(expires.saturating_duration_since(Instant::now()))
        .map_err(|_| care("no decision"))?;
    write(&mut stream, &answer, link)
}
pub struct Listeners {
    ports: [TcpListener; 2],
    pair: Arc<ServerConfig>,
    lease: Option<Arc<ServerConfig>>,
    tx: mpsc::SyncSender<Call>,
    active: Arc<()>,
    link: u8,
}
impl Listeners {
    pub fn new(
        addr: SocketAddr,
        link: u8,
        key: &Key,
        writer: Option<Vec<u8>>,
        tx: mpsc::SyncSender<Call>,
    ) -> io::Result<Self> {
        let ports = [
            TcpListener::bind(endpoint(addr, true))?,
            TcpListener::bind(endpoint(addr, false))?,
        ];
        for p in &ports {
            p.set_nonblocking(true)?;
        }
        Ok(Self {
            ports,
            pair: config(key, None, if writer.is_some() { OBSERVE } else { PAIR })?,
            lease: writer
                .map(|w| config(key, Some(&[w]), COMMIT))
                .transpose()?,
            active: Arc::new(()),
            tx,
            link,
        })
    }
    pub fn current(&self, call: &Call) -> bool {
        Arc::ptr_eq(&call.config, &self.pair)
            || self
                .lease
                .as_ref()
                .is_some_and(|c| Arc::ptr_eq(c, &call.config))
    }
    pub fn pins(&mut self, key: &Key, devices: &[Vec<u8>]) -> io::Result<()> {
        self.pair = config(key, None, PAIR)?;
        self.lease = if devices.is_empty() {
            None
        } else {
            Some(config(key, Some(devices), LEASE)?)
        };
        Ok(())
    }
    pub fn accept(&self) -> io::Result<()> {
        for (i, port) in self.ports.iter().enumerate() {
            let (tcp, _) = match port.accept() {
                Ok(c) => c,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::Interrupted
                            | io::ErrorKind::ConnectionAborted
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            };
            if Arc::strong_count(&self.active) > (if i == 0 { 7 } else { 8 }) {
                continue;
            }
            let pairing = i == 0;
            let Some(cfg) = (if pairing {
                Some(self.pair.clone())
            } else {
                self.lease.clone()
            }) else {
                continue;
            };
            let (permit, link, tx) = (self.active.clone(), self.link, self.tx.clone());
            thread::Builder::new().spawn(move || {
                let _permit = permit;
                let _ = serve(tcp, link, cfg, tx);
            })?;
        }
        Ok(())
    }
}
