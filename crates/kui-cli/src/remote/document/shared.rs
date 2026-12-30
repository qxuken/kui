//! Throwaway loopback experiment. One trusted group and authority per mailbox.
//! The relay and private local stores have independent lifetimes.
use super::invalid;
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

pub(super) const DOC: &str = "KUI_DOC_RELAY";
pub(super) const SERVICE: &str = "KUI_SERVICE_RELAY";
pub(super) type Observation = [u8; 24];

fn connect(key: &str) -> io::Result<TcpStream> {
    let addr: SocketAddr = std::env::var(key)
        .map_err(invalid)?
        .parse()
        .map_err(invalid)?;
    if !addr.ip().is_loopback() {
        return Err(invalid("expected local observation service"));
    }
    let deadline = Duration::from_secs(3);
    let socket = TcpStream::connect_timeout(&addr, deadline)?;
    socket.set_read_timeout(Some(deadline))?;
    socket.set_write_timeout(Some(deadline))?;
    Ok(socket)
}
pub(super) fn exchange(key: &str, point: Observation) -> io::Result<Observation> {
    let mut socket = connect(key)?;
    socket.write_all(&point)?;
    let mut tip = [0; 24];
    socket.read_exact(&mut tip)?;
    Ok(tip)
}

// Called on the connection thread before releasing the application channel.
pub(super) fn fetch(key: &str) -> io::Result<Option<Observation>> {
    if std::env::var_os(key).is_none() {
        return Ok(None);
    }
    exchange(key, [0; 24])
        .map(Some)
        .map_err(|e| invalid(format!("shared history unavailable, writes paused: {e}")))
}

// Freshness bounds the age of a received sample, not unseen publications.
// Keep the greatest point across stream losses so a regressed relay fails closed.
#[derive(Default)]
struct Seen {
    tip: Observation,
    at: Option<Instant>,
}
impl Seen {
    fn accept(&mut self, next: Observation) -> io::Result<()> {
        let height = |p: Observation| u64::from_le_bytes(p[..8].try_into().unwrap());
        if self.tip != next && height(next) <= height(self.tip) {
            self.at = None;
            return Err(invalid("shared history unavailable: mailbox regressed"));
        }
        self.tip = next;
        self.at = Some(Instant::now());
        Ok(())
    }
    fn warm(&self) -> Option<Observation> {
        self.at
            .filter(|t| t.elapsed() < Duration::from_millis(1100))
            .map(|_| self.tip)
    }
}
#[derive(Clone, Default)]
pub(super) struct Prefetch(Option<Arc<Mutex<Seen>>>);
impl Prefetch {
    pub fn start(key: &'static str) -> Self {
        if std::env::var_os("KUI_PREFETCH").is_none() || std::env::var_os(key).is_none() {
            return Self::default();
        }
        let state = Arc::new(Mutex::new(Seen::default()));
        let weak = Arc::downgrade(&state);
        std::thread::spawn(move || {
            while weak.strong_count() > 0 {
                let run = || -> io::Result<()> {
                    let mut socket = connect(key)?;
                    socket.write_all(&[255; 24])?;
                    loop {
                        let mut point = [0; 24];
                        socket.read_exact(&mut point)?;
                        let Some(cache) = weak.upgrade() else {
                            return Ok(());
                        };
                        let mut seen = cache.lock().unwrap();
                        if seen.tip != point {
                            eprintln!(
                                "prefetched position {}",
                                u64::from_le_bytes(point[..8].try_into().unwrap())
                            )
                        }
                        seen.accept(point)?;
                    }
                };
                if let Err(e) = run() {
                    let Some(cache) = weak.upgrade() else { break };
                    cache.lock().unwrap().at = None;
                    eprintln!("observation stream interrupted: {e}");
                    std::thread::sleep(Duration::from_millis(400));
                }
            }
        });
        Self(Some(state))
    }
    pub fn cached(&self) -> Option<Observation> {
        self.0.as_ref()?.lock().unwrap().warm()
    }
    pub fn read(&self, key: &str) -> io::Result<Option<Observation>> {
        let Some(cache) = &self.0 else {
            return fetch(key);
        };
        if let Some(tip) = self.cached() {
            eprintln!("reconnect using prefetched observation");
            return Ok(Some(tip));
        }
        let Some(point) = fetch(key)? else {
            return Err(invalid("missing observation service"));
        };
        let mut seen = cache.lock().unwrap();
        seen.accept(point)?;
        Ok(Some(point))
    }
}

#[derive(Default)]
struct Publisher {
    busy: bool,
    next: Option<Observation>,
}
pub(super) fn publish(key: &'static str, point: Observation) {
    if std::env::var_os(key).is_none() || std::env::var_os("KUI_CONFIRMED_ONLY").is_some() {
        return;
    }
    static DOCUMENT: OnceLock<Mutex<Publisher>> = OnceLock::new();
    static CHANNEL: OnceLock<Mutex<Publisher>> = OnceLock::new();
    let queue = match key {
        DOC => &DOCUMENT,
        SERVICE => &CHANNEL,
        _ => unreachable!(),
    }
    .get_or_init(Default::default);
    let mut state = queue.lock().unwrap();
    state.next = Some(point);
    if state.busy {
        return;
    }
    state.busy = true;
    std::thread::spawn(move || {
        loop {
            let point = {
                let mut state = queue.lock().unwrap();
                let Some(point) = state.next.take() else {
                    state.busy = false;
                    return;
                };
                point
            };
            match exchange(key, point) {
                Ok(tip) => eprintln!(
                    "witness shared, mailbox position {}",
                    u64::from_le_bytes(tip[..8].try_into().unwrap())
                ),
                Err(e) => eprintln!("witness publication unconfirmed: {e}"),
            }
        }
    });
}

// Same framed pipe and commit acknowledgement for each local engine.
pub(super) struct Store(pub(super) Child);
impl Store {
    pub fn open(path: &Path) -> io::Result<Option<Self>> {
        let Some(helper) = std::env::var_os("KUI_STORE_HELPER") else {
            return Ok(None);
        };
        let engine = std::env::var("KUI_STORE_ENGINE").map_err(invalid)?;
        Self::spawn(&helper, &engine, &path.with_added_extension(&engine)).map(Some)
    }
    pub fn spawn(helper: &std::ffi::OsStr, engine: &str, path: &Path) -> io::Result<Self> {
        let child = Command::new(helper)
            .arg(engine)
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        Ok(Self(child))
    }
    fn request(&mut self, data: &[u8]) -> io::Result<Vec<u8>> {
        let input = self.0.stdin.as_mut().unwrap();
        input.write_all(&u32::try_from(data.len()).map_err(invalid)?.to_le_bytes())?;
        input.write_all(data)?;
        let out = self.0.stdout.as_mut().unwrap();
        let mut len = [0; 4];
        out.read_exact(&mut len)?;
        let n = u32::from_le_bytes(len) as usize;
        if n > 16 << 20 {
            return Err(invalid("oversized local snapshot"));
        }
        let mut data = vec![0; n];
        out.read_exact(&mut data)?;
        Ok(data)
    }
    pub fn read(&mut self) -> io::Result<Option<Vec<u8>>> {
        let data = self.request(&[])?;
        Ok((!data.is_empty()).then_some(data))
    }
    pub fn save(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.is_empty() || !self.request(data)?.is_empty() {
            return Err(invalid("bad snapshot acknowledgement"));
        }
        Ok(data.len())
    }
}
impl Drop for Store {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}
