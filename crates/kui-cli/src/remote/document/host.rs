pub(super) mod local;
mod origin;
mod personal;
use super::super::{WINDOW, channel, invalid, server::Transport};
use super::{Request, Snapshot, VERSION, patch::Body, resources, supported};
use kui_document::{Action, ActionId, Binding, Kind, Node};
use kui_native::{App, HeadlessRunner};
use mlua::{Function, Lua, LuaSerdeExt, Table};
use personal::Personal;
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::HashMap,
    io,
    net::SocketAddr,
    rc::Rc,
    sync::mpsc::TryRecvError,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// A handler is a server-owned message template. The peer only fills its
/// indicated event slot. In particular it cannot replace the message kind.
struct Handler {
    event: String,
    message: Value,
    binding: Option<Binding>,
    enabled: bool,
    text_submit: bool,
    domain: Option<super::ValueDomain>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum Assignment {
    Flag(bool),
    Text(String),
}

// An installed collection provider has one request slot. Only these fields
// can be supplied by the viewer. Actor, page size and authority stay here.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum CollectionRequest {
    Watch {
        op: String,
        source: String,
        starts: Vec<u32>,
        since: u64,
    },
    Recover {
        op: String,
        source: String,
    },
    Page {
        op: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        start: u32,
    },
    Append {
        op: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        values: std::collections::BTreeMap<String, String>,
    },
    Set {
        op: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        id: u32,
        field: String,
        value: Assignment,
        #[serde(skip_serializing_if = "Option::is_none")]
        base: Option<u32>,
    },
}

/// Reuse the receiver's decoder before the viewer replays a saved write.
/// Reserve 1 KiB for the resume watch, identity and request envelope.
pub(super) fn replayable_write(data: &Value) -> bool {
    let op = match serde_json::from_value::<CollectionRequest>(data.clone()) {
        Ok(CollectionRequest::Append { op, .. } | CollectionRequest::Set { op, .. }) => op,
        _ => return false,
    };
    !op.is_empty()
        && op.len() <= 80
        && serde_json::to_vec(data).is_ok_and(|b| b.len() <= super::super::MAX_INPUT - 1024)
}

#[derive(Default)]
struct Registry {
    next: ActionId,
    keys: HashMap<String, ActionId>,
    handlers: HashMap<ActionId, Handler>,
}

fn binding(kind: &Kind, event: &str) -> Option<Binding> {
    let Kind::Component(name) = kind else {
        return None;
    };
    let (property, field, draft) = match (name.as_str(), event) {
        ("kit/search" | "kit/text_field" | "kit/text_area", "change") => ("value", "text", true),
        ("kit/switch", "toggle") => ("on", "on", false),
        ("kit/checkbox", "toggle") => ("checked", "checked", false),
        ("kit/slider" | "kit/radio_group" | "kit/segmented" | "kit/select", "change") => {
            ("value", "value", false)
        }
        ("kit/split", "resize") => ("fraction", "fraction", false),
        _ => return None,
    };
    Some(Binding {
        property: property.into(),
        field: field.into(),
        draft,
    })
}

struct Builder<'a> {
    lua: &'a Lua,
    old: &'a Registry,
    new: Registry,
}
impl Builder<'_> {
    fn children(&mut self, list: &Table, path: &str, depth: usize) -> mlua::Result<Vec<Node>> {
        let mut out = Vec::new();
        for (i, child) in list.sequence_values::<Table>().enumerate() {
            out.push(self.node(child?, &format!("{path}/{i}"), depth + 1)?);
        }
        Ok(out)
    }
    fn node(&mut self, t: Table, path: &str, depth: usize) -> mlua::Result<Node> {
        if depth > 32 {
            return Err(mlua::Error::runtime("document too deep"));
        }
        let kind = match t.get::<String>("type")?.as_str() {
            "row" => Kind::Row,
            "column" => Kind::Column,
            "text" => Kind::Text,
            "menu_bar" => Kind::MenuBar,
            "component" => {
                let name = t.get::<String>("name")?;
                if !supported(&name) {
                    return Err(mlua::Error::runtime(format!(
                        "unsupported component {name}"
                    )));
                }
                Kind::Component(name)
            }
            other => {
                return Err(mlua::Error::runtime(format!(
                    "unsupported document node {other}"
                )));
            }
        };
        let component = matches!(kind, Kind::Component(_));
        let props = if component {
            t.get::<Option<Table>>("props")?
                .unwrap_or(self.lua.create_table()?)
        } else {
            t.clone()
        };
        let key = props
            .get::<Option<String>>("key")?
            .unwrap_or_else(|| path.to_owned());
        let enabled = !props.get::<bool>("disabled")?;
        let mut node = Node {
            kind,
            props: Default::default(),
            events: Default::default(),
            groups: Default::default(),
        };
        for pair in props.pairs::<mlua::Value, mlua::Value>() {
            let (name, value) = pair?;
            let mlua::Value::String(name) = name else {
                continue;
            };
            let name = name.to_str()?;
            if matches!(name.as_ref(), "type" | "window_title" | "browse") {
                continue;
            }
            if name == "local_views" {
                // Alternate layouts contain inert placements. Stateful controls
                // come from the primary tree by key, so only one action exists.
                let mut views = serde_json::Map::new();
                for pair in value
                    .as_table()
                    .ok_or_else(|| mlua::Error::runtime("expected layouts"))?
                    .clone()
                    .pairs::<String, Table>()
                {
                    let (view, tree) = pair?;
                    let mut layout = Builder {
                        lua: self.lua,
                        old: self.old,
                        new: Registry::default(),
                    };
                    let child = layout.node(tree, path, depth + 1)?;
                    if !layout.new.handlers.is_empty() {
                        return Err(mlua::Error::runtime("use local_slot for controls"));
                    }
                    views.insert(
                        view,
                        serde_json::to_value(child).map_err(mlua::Error::external)?,
                    );
                }
                node.props.insert(name.to_string(), Value::Object(views));
                continue;
            }
            let v: Value = self.lua.from_value(value)?;
            if let Some(event) = name.strip_prefix("on_") {
                if event == "collection"
                    && !matches!(&node.kind, Kind::Component(s) if s == "kui/collection")
                {
                    return Err(mlua::Error::runtime(
                        "collection request outside collection",
                    ));
                }
                if !v.is_object() {
                    return Err(mlua::Error::runtime(
                        "document handlers need a message table",
                    ));
                }
                // Keep IDs while the same declaration remains mounted.
                let identity = format!("{:?}/{key:?}/{event}/{v}", node.kind);
                if self.new.keys.contains_key(&identity) {
                    return Err(mlua::Error::runtime(format!(
                        "ambiguous document key {key}"
                    )));
                }
                let id = self.old.keys.get(&identity).copied().unwrap_or_else(|| {
                    self.new.next += 1;
                    self.new.next
                });
                let mut binding = binding(&node.kind, event);
                // Only the app can opt a value setter into offline replay.
                // Buttons and other non-idempotent commands stay online-only.
                if v.get("remote_draft") == Some(&Value::Bool(true)) {
                    let b = binding.as_mut().ok_or_else(|| {
                        mlua::Error::runtime("remote_draft requires a value binding")
                    })?;
                    b.draft = true;
                }
                self.new.keys.insert(identity, id);
                self.new.handlers.insert(
                    id,
                    Handler {
                        event: event.into(),
                        message: v,
                        binding: binding.clone(),
                        enabled,
                        domain: None,
                        text_submit: event == "submit"
                            && matches!(&node.kind, Kind::Component(s) if matches!(s.as_str(), "kit/search" | "kit/text_field")),
                    },
                );
                node.events.insert(event.into(), Action { id, binding });
            } else {
                node.props.insert(name.to_string(), v);
            }
        }
        if let Some(action) = node.events.get("change")
            && let Some(handler) = self.new.handlers.get_mut(&action.id)
        {
            handler.domain = super::ValueDomain::of(&node);
        }
        let kids = if component {
            t.get::<Option<Table>>("children")?
        } else {
            Some(t)
        };
        if let Some(kids) = kids {
            let children = self.children(&kids, path, depth)?;
            if !children.is_empty() {
                node.groups.insert(String::new(), children);
            }
            if component {
                for pair in kids.pairs::<mlua::Value, mlua::Value>() {
                    let (k, v) = pair?;
                    if let (mlua::Value::String(k), mlua::Value::Table(group)) = (k, v) {
                        let k = k.to_str()?.to_string();
                        node.groups.insert(
                            k.clone(),
                            self.children(&group, &format!("{path}/{k}"), depth)?,
                        );
                    }
                }
            }
        }
        Ok(node)
    }
}

#[derive(Default)]
struct State {
    registry: Registry,
    root: Option<Node>,
    revision: u64,
    error: Option<String>,
}
impl State {
    fn shared(&self) -> bool {
        self.root.as_ref().is_some_and(|root| {
            matches!(&root.kind, Kind::Component(name) if name == "kui/collection")
                && root.props.get("shared") == Some(&Value::Bool(true))
        })
    }

    fn capture(&mut self, lua: &Lua, table: Table) -> mlua::Result<()> {
        self.capture_interaction(lua, table, None).map(drop)
    }

    fn capture_interaction(
        &mut self,
        lua: &Lua,
        table: Table,
        interaction: Option<Value>,
    ) -> mlua::Result<Option<Node>> {
        let mut b = Builder {
            lua,
            old: &self.registry,
            new: Registry {
                next: self.registry.next,
                ..Default::default()
            },
        };
        let mut root = b.node(table, "root", 0)?;
        // Only native authority can attach interaction metadata. Include it
        // in the comparison even when the app's entire tree is unchanged.
        root.props.remove("kui_interaction");
        if let Some(prompt) = interaction {
            root.props.insert("kui_interaction".into(), prompt);
        }
        self.registry = b.new;
        if self.root.as_ref() != Some(&root) {
            self.revision += 1;
            return Ok(self.root.replace(root));
        }
        Ok(None)
    }
    fn message(&self, id: ActionId, data: Value) -> Option<Value> {
        let h = self.registry.handlers.get(&id)?;
        if !h.enabled {
            return None;
        }
        let mut message = h.message.clone();
        if let Some(b) = &h.binding {
            let v = data.get(&b.field)?;
            let valid = match b.field.as_str() {
                "text" => v.is_string(),
                "on" | "checked" => v.is_boolean(),
                "fraction" => v.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n)),
                "value" => {
                    (v.is_string() || v.is_number())
                        && h.domain.as_ref().is_some_and(|domain| domain.accepts(v))
                }
                _ => false,
            };
            if !valid {
                return None;
            }
            message[&h.event] = serde_json::json!({(&b.field):v});
        } else if h.text_submit {
            message["submit"] = serde_json::json!({"text":data.get("text")?.as_str()?});
        } else if h.event == "collection" {
            let req = serde_json::from_value::<CollectionRequest>(data).ok()?;
            message["collection"] = serde_json::to_value(req).ok()?;
        } else if h.event == "menu" {
            message["menu"] = serde_json::json!({"item":data.get("item")?.as_str()?});
        }
        Some(message)
    }
}

pub(crate) struct Publisher {
    lua: Lua,
    state: Rc<RefCell<State>>,
}
impl Publisher {
    pub(crate) fn install(lua: &Lua) -> mlua::Result<Self> {
        let state = Rc::new(RefCell::new(State::default()));
        let capture = state.clone();
        lua.globals().set("remote_document", true)?;
        let view = lua.globals().get::<Function>("view")?;
        // Keep the runner's ordinary tasks, environment and lifecycle, but
        // stop before the Kit fills. Only the viewer expands the components.
        lua.globals().set(
            "view",
            lua.create_function(move |lua, args: mlua::MultiValue| {
                let result = view
                    .call::<Table>(args)
                    .and_then(|root| capture.borrow_mut().capture(lua, root));
                if let Err(e) = result {
                    capture.borrow_mut().error = Some(e.to_string());
                }
                lua.globals().get::<Function>("column")?.call::<Table>(())
            })?,
        )?;
        Ok(Self {
            lua: lua.clone(),
            state,
        })
    }

    pub(crate) fn serve<A: App>(
        self,
        mut runner: HeadlessRunner<A>,
        addr: SocketAddr,
        enrolled: Option<channel::Listener>,
    ) -> Result<(), String> {
        let secure = enrolled.is_some();
        let listener = match enrolled {
            Some(l) => l,
            None => channel::Listener::local(addr).map_err(|e| e.to_string())?,
        };
        let session = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;
        let assets = std::env::var_os("KUI_RESOURCE_DIR")
            .filter(|_| !secure)
            .and_then(|dir| {
                resources::Server::load(std::path::Path::new(&dir))
                    .map_err(|e| eprintln!("kui serve: resources unavailable: {e}"))
                    .ok()
            });
        let visitors = listener.visitors();
        if visitors
            && ["session_view", "session_update"]
                .iter()
                .any(|key| self.lua.globals().get::<Function>(*key).is_err())
        {
            return Err("visitor sites require session_view and session_update".into());
        }
        let mut views = personal::Cache::default();
        let mut peers: Vec<Peer> = Vec::new();
        loop {
            let ready = !secure || self.state.borrow().root.is_some();
            if ready
                && (peers.is_empty()
                    || (visitors && peers.len() < 10)
                    || (peers.len() < 8 && self.state.borrow().shared()))
            {
                match listener.accept(|g| busy(&peers, g)) {
                    Ok((s, grant)) => {
                        // Pin the response encoding to the first request on this connection.
                        let binary = std::sync::Arc::new(std::sync::OnceLock::new());
                        let choice = binary.clone();
                        let bulk = grant.as_ref().is_some_and(channel::Grant::bulk);
                        let io = Transport::start(
                            s,
                            VERSION,
                            super::super::MAX_INPUT + 128,
                            move |b| {
                                let packed = b.starts_with(super::PACKED);
                                if *choice.get_or_init(|| packed) != packed {
                                    return Err(invalid("document codec changed"));
                                }
                                let req = Request::decode(b)?;
                                if bulk
                                    && !matches!(
                                        req,
                                        Request::Origin
                                            | Request::Pipe { .. }
                                            | Request::Probe(_)
                                            | Request::Renew(_)
                                    )
                                {
                                    return Err(invalid("expected bulk origin"));
                                }
                                let limit = super::super::MAX_INPUT;
                                let size = match &req {
                                    Request::Pipe { command, .. } => {
                                        serde_json::to_vec(command).map_err(invalid)?.len()
                                    }
                                    _ => b.len(),
                                };
                                if size > limit {
                                    return Err(invalid("input too large"));
                                }
                                Ok(req)
                            },
                            move |frame: &resources::Frame<Body>| {
                                if let resources::Frame::View(s) = frame
                                    && binary.get() == Some(&true)
                                {
                                    return s.binary(true);
                                }
                                frame.encode()
                            },
                        )
                        .map_err(|e| e.to_string())?;
                        let personal = if let Some(g) = grant.as_ref().filter(|g| g.bulk()) {
                            peers
                                .iter()
                                .find(|p| !p.bulk() && p.client == g.actor())
                                .and_then(|p| p.personal.clone())
                        } else {
                            grant
                                .as_ref()
                                .filter(|g| g.visitor())
                                .map(|g| views.open(g.actor()))
                                .transpose()
                                .map_err(|e| e.to_string())?
                        };
                        let session = personal.as_ref().map_or(session, |p| p.borrow().epoch);
                        peers.push(Peer {
                            personal,
                            origin: None,
                            cursor: None,
                            history: std::env::var_os("KUI_DEMO_HISTORY")
                                .filter(|_| !secure)
                                .map(Into::into),
                            blocked: None,
                            client: grant.as_ref().map_or("Local", channel::Grant::actor).into(),
                            grant,
                            assets: assets.as_ref(),
                            replies: Default::default(),
                            watch: None,
                            checked: 0,
                            io,
                            session,
                            last: Instant::now(),
                            lease: None,
                            attached: false,
                            sent: 0,
                            applied: 0,
                            ack: 0,
                            last_rejected: None,
                            stamp: 0,
                            published: None,
                            follow: false,
                            slots: false,
                            previous: None,
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            peers.retain_mut(|peer| match peer.drain(&self, &mut views) {
                Ok(changed) => {
                    if changed {
                        runner.waker().wake();
                    }
                    true
                }
                Err(e) => {
                    eprintln!("kui serve: {e}, app retained");
                    false
                }
            });
            remove_orphans(&mut peers);
            let wait = if peers.is_empty() { 40 } else { 4 };
            if !runner.turn_until(Instant::now() + Duration::from_millis(wait)) {
                return Ok(());
            }
            let mut state = self.state.borrow_mut();
            if let Some(e) = state.error.take() {
                return Err(e);
            }
            if state.root.is_some() {
                listener.check(state.shared())?;
            }
            peers.retain_mut(|p| match p.publish(&state, &self.lua) {
                Ok(keep) => keep,
                Err(e) => {
                    eprintln!("kui serve: {e}");
                    false
                }
            });
            remove_orphans(&mut peers);
        }
    }
}

// Two extra resident peers leave space for eight visitors and transient
// handoffs. A bulk connection only accompanies an admitted, live origin.
fn busy(peers: &[Peer], grant: &channel::Grant) -> bool {
    let bulk = peers.iter().filter(|p| p.bulk()).count();
    let same = |p: &&Peer| p.client == grant.actor();
    if grant.bulk() {
        bulk >= 2
            || peers.iter().filter(same).any(Peer::bulk)
            || !peers.iter().filter(same).any(|p| {
                !p.bulk()
                    && p.origin.is_some()
                    && p.grant.as_ref().is_some_and(channel::Grant::active)
            })
    } else {
        peers.len() - bulk >= 8 || peers.iter().filter(same).any(|p| !p.bulk())
    }
}

// Drain and publish can each remove a parent. Prune before admitting
// another connection, so a new origin never inherits the old child.
fn remove_orphans(peers: &mut Vec<Peer>) {
    for i in (0..peers.len()).rev() {
        if peers[i].bulk()
            && !peers
                .iter()
                .any(|p| !p.bulk() && p.client == peers[i].client)
        {
            peers.remove(i);
        }
    }
}

struct Peer<'a> {
    origin: Option<origin::Origin>,
    cursor: Option<[u64; 2]>,
    personal: Option<Rc<RefCell<Personal>>>,
    grant: Option<channel::Grant>,
    history: Option<std::path::PathBuf>,
    blocked: Option<&'static str>,
    assets: Option<&'a resources::Server>,
    client: String,
    replies: std::collections::VecDeque<(u64, u64, Value)>,
    watch: Option<Value>,
    checked: u64,
    io: Transport<Request, resources::Frame<Body>>,
    follow: bool,
    slots: bool,
    previous: Option<Node>,
    session: u64,
    lease: Option<Instant>,
    attached: bool,
    sent: u64,
    applied: u64,
    ack: u64,
    last_rejected: Option<u64>,
    stamp: u64,
    published: Option<(u64, u64)>,
    last: Instant,
}

impl Peer<'_> {
    fn bulk(&self) -> bool {
        self.grant.as_ref().is_some_and(channel::Grant::bulk)
    }
    fn drain(&mut self, host: &Publisher, views: &mut personal::Cache) -> io::Result<bool> {
        if self
            .lease
            .is_some_and(|last| last.elapsed() > Duration::from_secs(8))
        {
            return Err(invalid("viewer lease expired"));
        }
        if (!self.attached || self.sent > self.applied)
            && self.last.elapsed() > Duration::from_secs(30)
        {
            return Err(invalid("viewer stalled"));
        }
        for _ in 0..128 {
            if let Some(g) = &self.grant
                && !g.active()
            {
                return Err(invalid("session ended"));
            }
            match self.io.requests.try_recv() {
                Ok(Request::Origin) if !self.attached && self.personal.is_some() => {
                    self.attached = true;
                    self.lease = Some(Instant::now());
                    self.origin = Some(origin::Origin::default());
                }
                Ok(req) if self.origin.is_some() => {
                    if matches!(req, Request::Probe(_) | Request::Renew(_)) {
                        self.lease = Some(Instant::now());
                    }
                    let origin = self.origin.as_mut().unwrap();
                    let dirty = origin.accept(
                        req,
                        views,
                        self.personal.as_ref().unwrap(),
                        self.grant.as_ref().unwrap(),
                        &host.lua,
                    )?;
                    if dirty {
                        return Ok(false);
                    }
                }
                Ok(Request::Join { ref client, .. } | Request::Resume { ref client, .. })
                    if self.grant.is_some() && client != &self.client =>
                {
                    return Err(invalid("session actor mismatch"));
                }
                Ok(
                    Request::Attach
                    | Request::Follow
                    | Request::FollowSlots
                    | Request::FollowLeased
                    | Request::Witness(_),
                ) if self.grant.is_some() => return Err(invalid("expected a bound document join")),
                Ok(Request::Witness(point)) if !self.attached => {
                    self.blocked = match &self.history {
                        Some(path) => super::witness::check(path, &point)?,
                        None => Some("unknown"),
                    };
                    if self.blocked.is_some() {
                        // Never dispatch the pending resume or invoke against stale state.
                        self.attached = true;
                        return Ok(false);
                    }
                }
                Ok(_) if self.blocked.is_some() => continue,
                Ok(Request::FollowLeased) if !self.attached => {
                    self.attached = true;
                    self.follow = true;
                    self.lease = Some(Instant::now());
                }
                Ok(Request::Browser { serial, code }) if self.attached && self.sent > 0 => {
                    let grant = self
                        .grant
                        .as_ref()
                        .filter(|g| g.visitor())
                        .ok_or_else(|| invalid("expected visitor"))?;
                    let handle = grant.launch_browser(&code).ok();
                    self.io
                        .frames
                        .try_send(resources::Frame::Browser(serial, handle))
                        .map_err(invalid)?;
                }
                Ok(Request::Probe(seq)) if self.lease.is_some() => {
                    self.lease = Some(Instant::now());
                    self.io
                        .frames
                        .try_send(resources::Frame::Echo(seq))
                        .map_err(invalid)?;
                }
                Ok(req @ (Request::Attach | Request::Follow | Request::FollowSlots))
                    if !self.attached =>
                {
                    self.attached = true;
                    self.slots = matches!(req, Request::FollowSlots);
                    self.follow = self.slots || matches!(req, Request::Follow);
                }
                Ok(Request::Resume {
                    client,
                    epoch,
                    pending,
                    watch,
                }) if !self.attached
                    && super::valid_client(&client)
                    && self.personal.is_none()
                    && host.state.borrow().shared() =>
                {
                    self.attached = true;
                    self.follow = true;
                    if self.grant.is_some() {
                        self.lease = Some(Instant::now());
                    }
                    self.client = client;
                    if host
                        .state
                        .borrow()
                        .root
                        .as_ref()
                        .and_then(|r| r.props.get("journal"))
                        .and_then(Value::as_str)
                        != Some(&epoch)
                    {
                        // New authority. Send an ordinary initial view, never
                        // apply work queued for the other journal.
                        continue;
                    }
                    let operation: CollectionRequest =
                        serde_json::from_value(pending).map_err(invalid)?;
                    let interest: CollectionRequest =
                        serde_json::from_value(watch).map_err(invalid)?;
                    if !matches!(
                        operation,
                        CollectionRequest::Recover { .. }
                            | CollectionRequest::Append { .. }
                            | CollectionRequest::Set { .. }
                    ) || !matches!(interest, CollectionRequest::Watch { .. })
                    {
                        return Err(invalid("bad collection resume"));
                    }
                    let mut reply = self.exchange(
                        &host.lua,
                        &serde_json::to_value(operation).map_err(invalid)?,
                    )?;
                    if reply["changed"] == true {
                        host.state.borrow_mut().revision += 1;
                    }
                    let mut interest = serde_json::to_value(interest).map_err(invalid)?;
                    let delta = self.exchange(&host.lua, &interest)?;
                    if delta["clock"].is_u64() {
                        interest["since"] = delta["clock"].clone();
                        self.watch = Some(interest);
                        reply["catchup"] = delta;
                    }
                    self.checked = host.state.borrow().revision;
                    self.replies.push_back((0, 0, reply));
                    return Ok(false);
                }
                Ok(Request::Join { client, cursor })
                    if !self.attached && super::valid_client(&client) =>
                {
                    self.cursor = cursor;
                    self.attached = true;
                    self.follow = true;
                    if self.grant.is_some() {
                        self.lease = Some(Instant::now());
                    }
                    self.client = client;
                }
                Ok(Request::Fetch(fetch)) if self.attached && self.sent > 0 => {
                    let bytes = self.assets.map(|a| a.chunk(fetch)).unwrap_or_default();
                    self.io
                        .frames
                        .try_send(resources::Frame::Chunk(bytes))
                        .map_err(invalid)?;
                }
                Ok(Request::Applied(id)) if id > self.applied && id <= self.sent => {
                    self.applied = id;
                    self.last = Instant::now();
                }
                Ok(Request::Invoke {
                    id,
                    data,
                    seq,
                    stamp,
                }) if self.attached && seq > self.ack => {
                    // An old projection's action registry is not usable until
                    // this connection has published a fresh personal view.
                    if self.personal.is_some() && self.sent == 0 {
                        return Err(invalid("expected a published visitor view"));
                    }
                    self.ack = seq;
                    self.stamp = stamp;
                    if let Some(p) = &self.personal {
                        let mut p = p.borrow_mut();
                        if let Some(msg) = p.state.message(id, data) {
                            p.update(&host.lua, self.grant.as_ref().unwrap(), msg)?;
                        } else {
                            self.last_rejected = Some(seq)
                        }
                        return Ok(false);
                    }
                    let msg = host.state.borrow().message(id, data);
                    if host.state.borrow().shared() {
                        // Keep each peer's replies isolated. An operation can
                        // finish while another socket is out of frame credit.
                        if self.replies.len() >= WINDOW as usize {
                            return Err(invalid("too many pending replies"));
                        }
                        let req = msg
                            .and_then(|mut m| m.get_mut("collection").map(Value::take))
                            .ok_or_else(|| invalid("invalid collection action"))?;
                        let reply = self.exchange(&host.lua, &req)?;
                        if req["kind"] == "watch" && reply["clock"].is_u64() {
                            let mut interest = req;
                            interest["since"] = reply["clock"].clone();
                            self.watch = Some(interest);
                        }
                        if reply["changed"] == true {
                            host.state.borrow_mut().revision += 1;
                        }
                        self.replies.push_back((seq, stamp, reply));
                        return Ok(false);
                    }
                    if let Some(msg) = msg {
                        let lua = &host.lua;
                        let event = lua.globals().get::<Function>("on_event").map_err(invalid)?;
                        event
                            .call::<()>(lua.to_value(&msg).map_err(invalid)?)
                            .map_err(invalid)?;
                        kui_lua::root_moved(lua);
                    } else {
                        // Keep through coalescing while the publication window is full.
                        self.last_rejected = Some(seq);
                        eprintln!("kui serve: ignored stale or invalid action {id}")
                    }
                    // Rebuild bindings before interpreting the next action.
                    return Ok(true);
                }
                Err(TryRecvError::Empty) => break,
                _ => return Err(invalid("viewer detached")),
            }
        }
        Ok(false)
    }

    fn exchange(&self, lua: &Lua, req: &Value) -> io::Result<Value> {
        let handler = lua
            .globals()
            .get::<Function>("collection_exchange")
            .map_err(invalid)?;
        let result = handler
            .call::<Table>((self.client.as_str(), lua.to_value(req).map_err(invalid)?))
            .map_err(invalid)?;
        lua.from_value(mlua::Value::Table(result)).map_err(invalid)
    }

    fn publish(&mut self, state: &State, lua: &Lua) -> io::Result<bool> {
        if let Some(origin) = &mut self.origin {
            return origin.publish(
                state.revision,
                lua,
                self.grant.as_ref().unwrap(),
                &self.io.frames,
            );
        }
        if let Some(p) = self.personal.clone() {
            if !self.attached {
                return Ok(true);
            }
            let mut p = p.borrow_mut();
            p.refresh(lua, self.grant.as_ref().unwrap(), state.revision)?;
            return self.publish_state(&p.state, lua, Some(&p));
        }
        self.publish_state(state, lua, None)
    }
    fn publish_state(
        &mut self,
        state: &State,
        lua: &Lua,
        visitor: Option<&Personal>,
    ) -> io::Result<bool> {
        if self.grant.as_ref().is_some_and(|g| !g.active()) {
            return Ok(false);
        }
        let Some(root) = &state.root else {
            return Ok(true);
        };
        if !self.attached || self.sent - self.applied >= WINDOW {
            return Ok(true);
        }
        let mut ack = self.ack;
        let mut stamp = std::mem::take(&mut self.stamp);
        let personal;
        let root = if state.shared() {
            let mut reply = if self.sent == 0 && self.replies.is_empty() {
                self.checked = state.revision;
                self.exchange(lua, &serde_json::json!({"kind":"initial"}))?
            } else if let Some((seq, time, reply)) = self.replies.pop_front() {
                ack = seq;
                stamp = time;
                reply
            } else {
                if self.checked == state.revision {
                    return Ok(true);
                }
                self.checked = state.revision;
                let Some(watch) = &self.watch else {
                    return Ok(true);
                };
                let result = self.exchange(lua, watch)?;
                if result["clock"] == watch["since"] {
                    return Ok(true);
                }
                self.watch.as_mut().unwrap()["since"] = result["clock"].clone();
                result
            };
            let mut view = root.clone();
            for key in ["counts", "count", "client"] {
                if let Some(v) = reply.get_mut(key) {
                    view.props.insert(key.into(), v.take());
                    reply.as_object_mut().unwrap().remove(key);
                }
            }
            view.props.insert("reply".into(), reply);
            personal = view;
            &personal
        } else {
            if self.published == Some((state.revision, ack)) {
                return Ok(true);
            }
            root
        };
        if self.sent == self.applied {
            self.last = Instant::now()
        }
        let mut annotated;
        let root = if let Some(reason) = self.blocked {
            annotated = Node {
                kind: Kind::Column,
                props: [("witness_error".into(), serde_json::json!(reason))].into(),
                groups: Default::default(),
                events: Default::default(),
            };
            &annotated
        } else if let Some(path) = &self.history {
            let point = super::witness::tip(path)?;
            annotated = root.clone();
            annotated
                .props
                .insert("witness_point".into(), serde_json::json!(point));
            &annotated
        } else {
            root
        };
        let body = visitor
            .zip(self.cursor.take())
            .and_then(|(p, cursor)| p.resume(cursor))
            .unwrap_or_else(|| Body::next(self.previous.as_ref(), root, self.sent, self.slots));
        if self.follow {
            self.previous = Some(root.clone());
        }
        if self.grant.as_ref().is_some_and(|g| !g.active()) {
            return Ok(false);
        }
        self.sent += 1;
        self.published = Some((state.revision, ack));
        Ok(self
            .io
            .frames
            .try_send(resources::Frame::View(Snapshot {
                revision: visitor.map(|_| state.revision),
                offer: self
                    .assets
                    .filter(|_| self.sent == 1)
                    .map(|a| a.offer.clone()),
                session: self.session,
                id: self.sent,
                ack,
                last_rejected: self.last_rejected.take(),
                stamp,
                root: body,
            }))
            .is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn slider_replay_respects_changed_step_decimals_and_the_end_key() {
        use super::super::ValueDomain;
        let accepts = |step: f64, value: f64| {
            let n = serde_json::from_value(json!({
                "kind":{"Component":"kit/slider"},"props":{"min":0,"max":10,"step":step}
            }))
            .unwrap();
            ValueDomain::of(&n).unwrap().accepts(&json!(value))
        };
        assert!(accepts(1., 3.));
        assert!(!accepts(2., 3.));
        assert!(accepts(0.1, 0.3));
        assert!(accepts(3., 10.));
        assert!(!accepts(3., 10.1));
        let flat = serde_json::from_value(json!({
            "kind":{"Component":"kit/slider"},"props":{"min":0,"max":0}
        }))
        .unwrap();
        assert!(!ValueDomain::of(&flat).unwrap().accepts(&json!(5)));
    }

    #[test]
    fn changed_control_limits_reject_only_unavailable_drafts() {
        use super::super::viewer::Mount;
        let lua = Lua::new();
        for kind in [
            "kit/segmented",
            "kit/select",
            "kit/radio_group",
            "kit/slider",
        ] {
            let mut host = State::default();
            let mut capture = |narrow: bool| {
                let control: Table = lua
                    .load(
                        r#"
                  local name, narrow = ...
                  local options = {{value=1},{value=2},{value=3,disabled=narrow}}
                  if not narrow then options[4] = {value=4} end
                  return {type="component",name=name,props={key="id",value=1,options=options,
                    min=1,max=narrow and 2 or 4,on_change={kind="set",remote_draft=true}}}
                "#,
                    )
                    .call((kind, narrow))
                    .unwrap();
                host.capture(&lua, control).unwrap();
                host.root.clone().unwrap()
            };
            let old = capture(false);
            let current = capture(true);
            let action = &old.events["change"];
            assert_eq!(current.events["change"].id, action.id);
            let mut live = Mount::default();
            live.node(&lua, &current, true).unwrap();
            for value in [3, 4, 2] {
                let mut state = kui_document::LocalState::default();
                let data = json!({"value":value});
                assert!(state.write(action, &json!(1), &data, 1, false));
                assert_eq!(live.reconcile(&mut state, 0, true).is_empty(), value == 2);
                assert_eq!(state.outgoing(true).len(), usize::from(value == 2));
                assert_eq!(host.message(action.id, data).is_some(), value == 2);
            }
        }
    }

    #[test]
    fn text_submit_is_typed_and_online_only_while_change_keeps_its_draft() {
        use super::super::viewer::Mount;
        let lua = Lua::new();
        for name in ["kit/search", "kit/text_field"] {
            let mut state = State::default();
            let field: Table = lua
                .load(
                    r#"return {type="component", name=..., props={
                key="query", value="", on_change={kind="edit"}, on_submit={kind="find"}
            }}"#,
                )
                .call(name)
                .unwrap();
            state.capture(&lua, field).unwrap();
            let node = state.root.as_ref().unwrap();
            let id = node.events["submit"].id;
            assert_eq!(
                state.message(id, json!({"text":"abc","kind":"save"})),
                Some(json!({"kind":"find","submit":{"text":"abc"}}))
            );
            assert!(state.message(id, json!({"text":false})).is_none());
            for online in [false, true] {
                let props = Mount::default()
                    .node(&lua, node, online)
                    .unwrap()
                    .get::<Table>("props")
                    .unwrap();
                assert!(!props.get::<bool>("disabled").unwrap());
                assert!(props.contains_key("on_change").unwrap());
                assert_eq!(props.contains_key("on_submit").unwrap(), online);
            }
        }
    }

    #[test]
    fn only_native_prompts_change_the_interaction_revision() {
        let lua = Lua::new();
        let mut state = State::default();
        let root: Table = lua.load(r#"return {type="component", name="kit/search", props={key="q",kui_interaction="reserved"}}"#).eval().unwrap();
        state.capture(&lua, root.clone()).unwrap();
        assert!(
            !state
                .root
                .as_ref()
                .unwrap()
                .props
                .contains_key("kui_interaction")
        );
        let start = state.revision;
        for _ in 0..2 {
            state
                .capture_interaction(&lua, root.clone(), Some(json!({"kind":"sign-in"})))
                .unwrap();
            assert_eq!(state.revision, start + 1);
        }
        state.capture(&lua, root).unwrap();
        assert_eq!(state.revision, start + 2);
    }

    #[test]
    fn document_contains_data_and_opaque_ids_only() {
        let lua = Lua::new();
        let mut state = State::default();
        let capture = |state: &mut State, key: &str| {
            let t:Table=lua.load(r#"return {type="component",name="kit/search", props={key=...,value="",on_change={kind="private_handler",scope="server_only"}}}"#).call(key).unwrap();
            state.capture(&lua, t).unwrap();
            state.root.as_ref().unwrap().events["change"].id
        };
        let id = capture(&mut state, "query");
        assert_eq!(capture(&mut state, "query"), id);
        let snap = Snapshot {
            revision: None,
            offer: None,
            session: 1,
            id: 1,
            ack: 0,
            last_rejected: None,
            stamp: 0,
            root: state.root.clone().unwrap(),
        };
        let buf = snap.encode().unwrap();
        let decoded = Snapshot::<Node>::decode(&buf[4..]).unwrap();
        let raw = serde_json::to_string(&decoded).unwrap();
        assert!(!raw.contains("private_handler") && !raw.contains("server_only"));
        assert_eq!(decoded.root, snap.root);
        assert_eq!(
            state.message(id, json!({"text":"sync","kind":"save"})),
            Some(json!({"kind":"private_handler","scope":"server_only","change":{"text":"sync"}}))
        );
        assert!(state.message(id, json!({"text":42})).is_none());
        assert_ne!(capture(&mut state, "replacement"), id);
        assert!(state.message(id, json!({"text":"stale"})).is_none());
        let root = lua
            .load(r#"return {type="row",on_click=function() end}"#)
            .eval()
            .unwrap();
        assert!(state.capture(&lua, root).is_err());
    }
}
