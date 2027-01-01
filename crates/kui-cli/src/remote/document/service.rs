//! Private loopback experiment. The guest sees bounded ordered records.
//! A channel owns one grant. Dropping it cancels queued deliveries.
use super::super::{
    invalid,
    link::{Lane, Profile},
    packet,
};
use super::shared;
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::CertificateDer,
};
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

pub(super) const LIMIT: usize = 64 << 10;
pub(super) enum Event {
    Open,
    Data(Vec<u8>),
    Closed,
    Idle(Option<f64>),
}
pub(super) trait Channel {
    fn poll(&mut self, profile: Profile) -> Event;
    fn send(&mut self, data: &[u8], profile: Profile) -> bool;
}
pub(super) trait Transport {
    fn open(&self, wake: Option<kui_native::Waker>, prefetch: shared::Prefetch)
    -> Box<dyn Channel>;
}
pub(super) struct TlsTcp {
    addr: SocketAddr,
    config: Arc<ClientConfig>,
}
impl TlsTcp {
    pub(super) fn new(addr: SocketAddr, der: Vec<u8>) -> io::Result<Self> {
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from(der)).map_err(invalid)?;
        let config =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(invalid)?
                .with_root_certificates(roots)
                .with_no_client_auth();
        Ok(Self {
            addr,
            config: Arc::new(config),
        })
    }
}

enum Incoming {
    Ready(TcpStream),
    Frame(Instant, Vec<u8>),
}
struct Pipe {
    rx: mpsc::Receiver<Incoming>,
    tx: mpsc::SyncSender<(Instant, Vec<u8>)>,
    socket: Option<TcpStream>,
    up: Lane,
    down: Lane,
    waiting: VecDeque<(Instant, Vec<u8>)>,
}
impl Drop for Pipe {
    fn drop(&mut self) {
        if let Some(s) = self.socket.take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}
impl Channel for Pipe {
    fn send(&mut self, b: &[u8], p: Profile) -> bool {
        if self.socket.is_none() {
            return false;
        }
        let Ok(frame) = packet(b, LIMIT) else {
            return false;
        };
        self.tx
            .try_send((self.up.due(Instant::now(), frame.len(), p), frame))
            .is_ok()
    }
    fn poll(&mut self, p: Profile) -> Event {
        while self.waiting.len() < 16 {
            match self.rx.try_recv() {
                Ok(Incoming::Ready(s)) => {
                    self.socket = Some(s);
                    return Event::Open;
                }
                Ok(Incoming::Frame(when, b)) => self
                    .waiting
                    .push_back((self.down.due(when, b.len() + 4, p), b)),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) if self.waiting.is_empty() => {
                    return Event::Closed;
                }
                Err(_) => break,
            }
        }
        let Some((due, _)) = self.waiting.front() else {
            return Event::Idle(None);
        };
        let wait = due.saturating_duration_since(Instant::now());
        if wait.is_zero() {
            let data = self.waiting.pop_front().unwrap().1;
            if std::env::var_os(shared::SERVICE).is_some()
                && data.len() == 28
                && data.starts_with(b"KOBS")
            {
                shared::publish(shared::SERVICE, data[4..].try_into().unwrap());
                return Event::Idle(Some(0.0));
            }
            Event::Data(data)
        } else {
            Event::Idle(Some(wait.as_secs_f64()))
        }
    }
}
impl Transport for TlsTcp {
    fn open(
        &self,
        wake: Option<kui_native::Waker>,
        prefetch: shared::Prefetch,
    ) -> Box<dyn Channel> {
        let (events, rx) = mpsc::sync_channel(16);
        let (tx, requests) = mpsc::sync_channel::<(Instant, Vec<u8>)>(16);
        let addr = self.addr;
        let cfg = self.config.clone();
        std::thread::spawn(move || {
            let signal = || {
                if let Some(w) = &wake {
                    w.wake()
                }
            };
            let publish = |event| -> io::Result<()> {
                events.send(event).map_err(invalid)?;
                signal();
                Ok(())
            };
            let run = || -> io::Result<()> {
                let timeout = Some(Duration::from_secs(3));
                let mut tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
                tcp.set_nodelay(true)?;
                tcp.set_write_timeout(timeout)?;
                tcp.set_read_timeout(timeout)?;
                let mut tls = ClientConnection::new(cfg, addr.ip().into()).map_err(invalid)?;
                while tls.is_handshaking() {
                    tls.complete_io(&mut tcp)?;
                }
                if let Some(point) = prefetch.read(shared::SERVICE)? {
                    let mut frame = b"KOBS".to_vec();
                    frame.extend_from_slice(&point);
                    tls.writer().write_all(&packet(&frame, LIMIT)?)?;
                    while tls.wants_write() {
                        tls.write_tls(&mut tcp)?;
                    }
                }
                tcp.set_read_timeout(Some(Duration::from_millis(8)))?;
                publish(Incoming::Ready(tcp.try_clone()?))?;
                let mut stream = StreamOwned::new(tls, tcp);
                let mut pending = None;
                let mut buf = Vec::new();
                let mut scratch = [0; 8192];
                loop {
                    loop {
                        if pending.is_none() {
                            match requests.try_recv() {
                                Ok(v) => pending = Some(v),
                                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                                Err(_) => break,
                            }
                        }
                        if pending.as_ref().unwrap().0 > Instant::now() {
                            break;
                        }
                        stream.write_all(&pending.take().unwrap().1)?;
                        stream.flush()?;
                    }
                    let n = match stream.read(&mut scratch) {
                        Ok(0) => return Ok(()),
                        Ok(n) => n,
                        Err(e)
                            if matches!(
                                e.kind(),
                                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                            ) =>
                        {
                            continue;
                        }
                        Err(e) => return Err(e),
                    };
                    buf.extend_from_slice(&scratch[..n]);
                    while buf.len() >= 4 {
                        let size = u32::from_le_bytes(buf[..4].try_into().unwrap()) as usize;
                        if !(1..=LIMIT).contains(&size) {
                            return Err(invalid("service record size"));
                        }
                        if buf.len() < 4 + size {
                            break;
                        }
                        publish(Incoming::Frame(Instant::now(), buf[4..4 + size].to_vec()))?;
                        buf.drain(..4 + size);
                    }
                }
            };
            if let Err(e) = run()
                && !matches!(
                    e.kind(),
                    io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset
                )
            {
                eprintln!("kui service: {e}");
            }
            drop(events);
            signal();
        });
        Box::new(Pipe {
            rx,
            tx,
            socket: None,
            up: Lane::default(),
            down: Lane::default(),
            waiting: VecDeque::new(),
        })
    }
}
