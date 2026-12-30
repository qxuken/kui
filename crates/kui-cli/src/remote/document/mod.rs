//! Document mode has its own handshake. Only declarative data and typed
//! action arguments cross the socket. All Lua handlers live on the host.
mod components;
mod host;
mod patch;
mod presentation;
mod resources;
mod service;
mod surface;
mod viewer;
pub(crate) mod worker;

pub(crate) use host::Publisher;
pub(super) use viewer::connect;

use super::{MAX_FRAME, MAX_INPUT, invalid, packet};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use kui_document::{ActionId, Node};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, Read, Write};

const VERSION: &[u8; 8] = b"KUI-DOC1";
const MAX_DOCUMENT: usize = 4 << 20;

#[derive(Debug, Serialize, Deserialize)]
enum Request {
    Attach,
    Follow,
    FollowLeased,
    Probe(u64),
    Join {
        client: String,
    },
    Applied(u64),
    Fetch(resources::Fetch),
    Invoke {
        id: ActionId,
        data: Value,
        seq: u64,
        stamp: u64,
    },
}

#[derive(Clone, Serialize, Deserialize)]
struct Snapshot<T = Node> {
    session: u64,
    id: u64,
    ack: u64,
    stamp: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    offer: Option<Value>,
    root: T,
}

pub(super) fn valid_client(name: &str) -> bool {
    (1..=24).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

impl Request {
    fn encode(&self) -> io::Result<Vec<u8>> {
        packet(&serde_json::to_vec(self).map_err(invalid)?, MAX_INPUT)
    }
}

impl<T: Serialize + serde::de::DeserializeOwned> Snapshot<T> {
    fn encode(&self) -> io::Result<Vec<u8>> {
        let raw = serde_json::to_vec(self).map_err(invalid)?;
        if raw.len() > MAX_DOCUMENT {
            return Err(invalid("document too large"));
        }
        let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
        z.write_all(&raw)?;
        packet(&z.finish()?, MAX_FRAME)
    }
    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut raw = Vec::new();
        ZlibDecoder::new(bytes)
            .take((MAX_DOCUMENT + 1) as u64)
            .read_to_end(&mut raw)?;
        if raw.len() > MAX_DOCUMENT {
            return Err(invalid("document too large"));
        }
        serde_json::from_slice(&raw).map_err(invalid)
    }
}

// Explicit prototype vocabulary. Unknown providers cannot silently run
// local extension code. Browse needs a future two-sided I/O contract.
fn supported(name: &str) -> bool {
    matches!(
        name,
        "kui/collection"
            | "kit/settings"
            | "kit/toolbar"
            | "kit/statusbar"
            | "kit/split"
            | "kit/panel"
            | "kit/button"
            | "kit/divider"
            | "kit/badge"
            | "kit/radio_group"
            | "kit/checkbox"
            | "kit/search"
            | "kit/text_field"
            | "kit/text_area"
            | "kit/switch"
            | "kit/segmented"
            | "kit/slider"
            | "kit/select"
            | "kit/notice"
            | "kit/empty"
            | "kit/dialog"
            | "kit/toast"
            | "kit/toaster"
            | "kit/code"
    )
}

#[cfg(feature = "surface-wasm")]
mod wasm;
