use super::super::{WINDOW, invalid, server::Transport};
use super::{Request, Snapshot, VERSION, patch::Body, supported};
use kui_document::{Action, ActionId, Binding, Kind, Node};
use kui_native::{App, HeadlessRunner};
use mlua::{Function, Lua, LuaSerdeExt, Table};
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::HashMap,
    io,
    net::{SocketAddr, TcpListener},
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
                    },
                );
                node.events.insert(event.into(), Action { id, binding });
            } else {
                node.props.insert(name.to_string(), v);
            }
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
    fn capture(&mut self, lua: &Lua, table: Table) -> mlua::Result<()> {
        let mut b = Builder {
            lua,
            old: &self.registry,
            new: Registry {
                next: self.registry.next,
                ..Default::default()
            },
        };
        let root = b.node(table, "root", 0)?;
        self.registry = b.new;
        if self.root.as_ref() != Some(&root) {
            self.revision += 1;
            self.root = Some(root);
        }
        Ok(())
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
                "value" => v.is_string() || v.is_number(),
                _ => false,
            };
            if !valid {
                return None;
            }
            message[&h.event] = serde_json::json!({(&b.field):v});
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
    ) -> Result<(), String> {
        let listener = TcpListener::bind(addr).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let session = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;
        eprintln!(
            "kui serve: trusted local demo. Open with kui connect {} --mode document",
            listener.local_addr().unwrap()
        );
        let mut peer: Option<Peer> = None;
        loop {
            if peer.is_none() {
                match listener.accept() {
                    Ok((s, _)) => {
                        let io = Transport::start(
                            s,
                            VERSION,
                            |b| serde_json::from_slice(b).map_err(invalid),
                            Snapshot::encode,
                        )
                        .map_err(|e| e.to_string())?;
                        peer = Some(Peer {
                            io,
                            session,
                            last: Instant::now(),
                            attached: false,
                            sent: 0,
                            applied: 0,
                            ack: 0,
                            stamp: 0,
                            published: None,
                            follow: false,
                            previous: None,
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            if let Some(p) = &mut peer {
                match p.drain(&self) {
                    Ok(true) => runner.waker().wake(),
                    Ok(false) => (),
                    Err(e) => {
                        eprintln!("kui serve: {e}, app retained");
                        peer = None
                    }
                }
            }
            let wait = if peer.is_some() { 4 } else { 40 };
            if !runner.turn_until(Instant::now() + Duration::from_millis(wait)) {
                return Ok(());
            }
            let mut state = self.state.borrow_mut();
            if let Some(e) = state.error.take() {
                return Err(e);
            }
            if let Some(p) = &mut peer
                && !p.publish(&state)
            {
                peer = None
            }
        }
    }
}

struct Peer {
    io: Transport<Request, Snapshot<Body>>,
    follow: bool,
    previous: Option<Node>,
    session: u64,
    attached: bool,
    sent: u64,
    applied: u64,
    ack: u64,
    stamp: u64,
    published: Option<(u64, u64)>,
    last: Instant,
}

impl Peer {
    fn drain(&mut self, host: &Publisher) -> io::Result<bool> {
        if (!self.attached || self.sent > self.applied)
            && self.last.elapsed() > Duration::from_secs(30)
        {
            return Err(invalid("viewer stalled"));
        }
        for _ in 0..128 {
            match self.io.requests.try_recv() {
                Ok(req @ (Request::Attach | Request::Follow)) if !self.attached => {
                    self.attached = true;
                    self.follow = matches!(req, Request::Follow);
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
                    self.ack = seq;
                    self.stamp = stamp;
                    if let Some(msg) = host.state.borrow().message(id, data) {
                        let lua = &host.lua;
                        let event = lua.globals().get::<Function>("on_event").map_err(invalid)?;
                        event
                            .call::<()>(lua.to_value(&msg).map_err(invalid)?)
                            .map_err(invalid)?;
                        kui_lua::root_moved(lua);
                    } else {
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

    fn publish(&mut self, state: &State) -> bool {
        let Some(root) = &state.root else { return true };
        let mark = (state.revision, self.ack);
        if !self.attached || self.published == Some(mark) || self.sent - self.applied >= WINDOW {
            return true;
        }
        if self.sent == self.applied {
            self.last = Instant::now()
        }
        let body = Body::next(self.previous.as_ref(), root, self.sent);
        if self.follow {
            self.previous = Some(root.clone());
        }
        self.sent += 1;
        self.published = Some(mark);
        self.io
            .frames
            .try_send(Snapshot {
                session: self.session,
                id: self.sent,
                ack: self.ack,
                // Periodic updates do not measure the last action again.
                stamp: std::mem::take(&mut self.stamp),
                root: body,
            })
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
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
            session: 1,
            id: 1,
            ack: 0,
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
