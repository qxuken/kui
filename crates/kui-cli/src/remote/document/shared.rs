//! Throwaway loopback experiment. One trusted group and authority per mailbox.
//! The relay and private local stores have independent lifetimes.
use super::invalid;
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Mutex, OnceLock},
    time::Duration,
};

pub(super) const DOC: &str = "KUI_DOC_RELAY";
pub(super) const SERVICE: &str = "KUI_SERVICE_RELAY";
pub(super) type Observation = [u8; 24];

fn exchange(key: &str, point: Observation) -> io::Result<Observation> {
    let addr: SocketAddr = std::env::var(key)
        .map_err(invalid)?
        .parse()
        .map_err(invalid)?;
    if !addr.ip().is_loopback() {
        return Err(invalid("expected local observation service"));
    }
    let deadline = Duration::from_secs(3);
    let mut socket = TcpStream::connect_timeout(&addr, deadline)?;
    socket.set_read_timeout(Some(deadline))?;
    socket.set_write_timeout(Some(deadline))?;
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

#[derive(Default)]
struct Publisher {
    busy: bool,
    next: Option<Observation>,
}
pub(super) fn publish(key: &'static str, point: Observation) {
    if std::env::var_os(key).is_none() {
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
pub(super) struct Store(Child);
impl Store {
    pub fn open(path: &Path) -> io::Result<Option<Self>> {
        let Some(helper) = std::env::var_os("KUI_STORE_HELPER") else {
            return Ok(None);
        };
        let engine = std::env::var("KUI_STORE_ENGINE").map_err(invalid)?;
        let child = Command::new(helper)
            .arg(&engine)
            .arg(path.with_added_extension(engine))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        Ok(Some(Self(child)))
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
