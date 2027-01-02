//! Optional, pull-only resources. A legacy DOC1 peer ignores the offer.
//! Assets never advance the document base, frame credit or operation ACK.
use super::{Request, Snapshot, invalid, packet, patch::Body};
use base64::{Engine, engine::general_purpose::STANDARD};
use kui_document::{Kind, Node};
use ring::{digest, signature};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const BLOCK: usize = 4096;
const MAX: usize = 128 * 1024;
const TAG: &[u8] = b"KAR1";

#[derive(Deserialize)]
struct Envelope {
    body: String,
    signature: String,
}
#[derive(Deserialize)]
struct Catalog {
    format: u32,
    publisher: String,
    entries: Vec<Entry>,
}
#[derive(Deserialize, Debug, Clone)]
struct Entry {
    name: String,
    kind: String,
    major: u32,
    size: usize,
    digest: String,
}
#[derive(Deserialize)]
struct Policy {
    publisher: String,
    public_key: String,
    approved: BTreeMap<String, String>,
}

fn read(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let mut v = Vec::new();
    fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut v)?;
    if v.len() > limit {
        return Err(invalid("oversize asset"));
    }
    Ok(v)
}

impl Policy {
    fn verify(&self, offer: &Value) -> io::Result<Catalog> {
        let e: Envelope = serde_json::from_value(offer.clone()).map_err(invalid)?;
        if e.body.len() > 8192 {
            return Err(invalid("manifest size"));
        }
        let key = STANDARD.decode(&self.public_key).map_err(invalid)?;
        let sig = STANDARD.decode(e.signature).map_err(invalid)?;
        signature::UnparsedPublicKey::new(&signature::ED25519, key)
            .verify(
                &[b"kui-resources-v1\0".as_slice(), e.body.as_bytes()].concat(),
                &sig,
            )
            .map_err(|_| invalid("untrusted manifest"))?;
        let c: Catalog = serde_json::from_str(&e.body).map_err(invalid)?;
        if c.publisher != self.publisher || c.format != 1 || c.entries.len() > 8 {
            return Err(invalid("publisher or format mismatch"));
        }
        Ok(c)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Fetch {
    index: usize,
    major: u32,
    digest: String,
    offset: usize,
}

pub(super) enum Frame<T = Node> {
    View(Snapshot<T>),
    Chunk(Vec<u8>),
    Echo(u64),
    Browser(u64, Option<String>),
    Routed(u32, Option<Box<Frame<T>>>),
    Watch(Vec<u8>),
    Reply(Vec<u8>),
    Renewed(u64),
    Asset(Vec<u8>),
    Unavailable,
}
impl Frame<Body> {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        match self {
            Self::Unavailable => packet(b"KNO1", 4),
            Self::View(s) => s.encode(),
            Self::Renewed(seq) => packet(&[b"KRN1".as_slice(), &seq.to_le_bytes()].concat(), 12),
            Self::Asset(bytes) => packet(bytes, (32 << 10) + 44),
            Self::Reply(bytes) => packet(&[b"KRP1".as_slice(), bytes].concat(), (128 << 10) + 4),
            Self::Watch(bytes) => packet(&[b"KVS1".as_slice(), bytes].concat(), 65540),
            Self::Routed(stream, frame) => {
                let mut body = b"KMX1".to_vec();
                body.extend_from_slice(&stream.to_le_bytes());
                // An oversized projection resets only its own stream.
                if let Some(inner) = frame
                    && let Ok(bytes) = inner.encode()
                {
                    body.extend_from_slice(&bytes[4..]);
                }
                packet(&body, super::super::MAX_FRAME)
            }
            Self::Browser(seq, handle) => {
                let handle = handle.as_deref().unwrap_or_default();
                packet(
                    &[b"KBL1".as_slice(), &seq.to_le_bytes(), handle.as_bytes()].concat(),
                    76,
                )
            }
            Self::Echo(seq) => packet(&[b"KPE1".as_slice(), &seq.to_le_bytes()].concat(), 12),
            Self::Chunk(b) => packet(&[TAG, b].concat(), BLOCK + TAG.len()),
        }
    }
}

pub(super) fn decoder(
    retained: Option<std::sync::Arc<Snapshot>>,
) -> impl FnMut(&[u8]) -> io::Result<Frame> {
    let mut decode = super::patch::decoder(retained);
    move |bytes| match bytes.strip_prefix(TAG) {
        Some(b) if b.len() <= BLOCK => Ok(Frame::Chunk(b.to_vec())),
        Some(_) => Err(invalid("oversize resource chunk")),
        None if bytes == b"KNO1" => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "document unavailable on this origin",
        )),
        None if bytes.starts_with(b"KBL1") => {
            if !matches!(bytes.len(), 12 | 76) {
                return Err(invalid("invalid browser reply"));
            }
            let serial = u64::from_le_bytes(bytes[4..12].try_into().unwrap());
            let handle = if bytes.len() == 76 {
                Some(
                    std::str::from_utf8(&bytes[12..])
                        .map_err(invalid)?
                        .to_owned(),
                )
            } else {
                None
            };
            Ok(Frame::Browser(serial, handle))
        }
        None if bytes.len() == 12 && bytes.starts_with(b"KPE1") => Ok(Frame::Echo(
            u64::from_le_bytes(bytes[4..].try_into().unwrap()),
        )),
        None => decode(bytes).map(Frame::View),
    }
}

// The host chooses a local directory. No request ever contains a path.
pub(super) struct Server {
    pub offer: Value,
    files: Vec<(Entry, Vec<u8>)>,
}
impl Server {
    pub fn load(dir: &Path) -> io::Result<Self> {
        let offer: Value =
            serde_json::from_slice(&read(&dir.join("manifest.json"), 16384)?).map_err(invalid)?;
        let e: Envelope = serde_json::from_value(offer.clone()).map_err(invalid)?;
        let c: Catalog = serde_json::from_str(&e.body).map_err(invalid)?;
        let files = c
            .entries
            .into_iter()
            .take(8)
            .enumerate()
            .map(|(i, r)| {
                let bytes = read(&dir.join(format!("{i}.asset")), MAX).unwrap_or_default();
                (r, bytes)
            })
            .collect();
        Ok(Self { offer, files })
    }
    pub fn chunk(&self, req: Fetch) -> Vec<u8> {
        if let Some((r, bytes)) = self.files.get(req.index)
            && r.digest == req.digest
            && r.major == req.major
            && req.offset < bytes.len()
            && bytes.len() == r.size
        {
            return bytes[req.offset..(req.offset + BLOCK).min(bytes.len())].to_vec();
        }
        vec![]
    }
}

impl Entry {
    fn matches(&self, b: &[u8]) -> bool {
        b.len() == self.size && hex(digest::digest(&digest::SHA256, b).as_ref()) == self.digest
    }
}
fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter().fold(String::new(), |mut s, v| {
        write!(s, "{v:02x}").unwrap();
        s
    })
}

// Only fixed-size, passive layout fragments. No actions, scripts, opaque
// properties, resource references or even mutable component state.
fn decoration(n: &Node, depth: u8) -> bool {
    if matches!(&n.kind,Kind::Component(name) if name=="content") {
        return depth > 0 && n.events.is_empty() && n.props.is_empty() && n.groups.is_empty();
    }
    depth < 6
        && matches!(n.kind, Kind::Row | Kind::Column)
        && n.events.is_empty()
        && n.props.iter().all(|(k, v)| match k.as_str() {
            "width" | "height" | "gap" | "radius" => v.as_u64().is_some_and(|x| x <= 128),
            "bg" => v.as_str().is_some_and(|s| {
                s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
            }),
            "main_align" | "cross_align" => v == "center",
            _ => false,
        })
        && n.groups.iter().all(|(k, g)| {
            k.is_empty() && g.len() <= 32 && g.iter().all(|item| decoration(item, depth + 1))
        })
}

#[derive(Default)]
pub(super) struct Client {
    policy: Option<Policy>,
    cache: Option<PathBuf>,
    major: u32,
    queue: VecDeque<(usize, Entry)>,
    partial: Vec<u8>,
    pub layouts: BTreeMap<String, Node>,
    pub fonts: BTreeMap<String, String>,
    installed: BTreeMap<String, String>,
    status: BTreeMap<String, String>,
    pub received: usize,
}
impl Client {
    pub fn new(lock: Option<&Path>, cache: Option<PathBuf>, major: u32) -> Self {
        let policy = lock.and_then(|file| {
            let result = read(file, 8192).and_then(|b| serde_json::from_slice(&b).map_err(invalid));
            if let Err(e) = &result {
                eprintln!("kui: resource policy unavailable: {e}");
            }
            result.ok()
        });
        Self {
            policy,
            cache,
            major,
            ..Default::default()
        }
    }
    pub fn summary(&self) -> String {
        if self.status.is_empty() {
            return "Built-in resources".into();
        }
        self.status
            .values()
            .cloned()
            .collect::<Vec<_>>()
            .join("   ·   ")
    }
    pub fn begin(&mut self, offer: Option<&Value>, core: &mut kui_core::Core) {
        let previous = self.queue.front().map(|(_, r)| r.digest.clone());
        self.queue.clear();
        self.layouts.clear();
        self.fonts.clear();
        self.status.clear();
        self.received = 0;
        let Some(offer) = offer else {
            self.partial.clear();
            return;
        };
        let Some(policy) = &self.policy else { return };
        let c = match policy.verify(offer) {
            Err(e) => {
                eprintln!("kui: {e}, using built-ins");
                self.status
                    .insert("".into(), "Built-in · manifest refused".into());
                self.partial.clear();
                return;
            }
            Ok(c) => c,
        };
        for (index, r) in c.entries.into_iter().enumerate() {
            let abi = match r.kind.as_str() {
                "layout" => self.major,
                "font" => 1,
                _ => 0,
            };
            if r.major != abi
                || abi == 0
                || r.size == 0
                || r.size > MAX
                || r.digest.len() != 64
                || !r.digest.bytes().all(|b| b.is_ascii_hexdigit())
                || policy.approved.get(&r.name) != Some(&r.digest)
            {
                self.status.insert(
                    r.name.clone(),
                    format!("{} v{} unavailable", r.kind, r.major),
                );
                continue;
            }
            self.queue.push_back((index, r));
        }
        self.next(core);
        if previous.as_ref() != self.queue.front().map(|(_, r)| &r.digest) {
            self.partial.clear();
        }
    }
    fn next(&mut self, core: &mut kui_core::Core) {
        while let Some((_, r)) = self.queue.front() {
            let r = r.clone();
            let path = self.cache.as_ref().map(|p| p.join(&r.digest));
            if let Some(data) = path
                .and_then(|p| read(&p, r.size).ok())
                .filter(|b| r.matches(b))
            {
                self.finish(r, data, true, core);
            } else {
                self.status
                    .insert(r.name.clone(), format!("Loading {}…", r.kind));
                break;
            }
        }
    }
    pub fn request(&self) -> Option<Request> {
        self.queue.front().map(|(index, r)| {
            Request::Fetch(Fetch {
                index: *index,
                major: r.major,
                digest: r.digest.clone(),
                offset: self.partial.len(),
            })
        })
    }
    pub fn accept(&mut self, b: Vec<u8>, core: &mut kui_core::Core) -> io::Result<()> {
        let Some((_, r)) = self.queue.front() else {
            return Err(invalid("unexpected resource"));
        };
        self.received += b.len();
        if b.len() == BLOCK.min(r.size - self.partial.len()) {
            self.partial.extend_from_slice(&b);
            if self.partial.len() < r.size {
                self.status.insert(
                    r.name.clone(),
                    format!("{} {}%", r.kind, self.partial.len() * 100 / r.size),
                );
                return Ok(());
            }
        }
        let data = std::mem::take(&mut self.partial);
        self.finish(r.clone(), data, false, core);
        self.next(core);
        Ok(())
    }
    fn install_layouts(&mut self, package: &str, data: &[u8]) -> bool {
        let Ok(exports) = serde_json::from_slice::<BTreeMap<String, Node>>(data) else {
            return false;
        };
        if exports.is_empty()
            || exports.len() > 16
            || !exports
                .iter()
                .all(|(k, n)| super::valid_client(k) && decoration(n, 0))
        {
            return false;
        }
        for (name, node) in exports {
            self.layouts.insert(format!("{package}/{name}"), node);
        }
        true
    }

    fn finish(&mut self, r: Entry, data: Vec<u8>, cached: bool, core: &mut kui_core::Core) {
        self.queue.pop_front();
        let ok = r.matches(&data)
            && match r.kind.as_str() {
                "layout" => self.install_layouts(&r.name, &data),
                "font" => {
                    if !self.installed.contains_key(&r.digest)
                        && let Some(id) = core.add_font_data(data.clone())
                        && let Some(family) = core.font_family(id)
                    {
                        self.installed.insert(r.digest.clone(), family.to_owned());
                    }
                    self.installed
                        .get(&r.digest)
                        .map(|family| self.fonts.insert(r.name.clone(), family.clone()))
                        .is_some()
                }
                _ => false,
            };
        let state = if !ok {
            "fallback"
        } else if cached {
            "cached"
        } else {
            "verified"
        };
        eprintln!(
            "kui resource: {} v{} {state} ({} B)",
            r.name,
            r.major,
            data.len()
        );
        self.status
            .insert(r.name.clone(), format!("{} {state}", r.kind));
        if ok
            && !cached
            && let Some(dir) = &self.cache
        {
            let save = || -> io::Result<()> {
                fs::create_dir_all(dir)?;
                let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
                tmp.write_all(&data)?;
                tmp.persist(dir.join(&r.digest))?;
                Ok(())
            };
            if let Err(e) = save() {
                eprintln!("kui: resource cache unavailable: {e}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kui_core::Core;
    use serde_json::json;

    fn shop() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/kit/samples/shop")
    }
    fn client(cache: &Path, major: u32) -> Client {
        Client::new(
            Some(&shop().join("viewer-lock.json")),
            Some(cache.into()),
            major,
        )
    }
    #[test]
    fn fetch_tags_match_the_shop_bridge_lanes() {
        let request = Request::Fetch(Fetch {
            index: 0,
            major: 1,
            digest: String::new(),
            offset: 0,
        });
        assert!(request.encode().unwrap()[4..].starts_with(br#"{"Fetch":"#));
        assert!(
            super::super::packed(&request)
                .unwrap()
                .starts_with(b"KMB1\x81\xa5Fetch")
        );
    }

    fn block(server: &Server, c: &Client) -> Vec<u8> {
        let Request::Fetch(r) = c.request().unwrap() else {
            unreachable!()
        };
        server.chunk(r)
    }
    fn download(server: &Server, c: &mut Client, core: &mut Core) {
        for _ in 0..32 {
            if c.request().is_none() {
                return;
            }
            c.accept(block(server, c), core).unwrap();
        }
        panic!("download did not finish")
    }

    #[test]
    fn resume_verify_and_open_again_offline() {
        let server = Server::load(&shop().join("resources")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut core = Core::new();
        let mut c = client(dir.path(), 2);
        c.begin(Some(&server.offer), &mut core);
        c.accept(block(&server, &c), &mut core).unwrap();
        assert!(c.layouts.contains_key("print/seal"));
        c.accept(block(&server, &c), &mut core).unwrap();
        assert!(c.fonts.is_empty());
        c.begin(Some(&server.offer), &mut core);
        assert!(matches!(
            c.request(),
            Some(Request::Fetch(Fetch { offset: BLOCK, .. }))
        ));
        download(&server, &mut c, &mut core);
        assert_eq!(c.received, server.files[1].1.len() - BLOCK);
        assert_eq!(c.fonts["print/mono"], "Port Mono");
        let mut warm = client(dir.path(), 2);
        warm.begin(Some(&server.offer), &mut Core::new());
        assert!(warm.request().is_none());
        assert_eq!(warm.received, 0);
        assert_eq!(warm.layouts.len(), 2);
        assert_eq!(warm.fonts, c.fonts);
        // A stale cached package must not override the active ABI.
        let mut legacy = client(dir.path(), 1);
        legacy.begin(Some(&server.offer), &mut core);
        assert!(legacy.request().is_none() && legacy.layouts.is_empty());
        assert_eq!(legacy.fonts, c.fonts);
    }

    #[test]
    fn reject_bad_manifest_or_bytes_and_repair_cache() {
        let server = Server::load(&shop().join("resources")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut c = client(dir.path(), 2);
        let mut core = Core::new();
        let mut bad = server.offer.clone();
        bad["body"] = json!("{}");
        c.begin(Some(&bad), &mut core);
        assert!(c.request().is_none());
        c.begin(Some(&server.offer), &mut core);
        let mut wrong = block(&server, &c);
        wrong[0] ^= 1;
        c.accept(wrong, &mut core).unwrap();
        assert!(c.layouts.is_empty());
        let path = dir.path().join(&server.files[0].0.digest);
        assert!(!path.exists());
        download(&server, &mut c, &mut core);
        assert_eq!(c.fonts.len(), 1);
        fs::write(&path, b"corrupt").unwrap();
        c.begin(Some(&server.offer), &mut core);
        download(&server, &mut c, &mut core);
        assert_eq!(fs::read(path).unwrap(), server.files[0].1);
        c.begin(None, &mut core);
        assert!(c.layouts.is_empty() && c.fonts.is_empty());
    }

    #[test]
    fn control_slot_preserves_action_and_forbids_package_events() {
        let mut c = Client::default();
        let data = fs::read(shop().join("resources/0.asset")).unwrap();
        assert!(c.install_layouts("print", &data));
        let mut bad: Value = serde_json::from_slice(&data).unwrap();
        bad["rail"]["events"] = json!({"click":{"id":9}});
        assert!(!c.install_layouts("unknown", &serde_json::to_vec(&bad).unwrap()));
        let mut root: Node = serde_json::from_value(json!({
            "kind":"Column",
            "props":{"local_views":{"other":{"kind":"Row","groups":{"":[
                {"kind":"Row","props":{"local_slot":"n"}}]}}}},
            "groups":{"":[{"kind":{"Component":"kit/segmented"},
                "props":{"key":"n","resource_component":"print/rail","value":"3"},
                "events":{"change":{"id":42}}}]}
        }))
        .unwrap();
        let orig = root.groups[""][0].events.clone();
        super::super::presentation::project(&mut root, Some("other"), &c);
        assert_eq!(root.kind, Kind::Row);
        let child = &root.groups[""][0].groups[""][0];
        assert_eq!(child.events, orig);
        assert_eq!(child.props["value"], "3");
    }
}
