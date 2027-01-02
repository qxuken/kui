//! A single trusted app and viewer. Each connection starts a new drawing
//! stream or declarative document. Neither protocol carries Lua code.
mod atlas;
pub(crate) mod channel;
mod client;
pub(crate) mod document;
mod link;
mod scene;
mod server;

use serde::{Deserialize, Serialize};
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddr};

pub use client::connect;
pub use server::serve;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Quads,
    Document,
}
impl std::str::FromStr for Mode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "quads" => Ok(Self::Quads),
            "document" => Ok(Self::Document),
            _ => Err("--mode expects quads or document".into()),
        }
    }
}

pub const DEFAULT_ADDR: SocketAddr =
    SocketAddr::V4(std::net::SocketAddrV4::new(Ipv4Addr::LOCALHOST, 7878));
pub const HELP: &str = "\
Native remote window experiment. Use matching builds and trusted apps.
  kui serve [path] [--mode quads|document] [--listen 127.0.0.1:7878] [--appearance dark|light] [-- APP_ARGS]
  kui connect [127.0.0.1:7878] [--mode quads|document] [options]
Use the same mode on both sides (default quads).
Authenticated documents (document-sessions, macOS/Linux/Windows):
  kui session --help
  kui serve APP --mode document --session NAME
  kui desktop kui://HOST:PORT          prefill the address and choose a private invitation
  kui connect kui://HOST:PORT [options] open a previously enrolled LAN server
  kui connect kui://NAME [options]    open a manual client profile
  kui connect 'kui://HOST:443#wss=PIN'  Internet guest with browser sign-in only

Viewer options:
  --size WxH             initial logical window size (default 1040x760)
  --latency MS           added delay each way (0 to 2000)
  --jitter MS            vary each delay by up to MS (0 to 1000)
  --kbps K               kilobits/sec per direction (0 for unlimited)
  --disconnect-after MS  cut the first live connection once after MS
  --offline MS           simulated outage duration (default 3000)
  --client NAME          document demo identity (letters, digits, dash, underscore)
  --workspace NAME       main and secondary guest documents, F6 test transfer
  --origin-document NAME  open a JSON document on a shared guest connection
  --binary               MessagePack documents (requires a compatible server)
  --stats                log frames, bytes and input feedback time
  --surface ID=PATH      embed a trusted local .kui pack or directory
  --local-app ID=DIR     offer a trusted installed app in a separate window (document)
  --resource-lock FILE   trusted local publisher and digest pins (document)
  --resource-cache DIR   cache verified resource bytes by digest
  --layout-major N       supported layout package major (2 default, 1 legacy, 0 off)
  --outbox-dir DIR       keep unsent operations for this session or journal

F1/F2 lower/raise one-way latency by 25 ms, F3 cycles link profiles,
F4 cuts the socket and reconnects. Ctrl+1 through Ctrl+4 also work.
Both modes disconnect after 30 seconds without setup or frame acknowledgment.
If a slow link keeps reconnecting, use F3 or increase --kbps.
In document mode F5 or Ctrl+5 toggles optimistic control updates.
F6 or Ctrl+6 toggles a workspace transfer. In shared collection mode it drops
the next accepted shared write receipt and disconnects.
Shared collections support multiple viewers. Other apps accept one. The app lives until it exits or you stop serve.
Local TCP has no authentication or encryption. Use only for trusted demos.
";

pub fn address(s: &str) -> Result<SocketAddr, String> {
    let addr: SocketAddr = s
        .parse()
        .map_err(|_| format!("expected IP:PORT, got {s}"))?;
    if !addr.ip().is_loopback() {
        return Err("remote prototype accepts loopback addresses only".into());
    }
    Ok(addr)
}

const VERSION: &[u8; 8] = b"KUI-RM02";
const MAX_FRAME: usize = 16 << 20;
const MAX_INPUT: usize = 16 << 10;
const WINDOW: u64 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Viewport {
    // Echoed by the server. Equal dimensions can belong to different resizes.
    serial: u64,
    width: u32,
    height: u32,
    scale: f32,
}

impl Viewport {
    const MAX_SIDE: u32 = 8192;

    fn supported(self) -> bool {
        (1..=Self::MAX_SIDE).contains(&self.width)
            && (1..=Self::MAX_SIDE).contains(&self.height)
            && (0.5..=8.).contains(&self.scale)
    }
}

#[derive(Debug, Serialize, Deserialize)]
enum Input {
    Resize(Viewport),
    Applied(u64),
    Focus(bool),
    Move(f32, f32),
    Leave,
    Button {
        layout: u64,
        button: u32,
        down: bool,
        clicks: u8,
    },
    Scroll {
        x: f32,
        y: f32,
        lines: bool,
        begins: bool,
    },
    Modifiers(u32),
    Key {
        name: String,
        physical: String,
        location: String,
        text: String,
        mods: u32,
        down: bool,
        repeat: bool,
    },
    Preedit(String, Option<(usize, usize)>),
    Commit(String),
}

#[derive(Serialize, Deserialize)]
struct Request {
    // Echoed unchanged, in the viewer's monotonic clock.
    stamp: u64,
    input: Input,
}

fn invalid(e: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

fn packet(bytes: &[u8], limit: usize) -> io::Result<Vec<u8>> {
    if bytes.is_empty() || bytes.len() > limit {
        return Err(invalid("remote record exceeds budget"));
    }
    let mut buf = Vec::with_capacity(4 + bytes.len());
    buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    buf.extend_from_slice(bytes);
    Ok(buf)
}

fn read_packet(reader: &mut impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut len = [0; 4];
    reader.read_exact(&mut len)?;
    let n = u32::from_le_bytes(len) as usize;
    if n == 0 || n > limit {
        return Err(invalid("invalid record length"));
    }
    let mut buf = vec![0; n];
    reader.read_exact(&mut buf)?;
    Ok(buf)
}
