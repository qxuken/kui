//! Document mode has its own handshake. Only declarative data and typed
//! action arguments cross the socket. All Lua handlers live on the host.
mod checkpoint;
mod components;
mod host;
mod patch;
mod presentation;
mod reducer;
mod resources;
mod service;
mod shared;
mod surface;
mod viewer;
mod witness;
pub(crate) mod worker;

pub(crate) use host::Publisher;

// The shop asks the host to publish its own committed tip. No address,
// credentials or app data come from the guest.
pub(crate) fn confirm_publication(path: &std::path::Path) -> io::Result<()> {
    let point = witness::tip(path)?.encode()?;
    let ack = shared::exchange("KUI_CONFIRM_RELAY", point)?;
    if point != ack {
        return Err(invalid("mailbox did not confirm this history"));
    }
    Ok(())
}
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
    Origin,
    Call(Value),
    Pipe {
        stream: u32,
        command: Value,
        #[serde(default)]
        burst: bool,
    },
    Witness(witness::Point),
    Attach,
    Follow,
    FollowSlots,
    FollowLeased,
    Probe(u64),
    Renew(u64),
    Browser {
        serial: u64,
        code: String,
    },
    Join {
        client: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cursor: Option<[u64; 2]>,
    },
    Resume {
        client: String,
        epoch: String,
        pending: Value,
        watch: Value,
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
    // Projection revision spans connections. id and ack are socket-local.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision: Option<u64>,
    session: u64,
    id: u64,
    ack: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_rejected: Option<u64>,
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

const PACKED: &[u8] = b"KMB1";
const PACKED_LIMIT: usize = MAX_DOCUMENT + PACKED.len();
const DEFLATED: &[u8] = b"KMZ1";

fn packed<T: Serialize>(value: &T) -> io::Result<Vec<u8>> {
    let mut bytes = PACKED.to_vec();
    rmp_serde::encode::write_named(&mut bytes, value).map_err(invalid)?;
    Ok(bytes)
}

fn unpack<T: serde::de::DeserializeOwned>(mut data: &[u8]) -> io::Result<T> {
    let value = T::deserialize(&mut rmp_serde::Deserializer::new(&mut data)).map_err(invalid)?;
    if !data.is_empty() {
        return Err(invalid("trailing document bytes"));
    }
    Ok(value)
}

impl Request {
    fn decode(bytes: &[u8]) -> io::Result<Self> {
        match bytes.strip_prefix(PACKED) {
            Some(data) => unpack(data),
            None => serde_json::from_slice(bytes).map_err(invalid),
        }
    }
    fn encode(&self) -> io::Result<Vec<u8>> {
        packet(&serde_json::to_vec(self).map_err(invalid)?, MAX_INPUT)
    }
}

impl<T: Serialize + serde::de::DeserializeOwned> Snapshot<T> {
    fn encode(&self) -> io::Result<Vec<u8>> {
        let raw = serde_json::to_vec(self).map_err(invalid)?;
        Self::compress(&raw, &[])
    }
    fn binary(&self, compress: bool) -> io::Result<Vec<u8>> {
        let bytes = packed(self)?;
        if compress {
            Self::compress(&bytes[PACKED.len()..], DEFLATED)
        } else {
            packet(&bytes, PACKED_LIMIT)
        }
    }
    fn compress(raw: &[u8], prefix: &[u8]) -> io::Result<Vec<u8>> {
        if raw.len() > MAX_DOCUMENT {
            return Err(invalid("document too large"));
        }
        let mut z = ZlibEncoder::new(prefix.to_vec(), Compression::fast());
        z.write_all(raw)?;
        packet(&z.finish()?, MAX_FRAME)
    }
    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut raw = Vec::new();
        if let Some(data) = bytes.strip_prefix(PACKED) {
            if data.len() > MAX_DOCUMENT {
                return Err(invalid("document too large"));
            }
            return unpack(data);
        }
        let packed = bytes.strip_prefix(DEFLATED);
        ZlibDecoder::new(packed.unwrap_or(bytes))
            .take((MAX_DOCUMENT + 1) as u64)
            .read_to_end(&mut raw)?;
        if raw.len() > MAX_DOCUMENT {
            return Err(invalid("document too large"));
        }
        if packed.is_some() {
            return unpack(&raw);
        }
        serde_json::from_slice(&raw).map_err(invalid)
    }
}

// A stable control ID can outlive a choice or a slider bound. Both
// ends check the current declaration. App-specific validation stays in Lua.
enum ValueDomain {
    Choices(Vec<Value>),
    Slider(Option<kui_core::slider::SliderRange>),
}

impl ValueDomain {
    fn of(node: &Node) -> Option<Self> {
        let kui_document::Kind::Component(name) = &node.kind else {
            return None;
        };
        match name.as_str() {
            "kit/segmented" | "kit/select" | "kit/radio_group" => Some(Self::Choices(
                node.props
                    .get("options")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|o| o.get("disabled") != Some(&Value::Bool(true)))
                    .filter_map(|o| o.get("value").cloned())
                    .collect(),
            )),
            "kit/slider" => {
                // Kit supplies 0..1 and a hundredth of the span by
                // default. Use the core's decimal grid, including End.
                let number =
                    |k: &str, default| node.props.get(k).and_then(Value::as_f64).unwrap_or(default);
                let lo = number("min", 0.);
                let hi = number("max", 1.);
                let step = number("step", (hi - lo) / 100.) as f32;
                Some(Self::Slider(kui_core::slider::SliderRange::of(
                    &kui_core::spec::AccessSpec {
                        value_min: Some(lo as f32),
                        value_max: Some(hi as f32),
                        value_step: (step.is_finite() && step > 0.).then_some(step),
                        ..kui_core::spec::AccessSpec::EMPTY
                    },
                )))
            }
            _ => None,
        }
    }
    fn accepts(&self, value: &Value) -> bool {
        match self {
            Self::Choices(items) => items.contains(value),
            Self::Slider(None) => false,
            Self::Slider(Some(range)) => value.as_f64().is_some_and(|v| range.snap(v) == v),
        }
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
