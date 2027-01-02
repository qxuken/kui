//! One admitted guest, independent DOC1 projections and latest-value streams.
//! Only this visitor's application exports are addressable. No KM01 grants.
mod adaptive;
use super::*;
use resources::Frame;
use std::collections::{BTreeMap, VecDeque};
use std::sync::mpsc::{SyncSender, TrySendError};

type Output = Frame<Body>;
type View = Rc<RefCell<Personal>>;
const WATCH_BYTES: usize = 64 << 10;

#[derive(Default)]
pub(super) struct Origin {
    high: u32,
    streams: BTreeMap<u32, Stream>,
    pending: VecDeque<Output>,
    turn: u32,
    interactive: u8,
    estimate: Option<adaptive::Estimate>,
    bulk_idle: Option<Instant>,
}

pub(super) struct Watch {
    epoch: u64,
    revision: u64,
    value: Value,
    grant: Option<Value>,
}

enum Source {
    Call,
    Asset(Asset),
    Document(View),
    Subscription(Rc<RefCell<Watch>>),
}

struct Stream {
    target: String,
    source: Source,
    cursor: Option<[u64; 2]>,
    previous: Option<Node>,
    sent: u64,
    applied: u64,
    ack: u64,
    stamp: u64,
    rejected: Option<u64>,
    published: Option<(u64, u64)>,
    last: Instant,
    checked: Option<(Instant, u64, Value)>,
}

#[derive(serde::Deserialize)]
struct Open {
    #[serde(default)]
    schedule: Option<String>,
    target: String,
    cursor: Option<[u64; 2]>,
}

pub(super) fn export(lua: &Lua, table: &str, name: &str) -> io::Result<Function> {
    lua.globals()
        .raw_get::<Table>(table)
        .and_then(|t| t.raw_get::<Function>(name))
        .map_err(invalid)
}

// Immutable, explicitly exported bytes. Never accept a client path or
// materialize a client-selected file. Each peer may pin one Lua string.
struct Asset {
    bytes: mlua::LuaString,
    hash: std::cell::OnceCell<ring::digest::Digest>,
    chunk: usize,
    offset: usize,
    adaptive: Option<Box<adaptive::Controller>>,
    window: u64,
    priority: bool,
}
impl Asset {
    fn open(lua: &Lua, name: &str, schedule: Option<&str>) -> io::Result<Self> {
        let (chunk, window, priority) = match schedule {
            Some("adaptive" | "cold") => (0, adaptive::WINDOW, true),
            Some("wide") => (32 << 10, 2, false),
            Some("limited") => (3 << 10, 4, true),
            Some("normal") => (16 << 10, 4, true),
            _ => return Err(invalid("invalid transfer schedule")),
        };
        let bytes = lua
            .globals()
            .raw_get::<Table>("session_assets")
            .and_then(|assets| assets.raw_get::<mlua::LuaString>(name))
            .map_err(invalid)?;
        if !(1..=4 << 20).contains(&bytes.as_bytes().len()) {
            return Err(invalid("asset size"));
        }

        Ok(Self {
            bytes,
            hash: Default::default(),
            chunk,
            offset: 0,
            adaptive: matches!(schedule, Some("adaptive" | "cold")).then(Box::default),
            window,
            priority,
        })
    }

    fn frame(&mut self, sent: u64, applied: u64) -> Option<Output> {
        let start = self.offset;
        let bytes = self.bytes.as_bytes();
        if start >= bytes.len() || sent - applied >= self.window {
            return None;
        }
        let chunk = self.adaptive.as_ref().map_or(self.chunk, |c| c.chunk);
        let mut block = Vec::with_capacity(chunk + 44);
        block.extend_from_slice(b"KAT1");
        block.extend_from_slice(&(start as u32).to_le_bytes());
        block.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        // Superseded opens never need to hash the export.
        let hash = self
            .hash
            .get_or_init(|| ring::digest::digest(&ring::digest::SHA256, &bytes));
        block.extend_from_slice(hash.as_ref());
        self.offset = (start + chunk).min(bytes.len());
        block.extend_from_slice(&bytes[start..self.offset]);
        if let Some(c) = &mut self.adaptive {
            c.sent(sent + 1, Instant::now());
        }
        Some(Frame::Asset(block))
    }
}

impl Origin {
    fn enqueue(&mut self, frame: Output) -> io::Result<()> {
        if self.pending.len() >= 32 {
            return Err(invalid("origin control backlog"));
        }
        self.pending.push_back(frame);
        Ok(())
    }

    fn open(
        &mut self,
        open: Open,
        views: &mut personal::Cache,
        main: &View,
        grant: &channel::Grant,
        lua: &Lua,
    ) -> io::Result<Stream> {
        // Match the local driver even when the sum of the per-source
        // limits exceeds the connection's total stream allowance.
        if self.streams.len() >= 5 {
            return Err(invalid("origin full"));
        }
        let target = open.target;
        let (kind, name) = target
            .split_once('/')
            .ok_or_else(|| invalid("missing target"))?;
        if !super::super::valid_client(name) || self.streams.values().any(|s| s.target == target) {
            return Err(invalid("invalid or busy target"));
        }
        if grant.bulk() && kind != "asset" {
            return Err(invalid("bulk accepts only assets"));
        }
        let source = match (kind, name) {
            ("asset", _)
                if !self
                    .streams
                    .values()
                    .any(|s| matches!(s.source, Source::Asset(_))) =>
            {
                let schedule = open.schedule.as_deref();
                let mut asset = Asset::open(lua, name, schedule)?;
                if let Some(hint) = self.estimate.take()
                    && schedule == Some("adaptive")
                    && let Some(controller) = &mut asset.adaptive
                {
                    controller.resume(hint, Instant::now());
                }
                Source::Asset(asset)
            }
            ("doc", "main") => {
                main.borrow_mut().invalidate();
                Source::Document(main.clone())
            }
            ("doc", _) => {
                if self
                    .streams
                    .values()
                    .any(|s| s.target.starts_with("doc/") && s.target != "doc/main")
                {
                    return Err(invalid("secondary document busy"));
                }
                export(lua, "session_documents", name)?;
                let view = views.open(&format!("{}/{}", grant.actor(), name))?;
                view.borrow_mut().document = Some(name.to_owned());
                Source::Document(view)
            }
            ("call", _)
                if !self
                    .streams
                    .values()
                    .any(|s| matches!(s.source, Source::Call)) =>
            {
                export(lua, "session_calls", name)?;
                Source::Call
            }
            ("watch", _) => {
                export(lua, "session_subscriptions", name)?;
                let mut main = main.borrow_mut();
                let cache = &mut main.watches;
                let watch = if let Some(i) = cache.iter().position(|(n, _)| n == name) {
                    cache.remove(i).unwrap().1
                } else {
                    if cache.len() == 2 {
                        let i = cache
                            .iter()
                            .position(|(_, w)| Rc::strong_count(w) == 1)
                            .ok_or_else(|| invalid("subscription limit"))?;
                        cache.remove(i);
                    }
                    let epoch = ring::rand::generate::<[u8; 8]>(&ring::rand::SystemRandom::new())
                        .map_err(invalid)?
                        .expose();
                    Rc::new(RefCell::new(Watch {
                        epoch: u64::from_le_bytes(epoch),
                        revision: 0,
                        value: Value::Null,
                        grant: None,
                    }))
                };
                cache.push_back((name.into(), watch.clone()));
                Source::Subscription(watch)
            }
            _ => return Err(invalid("unsupported projection")),
        };
        Ok(Stream {
            target,
            source,
            cursor: open.cursor,
            previous: None,
            sent: 0,
            applied: 0,
            ack: 0,
            stamp: 0,
            rejected: None,
            published: None,
            last: Instant::now(),
            checked: None,
        })
    }

    pub(super) fn accept(
        &mut self,
        req: Request,
        views: &mut personal::Cache,
        main: &View,
        grant: &channel::Grant,
        lua: &Lua,
    ) -> io::Result<bool> {
        let (id, cmd, burst) = match req {
            Request::Probe(seq) => {
                self.enqueue(Frame::Echo(seq))?;
                return Ok(false);
            }
            Request::Renew(seq) => {
                let renewed = grant.renew_origin()?;
                self.enqueue(if renewed {
                    Frame::Renewed(seq)
                } else {
                    Frame::Echo(seq)
                })?;
                return Ok(false);
            }
            Request::Pipe {
                stream,
                command,
                burst,
            } => (stream, command, burst),
            _ => return Err(invalid("expected origin envelope")),
        };
        if let Some(open) = cmd.get("Open") {
            if id <= self.high {
                return Err(invalid("stream IDs must increase"));
            }
            self.high = id;
            match serde_json::from_value(open.clone())
                .map_err(invalid)
                .and_then(|o| self.open(o, views, main, grant, lua))
            {
                Ok(stream) => {
                    self.streams.insert(id, stream);
                }
                Err(_) => self.enqueue(Frame::Routed(id, Some(Box::new(Frame::Unavailable))))?,
            }
        } else if let Some(s) = self.streams.get_mut(&id) {
            if cmd == "Close" {
                // The final digest is checked locally. Only keep a hint for
                // fully emitted transfers with substantial delivery feedback.
                if let Source::Asset(asset) = &s.source
                    && asset.offset == asset.bytes.as_bytes().len()
                    && let Some(controller) = &asset.adaptive
                {
                    self.estimate = controller.estimate(s.applied, s.last);
                }
                self.streams.remove(&id);
            } else {
                match serde_json::from_value(cmd)
                    .map_err(invalid)
                    .and_then(|r| s.command(r, burst, grant, lua))
                {
                    Ok((Some(reply), _)) => {
                        self.enqueue(Frame::Routed(id, Some(Box::new(reply))))?
                    }
                    Ok((None, true)) => {
                        // A change can affect every projection, including closed ones
                        // (they refresh unconditionally when reopened).
                        for stream in self.streams.values_mut() {
                            stream.checked = None;
                            if let Source::Asset(asset) = &mut stream.source
                                && let Some(c) = &mut asset.adaptive
                            {
                                c.active(Instant::now());
                            }
                            if let Source::Document(view) = &stream.source {
                                view.borrow_mut().invalidate();
                            }
                        }
                        return Ok(true);
                    }
                    Ok(_) => {}
                    Err(_) => {
                        self.streams.remove(&id);
                        self.enqueue(Frame::Routed(id, None))?;
                    }
                }
            }
        }
        Ok(false)
    }

    pub(super) fn publish(
        &mut self,
        parent: u64,
        lua: &Lua,
        grant: &channel::Grant,
        out: &SyncSender<Output>,
    ) -> io::Result<bool> {
        if !grant.active() {
            return Ok(false);
        }
        if grant.bulk() {
            if !self.streams.is_empty() {
                self.bulk_idle = None;
            } else if self.bulk_idle.get_or_insert_with(Instant::now).elapsed()
                >= Duration::from_secs(30)
            {
                return Ok(false);
            }
        }
        // Rotate the starting point. One outstanding snapshot per stream,
        // with latest-state coalescing while its consumer withholds credit.
        if let Some(frame) = self.pending.pop_front() {
            match out.try_send(frame) {
                Ok(()) => {}
                Err(TrySendError::Full(frame)) => {
                    self.pending.push_front(frame);
                    return Ok(true);
                }
                Err(_) => return Ok(false),
            }
        }
        let mut ids: Vec<_> = self.streams.keys().copied().collect();
        let start = ids.partition_point(|id| *id <= self.turn);
        ids.rotate_left(start);
        // Limit bulk bytes *before* they enter TCP. After three foreground
        // deliveries give the file a turn even under continuous input.
        let bulk = ids
            .iter()
            .copied()
            .find(|id| matches!(&self.streams[id].source,Source::Asset(a) if a.priority));
        if let Some(id) = bulk {
            ids.retain(|other| *other != id);
            if self.interactive >= 3 {
                ids.insert(0, id)
            } else {
                ids.push(id)
            }
        }
        for id in ids {
            let s = self.streams.get_mut(&id).unwrap();
            let frame = match s.next(parent, lua, grant) {
                Ok(None) => continue,
                Ok(Some(frame)) => Frame::Routed(id, Some(Box::new(frame))),
                Err(_) => {
                    self.streams.remove(&id);
                    Frame::Routed(id, None)
                }
            };
            // Avoid another host tick on idle paths. Never bypass control
            // replies or wait for a busy writer on the application thread.
            if self.pending.is_empty() {
                match out.try_send(frame) {
                    Ok(()) => {}
                    Err(TrySendError::Full(frame)) => self.enqueue(frame)?,
                    Err(_) => return Ok(false),
                }
            } else {
                self.enqueue(frame)?;
            }
            if bulk == Some(id) {
                self.interactive = 0;
            } else {
                self.turn = id;
                self.interactive = self.interactive.saturating_add(1);
            }
            break;
        }
        Ok(true)
    }
}

impl Stream {
    fn command(
        &mut self,
        req: Request,
        burst: bool,
        grant: &channel::Grant,
        lua: &Lua,
    ) -> io::Result<(Option<Output>, bool)> {
        match req {
            Request::Call(body) if matches!(self.source, Source::Call) && self.sent == 0 => {
                // One call per stream. The export checks the live principal on
                // every request and owns persistence, idempotency and conflict rules.
                self.sent = 1;
                let name = self.target.strip_prefix("call/").unwrap();
                let ctx = lua.to_value(&grant.context()?).map_err(invalid)?;
                let input = serde_json::to_string(&body).map_err(invalid)?;
                let reply = export(lua, "session_calls", name)?
                    .call::<mlua::LuaString>((ctx, input))
                    .map_err(invalid)?;
                if reply.as_bytes().len() > 128 << 10 || !grant.active() {
                    return Err(invalid("reply unavailable"));
                }
                return Ok((Some(Frame::Reply(reply.as_bytes().to_vec())), false));
            }
            Request::Applied(id)
                if id > self.applied
                    && id <= self.sent
                    && (id == self.sent || matches!(self.source, Source::Asset(_))) =>
            {
                self.applied = id;
                self.last = Instant::now();
                if let Source::Asset(asset) = &mut self.source
                    && let Some(c) = &mut asset.adaptive
                {
                    c.applied(id, self.last, burst);
                }
            }
            Request::Probe(seq) => return Ok((Some(Frame::Echo(seq)), false)),
            Request::Browser { serial, code } if self.target == "doc/main" && self.sent > 0 => {
                return Ok((
                    Some(Frame::Browser(serial, grant.launch_browser(&code).ok())),
                    false,
                ));
            }
            Request::Invoke {
                id,
                data,
                seq,
                stamp,
            } if self.sent > 0 && seq > self.ack => {
                let Source::Document(ref view) = self.source else {
                    return Err(invalid("read only"));
                };
                let mut view = view.borrow_mut();
                // Credit limits publication only. Another stream or a grant
                // change may have removed this action since the last publish.
                view.refresh_for_action(lua, grant)?;
                self.ack = seq;
                self.stamp = stamp;
                if let Some(msg) = view.state.message(id, data) {
                    view.update(lua, grant, msg)?;
                } else {
                    self.rejected = Some(seq);
                }
                return Ok((None, true));
            }
            _ => return Err(invalid("invalid stream command")),
        }
        Ok((None, false))
    }

    fn next(
        &mut self,
        parent: u64,
        lua: &Lua,
        grant: &channel::Grant,
    ) -> io::Result<Option<Output>> {
        if matches!(self.source, Source::Call) {
            return if self.last.elapsed() > Duration::from_secs(30) {
                Err(invalid("expired call"))
            } else {
                Ok(None)
            };
        }
        if let Source::Asset(asset) = &mut self.source {
            if self.last.elapsed() > Duration::from_secs(30) {
                return Err(invalid("stalled transfer"));
            }
            let frame = asset.frame(self.sent, self.applied);
            self.sent += u64::from(frame.is_some());
            return Ok(frame);
        }
        if self.sent != self.applied {
            return if self.last.elapsed() > Duration::from_secs(30) {
                Err(invalid("stalled stream"))
            } else {
                Ok(None)
            };
        }
        let (revision, frame) = match &self.source {
            Source::Asset(_) | Source::Call => unreachable!(),
            Source::Document(view) => {
                let mut p = view.borrow_mut();
                p.refresh(lua, grant, parent)?;
                let rev = p.state.revision;
                if self.published == Some((rev, self.ack)) {
                    return Ok(None);
                }
                let root = p.state.root.as_ref().unwrap();
                let body = self
                    .cursor
                    .take()
                    .and_then(|c| p.resume(c))
                    .unwrap_or_else(|| Body::next(self.previous.as_ref(), root, self.sent, false));
                self.previous = Some(root.clone());
                (
                    rev,
                    Frame::View(Snapshot {
                        session: p.epoch,
                        revision: Some(rev),
                        id: self.sent + 1,
                        ack: self.ack,
                        stamp: std::mem::take(&mut self.stamp),
                        last_rejected: self.rejected.take(),
                        offer: None,
                        root: body,
                    }),
                )
            }
            Source::Subscription(watch) => {
                if self.checked.as_ref().is_some_and(|(t, r, _)| {
                    *r == parent && t.elapsed() < Duration::from_millis(150)
                }) {
                    return Ok(None);
                }
                let ctx = grant.context()?;
                let unchanged = self
                    .checked
                    .as_ref()
                    .is_some_and(|(_, r, c)| *r == parent && c == &ctx);
                self.checked = Some((Instant::now(), parent, ctx.clone()));
                if unchanged {
                    return Ok(None);
                }
                let name = self.target.strip_prefix("watch/").unwrap();
                let v = export(lua, "session_subscriptions", name)?
                    .call::<mlua::Value>(lua.to_value(&ctx).map_err(invalid)?)
                    .map_err(invalid)?;
                let value: Value = lua.from_value(v).map_err(invalid)?;
                if serde_json::to_vec(&value).map_err(invalid)?.len() > WATCH_BYTES - 256 {
                    return Err(invalid("watch value too large"));
                }
                let mut w = watch.borrow_mut();
                if w.revision == 0 || w.value != value || w.grant.as_ref() != ctx.get("grant") {
                    w.revision += 1;
                    w.value = value;
                    w.grant = ctx.get("grant").cloned();
                }
                if self.published == Some((w.revision, 0)) {
                    return Ok(None);
                }
                let mut msg =
                    serde_json::json!({"id":self.sent+1,"session":w.epoch,"revision":w.revision});
                if self.cursor.take() == Some([w.epoch, w.revision]) {
                    msg["same"] = true.into();
                } else {
                    msg["value"] = w.value.clone();
                }
                (
                    w.revision,
                    Frame::Watch(serde_json::to_vec(&msg).map_err(invalid)?),
                )
            }
        };
        self.sent += 1;
        self.last = Instant::now();
        self.published = Some((revision, self.ack));
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_blocks_keep_offsets_across_partial_credit() {
        let lua = Lua::new();
        let exports = lua.create_table().unwrap();
        let bytes = (0..50_001).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        exports
            .set("demo", lua.create_string(&bytes).unwrap())
            .unwrap();
        lua.globals().set("session_assets", exports).unwrap();
        let mut asset = Asset::open(&lua, "demo", Some("adaptive")).unwrap();
        let digest = ring::digest::digest(&ring::digest::SHA256, &bytes);
        let mut copy = Vec::new();
        let mut sent = 0;
        let mut applied = 0;
        while copy.len() < bytes.len() {
            if sent - applied == 4 {
                assert!(asset.frame(sent, applied).is_none());
                applied += 2;
                asset
                    .adaptive
                    .as_mut()
                    .unwrap()
                    .applied(applied, Instant::now(), false);
            }
            let Some(Frame::Asset(block)) = asset.frame(sent, applied) else {
                panic!("missing block with credit");
            };
            assert_eq!(block[4..8], (copy.len() as u32).to_le_bytes());
            assert_eq!(block[8..12], (bytes.len() as u32).to_le_bytes());
            assert_eq!(&block[12..44], digest.as_ref());
            copy.extend_from_slice(&block[44..]);
            sent += 1;
        }
        assert_eq!(copy, bytes);
        assert!(asset.frame(sent, sent).is_none());
    }

    #[test]
    fn public_assets_are_named_and_credit_bounds_queueing() {
        let lua = Lua::new();
        let exports = lua.create_table().unwrap();
        exports
            .set("demo", lua.create_string(vec![42; 25001]).unwrap())
            .unwrap();
        exports.set("empty", "").unwrap();
        lua.globals().set("session_assets", exports).unwrap();
        assert!(Asset::open(&lua, "missing", Some("normal")).is_err());
        assert!(Asset::open(&lua, "empty", Some("normal")).is_err());
        assert!(Asset::open(&lua, "demo", Some("unbounded")).is_err());
        let mut asset = Asset::open(&lua, "demo", Some("limited")).unwrap();
        assert!(asset.hash.get().is_none());
        for id in 0..4 {
            assert!(asset.frame(id, 0).is_some());
        }
        assert!(asset.frame(4, 0).is_none());
        let Some(Frame::Asset(block)) = asset.frame(4, 1) else {
            panic!("credit did not release the next block")
        };
        assert_eq!(block.len(), 44 + 3072);
        assert_eq!(block[4..8], (4u32 * 3072).to_le_bytes());
        for id in 5..8 {
            assert!(asset.frame(id, id).is_some());
        }
        let Some(Frame::Asset(last)) = asset.frame(8, 8) else {
            panic!("missing tail")
        };
        assert_eq!(last.len(), 44 + 25001 - 8 * 3072);
        assert_eq!(last[8..44], block[8..44]);
        assert!(asset.frame(9, 9).is_none());
    }
}
