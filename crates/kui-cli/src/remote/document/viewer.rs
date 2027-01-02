mod interaction;
#[cfg(all(
    feature = "document-sessions",
    any(windows, target_os = "macos", target_os = "linux")
))]
mod workspace;
use super::super::{
    WINDOW,
    client::Options,
    invalid,
    link::{self, Event, Lane, Link},
};
use super::{
    Request, Snapshot, VERSION,
    resources::{self, Frame},
    supported,
};
use kui_core::{Align, Color, Extensions, Fill, FloatConfig, Live, NodeSpec, OriginId, TextStyle};
use kui_document::{Action, ActionId, Kind, LocalState, Node};
use kui_lua::LuaExtension;
use kui_native::{App, InputEvent, KeyCode, Ui, Waker};
use mlua::{Lua, LuaSerdeExt, Table};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io,
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

/// Materialize an allow-listed document using the same local builders as
/// native apps. No received bytes are loaded as a Lua chunk.
#[derive(Default)]
pub(super) struct Mount {
    surface: Option<String>,
    route: Option<&'static str>,
    selector: Option<ActionId>,
    submit_changes: BTreeMap<ActionId, ActionId>,
    actions: BTreeMap<ActionId, Action>,
    disabled: BTreeSet<ActionId>,
    domains: BTreeMap<ActionId, super::ValueDomain>,
    dependent: BTreeMap<ActionId, (&'static str, Value)>,
    values: BTreeMap<ActionId, Value>,
    targets: BTreeMap<ActionId, Table>,
}
// Keep the bar mounted across link changes. Disable its declared
// shortcuts and submenus without altering the platform standard menus.
fn disable_menus(value: &mut Value) {
    if let Some(entries) = value.as_array_mut() {
        for entry in entries {
            if let Some(fields) = entry.as_object_mut() {
                fields.insert("enabled".into(), Value::Bool(false));
                if let Some(children) = fields.get_mut("items") {
                    disable_menus(children);
                }
            }
        }
    }
}

impl Mount {
    pub(super) fn node(&mut self, lua: &Lua, n: &Node, online: bool) -> mlua::Result<Table> {
        // Project only an empty placement. Never forward remote props,
        // callbacks or children to the installed guest. One instance per page.
        if let Some(id) = self.surface.as_deref()
            && n.kind == Kind::Row
            && n.groups.is_empty()
            && n.events.is_empty()
            && n.props.get("local_surface").and_then(Value::as_str) == Some(id)
        {
            let props = lua.create_table()?;
            props.set("key", "viewer-surface")?;
            props.set("fresh", true)?;
            props.set("id", id)?;
            props.set("online", online)?;
            props.set("route", self.route)?;
            self.surface = None;
            return lua
                .globals()
                .get::<mlua::Function>("component")?
                .call(("guest/surface", props));
        }
        let t = lua.create_table()?;
        let name = match &n.kind {
            Kind::Column => "column",
            Kind::Row => "row",
            Kind::Text => "text",
            Kind::Edit => "edit",
            Kind::MenuBar => "menu_bar",
            Kind::Component(s) if supported(s) => {
                t.set("name", s.as_str())?;
                "component"
            }
            _ => return Err(mlua::Error::runtime("unsupported document component")),
        };
        t.set("type", name)?;
        let (props, children) = if name == "component" {
            let p = lua.create_table()?;
            t.set("props", p.clone())?;
            let c = lua.create_table()?;
            if !n.groups.is_empty() {
                t.set("children", c.clone())?;
            }
            (p, c)
        } else {
            (t.clone(), t.clone())
        };
        for (key, v) in &n.props {
            if key == "kui_interaction" {
                continue;
            }
            if key.starts_with("on_")
                || matches!(
                    key.as_str(),
                    "browse" | "type" | "children" | "props" | "name" | "window_title"
                )
            {
                return Err(mlua::Error::runtime("reserved document property"));
            }
            if !online && n.kind == Kind::MenuBar && key == "menu" {
                let mut menu = v.clone();
                disable_menus(&mut menu);
                props.set("menu", lua.to_value(&menu)?)?;
            } else {
                props.set(key.as_str(), lua.to_value(v)?)?;
            }
        }
        if !online
            && matches!(n.kind, Kind::Text)
            && let Some(text) = n.props.get("offline_text").and_then(Value::as_str)
        {
            props.set("value", text)?;
        }
        if matches!(&n.kind, Kind::Component(s) if matches!(s.as_str(), "kit/search" | "kit/text_field"))
            && let (Some(change), Some(submit)) = (n.events.get("change"), n.events.get("submit"))
        {
            self.submit_changes.insert(submit.id, change.id);
        }
        // An offline-only omission (e.g. Submit) must not disable
        // another event on the same control that still accepts edits.
        let draft_change = n
            .events
            .get("change")
            .and_then(|a| a.binding.as_ref())
            .is_some_and(|b| b.draft);
        for (event, action) in &n.events {
            if self.actions.insert(action.id, action.clone()).is_some() {
                return Err(mlua::Error::runtime("duplicate action"));
            }
            if let Some(b) = &action.binding {
                if !matches!(b.property.as_str(), "value" | "fraction" | "on" | "checked") {
                    return Err(mlua::Error::runtime("invalid binding"));
                }
                self.values.insert(
                    action.id,
                    n.props.get(&b.property).cloned().unwrap_or_default(),
                );
                self.targets.insert(action.id, props.clone());
                let derived = match &n.kind {
                    Kind::Component(s) if s == "kit/slider" => Some("value_label"),
                    Kind::Component(s) if s == "kit/checkbox" => Some("mixed"),
                    _ => None,
                };
                if let Some(key) = derived
                    && let Some(original) = n.props.get(key)
                {
                    self.dependent.insert(action.id, (key, original.clone()));
                }
                if b.field == "value"
                    && let Some(domain) = super::ValueDomain::of(n)
                {
                    self.domains.insert(action.id, domain);
                }
            }
            // Use the authoritative prop, not the temporary offline UI.
            if n.props.get("disabled") == Some(&Value::Bool(true)) {
                self.disabled.insert(action.id);
                continue;
            }
            let local =
                event == "change" && n.props.get("local_selector") == Some(&Value::Bool(true));
            if local {
                self.selector = Some(action.id);
            }
            if local || online || action.binding.as_ref().is_some_and(|b| b.draft) {
                let msg = lua.create_table()?;
                msg.set("action_id", action.id)?;
                msg.set("event_slot", event.as_str())?;
                props.set(format!("on_{event}"), msg)?;
            } else if name == "component" {
                if !draft_change {
                    props.set("disabled", true)?;
                }
            } else if event == "click" {
                props.set("disabled", true)?;
                props.set("opacity", 0.55)?;
                props.set("cursor", mlua::Value::Nil)?;
                props.set("hover_bg", mlua::Value::Nil)?;
            }
        }
        for (group, list) in &n.groups {
            let dest = if group.is_empty() {
                children.clone()
            } else {
                let dest = lua.create_table()?;
                children.set(group.as_str(), dest.clone())?;
                dest
            };
            for child in list {
                dest.raw_push(self.node(lua, child, online)?)?
            }
        }
        Ok(t)
    }
    pub(super) fn reconcile(
        &self,
        state: &mut LocalState,
        ack: u64,
        reconnect: bool,
    ) -> Vec<ActionId> {
        // Preserve a matching value if only its acknowledgement was lost.
        // Exclude unavailable edits from replay without removing the field
        // from the live mount, which may still offer other valid choices.
        let mut eligible = std::borrow::Cow::Borrowed(&self.values);
        for id in self.disabled.iter().chain(self.domains.keys()) {
            if let Some(value) = state.get(*id)
                && Some(value) != self.values.get(id)
                && (self.disabled.contains(id)
                    || self.domains.get(id).is_some_and(|d| !d.accepts(value)))
            {
                eligible.to_mut().remove(id);
            }
        }
        state.reconcile(&eligible, ack, reconnect)
    }

    fn command(
        &self,
        state: &LocalState,
        intent: Intent,
        seq: u64,
        stamp: u64,
        binary: bool,
    ) -> Option<Request> {
        let Intent { id, mut data } = intent;
        // Enter can follow a change before Kit redraws the submit message.
        if let Some(change) = self.submit_changes.get(&id)
            && let Some(text) = state.get(*change)
        {
            data = json!({"text": text});
        }
        let request = Request::Invoke {
            id,
            seq,
            stamp,
            data,
        };
        request_packet(&request, binary).ok()?;
        Some(request)
    }

    fn overlay(&self, lua: &Lua, state: &LocalState, optimistic: bool) -> mlua::Result<()> {
        for (&id, t) in &self.targets {
            if let Some(v) = state.get(id)
                && let Some(b) = &self.actions[&id].binding
            {
                // Compare the same event stream with host-confirmed rendering.
                // Text and split drags always keep their local feedback.
                let value = if optimistic || matches!(b.field.as_str(), "text" | "fraction") {
                    v
                } else {
                    &self.values[&id]
                };
                t.set(b.property.as_str(), lua.to_value(value)?)?;
                // A pending numeric value cannot reuse a label formatted
                // for the old value. A predicted checkbox is no longer mixed.
                if let Some((key, original)) = self.dependent.get(&id) {
                    let prop = if optimistic && (*key == "mixed" || value != &self.values[&id]) {
                        mlua::Value::Nil
                    } else {
                        lua.to_value(original)?
                    };
                    t.set(*key, prop)?;
                }
            }
        }
        Ok(())
    }
}

struct Intent {
    id: ActionId,
    data: Value,
}
fn bridge() -> mlua::Result<(LuaExtension, Receiver<Intent>)> {
    bridge_for(false)
}
fn bridge_for(embedded: bool) -> mlua::Result<(LuaExtension, Receiver<Intent>)> {
    let (tx, rx) = mpsc::channel();
    // The collection renderer ships with this binary. Only its props and
    // operation results arrive from the server.
    let source = include_str!("collection.lua");
    let ext = if embedded {
        LuaExtension::from_source("guest", &format!("{source}\ncomponents={{surface=view}}"))?
    } else {
        LuaExtension::from_source("document", source)?
    };
    let lua = ext.lua();
    let g = lua.globals();
    g.set(
        "new_operation",
        lua.create_function(|_, ()| {
            crate::modules::operations::id().map_err(mlua::Error::external)
        })?,
    )?;
    g.set(
        "viewer_id",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            .to_string(),
    )?;
    g.set(
        "document",
        g.get::<mlua::Function>("column")?.call::<Table>(())?,
    )?;
    g.set(
        "forward",
        lua.create_function(move |lua, msg: Table| {
            let Some(id) = msg.get::<Option<ActionId>>("action_id")? else {
                return Ok(());
            };
            let field = msg.get::<String>("event_slot")?;
            let data = lua.from_value(msg.get(&*field)?)?;
            let _ = tx.send(Intent { id, data });
            Ok(())
        })?,
    )?;
    Ok((ext, rx))
}

// Names are case sensitive even on case-folding filesystems. A dotted
// prefix also separates device names and the old raw-name directories.
fn client_dir(root: &std::path::Path, client: Option<&str>) -> io::Result<std::path::PathBuf> {
    use std::fmt::Write as _;
    let name = client.unwrap_or("Local");
    let mut component = String::new();
    if name != "Local" {
        component.push_str("client.");
        for byte in name.bytes() {
            write!(component, "{byte:02x}").unwrap();
        }
    }
    std::fs::create_dir_all(root)?;
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
            && entry.path().metadata()?.is_dir()
        {
            return Err(invalid(format!(
                "legacy outbox {}: stop viewers and verify ownership. For {name}, copy its contents to {} in a fresh --outbox-dir and keep the original offline",
                entry.path().display(),
                std::path::Path::new("DIR").join(&component).display()
            )));
        }
    }
    Ok(root.join(component))
}

// Only an explicit local option enables persistence. The peer supplies
// neither a path nor a filename. A persistent journal can span restarts.
fn install_outbox(lua: &Lua, dir: std::path::PathBuf, port: u16) -> mlua::Result<()> {
    use mlua::Error;
    use std::fs;
    fs::create_dir_all(&dir).map_err(Error::external)?;
    let path = move |session: String| -> mlua::Result<std::path::PathBuf> {
        if session.len() == 32 && session.bytes().all(|b| b.is_ascii_hexdigit()) {
            Ok(dir.join(format!("journal-{session}.json")))
        } else {
            let id = session.parse::<u64>().map_err(Error::external)?;
            Ok(dir.join(format!("collection-{port}-{id}.json")))
        }
    };
    let read = path.clone();
    lua.globals().set(
        "load_outbox",
        lua.create_function(move |lua, session: String| match fs::read(read(session)?) {
            Ok(bytes) => {
                let saved = serde_json::from_slice::<Value>(&bytes).map_err(Error::external)?;
                if let Some(queue) = saved["queue"].as_array()
                    && !queue.iter().all(super::host::replayable_write)
                {
                    return Err(Error::runtime("incompatible saved operation"));
                }
                lua.to_value(&saved)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(mlua::Value::Nil),
            Err(e) => Err(Error::external(e)),
        })?,
    )?;
    lua.globals().set(
        "save_outbox",
        lua.create_function(move |lua, (session, value): (String, Option<Table>)| {
            let file = path(session)?;
            if let Some(value) = value {
                let mut tmp = tempfile::NamedTempFile::new_in(file.parent().unwrap())
                    .map_err(Error::external)?;
                serde_json::to_writer(
                    &mut tmp,
                    &lua.from_value::<Value>(mlua::Value::Table(value))?,
                )
                .map_err(Error::external)?;
                tmp.as_file().sync_all().map_err(Error::external)?;
                tmp.persist(file).map_err(Error::external)?;
            } else if let Err(e) = fs::remove_file(file)
                && e.kind() != io::ErrorKind::NotFound
            {
                return Err(Error::external(e));
            }
            Ok(())
        })?,
    )
}

type Pack = std::sync::Arc<[u8]>;
fn pinned(source: super::surface::Source) -> Result<Pack, String> {
    match source {
        super::surface::Source::Pack(_, bytes) => Ok(bytes),
        _ => Err("document workers require a .kui pack".into()),
    }
}
fn local_options() -> Options {
    Options {
        mode: crate::remote::Mode::Document,
        binary: true,
        ..Default::default()
    }
}
pub(super) fn standalone(source: super::surface::Source) -> Result<i32, String> {
    run(local_options(), Some(pinned(source)?))
}
pub(in crate::remote) fn connect(options: Options) -> Result<i32, String> {
    run(options, None)
}
fn run(options: Options, pack: Option<Pack>) -> Result<i32, String> {
    let (ext, intents) = bridge().map_err(|e| e.to_string())?;
    let lua = ext.lua().clone();
    let outbox = options
        .outbox_dir
        .as_deref()
        .map(|root| client_dir(root, options.client.as_deref()))
        .transpose()
        .map_err(|e| e.to_string())?;
    if let Some(dir) = &outbox {
        install_outbox(&lua, dir.clone(), options.addr.port()).map_err(|e| e.to_string())?;
    }
    let mut extensions = Extensions::new();
    extensions.push_as("app", Box::new(ext))?;
    let kit = extensions.add(
        crate::kit::NAMESPACE,
        Box::new(crate::kit::extension().map_err(|e| e.to_string())?),
    )?;
    #[cfg(all(
        feature = "document-sessions",
        any(windows, target_os = "macos", target_os = "linux")
    ))]
    if options.workspace.is_some() {
        return workspace::run(options, extensions, kit, lua, intents);
    }
    let (w, h) = options.size;
    let mut app = viewer(options, kit, lua, intents);
    if let Some(path) = outbox {
        app.pin = super::witness::Pin::open(&path).map_err(|e| e.to_string())?;
    }
    app.pack = pack;
    if let Some((id, dir)) = &app.options.surface {
        // Incompatible packs still use the installed-surface fallback.
        let document = super::surface::Source::open(dir).ok().filter(|s| {
            matches!(s, super::surface::Source::Pack(..))
                && s.identity()
                    .is_ok_and(|(name, runtime)| name == *id && runtime == "lua-document")
        });
        let guest = if let Some(source) = document {
            let (ext, rx) = bridge_for(true).map_err(|e| e.to_string())?;
            let mut inner = viewer(local_options(), kit, ext.lua().clone(), rx);
            inner.pack = Some(pinned(source)?);
            app.embedded = Some(Box::new(inner));
            ext
        } else {
            let guest =
                super::surface::extension(id, dir, app.options.stats).map_err(|e| e.to_string())?;
            app.surface_vm = Some(guest.lua().clone());
            if std::env::var_os("KUI_DEMO_POLLED").is_none() {
                app.early_input = super::worker::input_hook(guest.lua());
            }
            guest
        };
        extensions.add("guest", Box::new(guest))?;
    }
    if app.pack.is_none() {
        eprintln!(
            "kui connect: document mode, F1/F2 latency, F3 link profile, F4 disconnect, F5 optimistic controls, F6 drop next shared receipt (or Ctrl+1..6)"
        );
    }
    kui_native::app("Kui document")
        .size(w as f64, h as f64)
        .with_extensions(extensions)
        .run(app)
        .map_err(|e| e.to_string())?;
    Ok(0)
}

// Runs on the dial thread. No user intent reaches the wire before this check.
fn send_shared_point(
    prefetch: &super::shared::Prefetch,
    net: &mut link::Link,
    binary: bool,
    profile: link::Profile,
) -> io::Result<()> {
    if let Some(raw) = prefetch.read(super::shared::DOC)?
        && raw != [0; 24]
    {
        let r = Request::Witness(super::witness::Point::decode(&raw)?);
        net.send_packet(request_packet(&r, binary)?, profile)?;
    }
    Ok(())
}

fn request_packet(r: &Request, binary: bool) -> io::Result<Vec<u8>> {
    if binary {
        super::packet(&super::packed(r)?, super::MAX_INPUT)
    } else {
        r.encode()
    }
}

// Bound the binding envelope before it enters the replayable draft queue.
// The clock can grow before a deferred send, so reserve its widest form.
fn binding_fits(id: ActionId, seq: u64, field: &str, value: &Value, binary: bool) -> bool {
    if value.as_str().is_some_and(|s| s.len() > super::MAX_INPUT) {
        return false;
    }
    request_packet(
        &Request::Invoke {
            id,
            seq,
            stamp: u64::MAX,
            data: json!({(field):value}),
        },
        binary,
    )
    .is_ok()
}

fn viewer(options: Options, kit: OriginId, lua: Lua, intents: Receiver<Intent>) -> Viewer {
    let (tx, rx) = mpsc::sync_channel(WINDOW as usize + 2);
    let now = Instant::now();

    let assets = resources::Client::new(
        options.resource_lock.as_deref(),
        options.resource_cache.clone(),
        options.layout_major,
    );
    Viewer {
        interaction: Default::default(),
        prefetch: if options.session.is_none() {
            super::shared::Prefetch::start(super::shared::DOC)
        } else {
            Default::default()
        },
        pin: Default::default(),
        embedded: None,
        pack: None,
        worker: None,
        surface_vm: None,
        early_input: None,
        gate: std::env::var_os("KUI_DEMO_UDP"),
        pulse: None,
        restart: std::env::var_os("KUI_DEMO_RESTART"),
        assets,
        child: None,
        choice: None,
        options,
        kit,
        lua,
        intents,
        tx,
        rx,
        wake: None,
        net: None,
        started: now,
        cut: None,
        retry: Some(now),
        denied: false,
        draft_warning: None,
        input_warning: None,
        generation: 1,
        online: false,
        optimistic: true,
        drop_receipt: false,
        down: Lane::default(),
        pending: VecDeque::new(),
        mount: Mount::default(),
        state: LocalState::default(),
        snapshot: None,
        can_resume: false,
        seq: 0,
        inflight: 0,
        feedback: None,
        bytes: 0,
    }
}
struct Pulse {
    next: Instant,
    progress: Instant,
    sent: u64,
    echoed: u64,
    waiting: bool,
}

impl Pulse {
    fn new(now: Instant) -> Self {
        Self {
            next: now,
            progress: now,
            sent: 0,
            echoed: 0,
            waiting: false,
        }
    }

    fn probe(
        &mut self,
        now: Instant,
        profile: link::Profile,
        secure: bool,
    ) -> io::Result<(u64, bool)> {
        let margin = Duration::from_millis(2 * (profile.latency + profile.jitter));
        let silent = now.duration_since(self.progress);
        if silent > margin + Duration::from_secs(if secure { 30 } else { 6 }) {
            return Err(invalid("no host echo"));
        }
        let warn = !self.waiting && silent > margin + Duration::from_secs(2);
        self.waiting |= warn;
        self.sent += 1;
        self.next = now + Duration::from_secs(1);
        Ok((self.sent, warn))
    }
}

struct Viewer {
    interaction: interaction::Panel,
    prefetch: super::shared::Prefetch,
    pin: super::witness::Pin,
    embedded: Option<Box<Viewer>>,
    pack: Option<Pack>,
    worker: Option<super::worker::Document>,
    surface_vm: Option<Lua>,
    early_input: Option<mlua::Function>,
    gate: Option<std::ffi::OsString>,
    pulse: Option<Pulse>,
    restart: Option<std::ffi::OsString>,
    child: Option<std::process::Child>,
    assets: resources::Client,
    choice: Option<String>,
    options: Options,
    kit: OriginId,
    lua: Lua,
    intents: Receiver<Intent>,
    tx: SyncSender<Event<Frame>>,
    rx: Receiver<Event<Frame>>,
    wake: Option<Waker>,
    net: Option<Link>,
    started: Instant,
    cut: Option<Instant>,
    retry: Option<Instant>,
    denied: bool,
    draft_warning: Option<Instant>,
    input_warning: Option<Instant>,
    generation: u64,
    online: bool,
    optimistic: bool,
    drop_receipt: bool,
    down: Lane,
    pending: VecDeque<(Instant, usize, Box<Frame>)>,
    mount: Mount,
    state: LocalState,
    snapshot: Option<std::sync::Arc<Snapshot>>,
    can_resume: bool,
    seq: u64,
    inflight: u64,
    feedback: Option<u64>,
    bytes: usize,
}

impl Viewer {
    // Only the viewer supplies the path. The host can advertise an ID, never
    // executable bytes, arguments or a launch event. Trusted local demo only.
    fn offered_app(&self) -> Option<(&str, &std::path::Path)> {
        let (id, dir) = self.options.local_app.as_ref()?;
        let offer = self
            .snapshot
            .as_ref()?
            .root
            .props
            .get("local_app")?
            .as_str()?;
        (offer == id).then_some((id, dir))
    }

    fn waiting(&self) -> bool {
        self.pulse.as_ref().is_some_and(|p| p.waiting)
    }

    // The workspace has one simulated link for the entire origin.
    fn link_profile(&self) -> link::Profile {
        if self.options.workspace.is_some() {
            link::Profile::default()
        } else {
            self.options.profile
        }
    }

    fn enqueue(&mut self, time: Instant, len: usize, frame: Box<Frame>) -> io::Result<()> {
        let due = self.down.due(time, len, self.link_profile());
        if let Frame::Browser(serial, _) = *frame {
            // Charge bytes on the same lane, but reserve just one slot for
            // the current gesture, independent of view and heartbeat credit.
            if !self.interaction.awaits(serial) {
                return Ok(());
            }
            let mut duplicate = false;
            self.pending.retain(|(_, _, queued)| match **queued {
                Frame::Browser(n, _) => {
                    duplicate |= n == serial;
                    n == serial
                }
                _ => true,
            });
            if duplicate {
                return Ok(());
            }
        } else {
            self.check_room(&frame)?;
        }
        self.pending.push_back((due, len, frame));
        Ok(())
    }
    fn check_room(&self, incoming: &Frame) -> io::Result<()> {
        // One echo per second can queue behind a large shaped document.
        // Keep it in order, separately bounded from the document credit.
        let echo = matches!(incoming, Frame::Echo(_));
        let limit = if echo {
            if self.pulse.is_none() {
                return Err(invalid("unexpected probe"));
            }
            38 // 30s silence + up to 6s propagation margin + boundary ticks
        } else {
            WINDOW as usize + 1
        };
        if self
            .pending
            .iter()
            .filter(|(_, _, f)| {
                !matches!(**f, Frame::Browser(..)) && matches!(**f, Frame::Echo(_)) == echo
            })
            .count()
            >= limit
        {
            return Err(invalid("document backlog"));
        }
        Ok(())
    }
    fn collection(&self) -> bool {
        self.snapshot.as_ref().is_some_and(
            |s| matches!(&s.root.kind, Kind::Component(name) if name == "kui/collection"),
        )
    }

    fn cut_single_origin(&self) {
        #[cfg(all(
            feature = "document-sessions",
            any(windows, target_os = "macos", target_os = "linux")
        ))]
        if self.options.workspace.is_none()
            && let Some(client) = self.options.session.as_ref()
            && let Ok(origin) = client.workspace_origin()
        {
            origin.disconnect();
        }
    }

    fn detach(&mut self, delay: Duration) {
        self.interaction.cancel_launch();
        self.generation += 1;
        self.net = None;
        self.worker = None;
        self.pulse = None;
        self.online = false;
        self.pending.clear();
        self.down = Lane::default();
        self.retry = Some(Instant::now() + delay);
        self.inflight = 0;
        self.feedback = None;
        self.state.disconnect();
        let _ = self.lua.globals().set("connected", false);
        if let Err(e) = self.remount() {
            eprintln!("kui: {e}")
        }
    }
    fn materialize(&self, base: &Node, online: bool) -> io::Result<(Mount, Table)> {
        let mut mount = Mount {
            route: self.net.as_ref().and_then(|n| n.path),
            surface: self.options.surface.as_ref().map(|(id, _)| id.clone()),
            ..Mount::default()
        };
        let mut copy;
        let display = if base.props.get("local_presentation") == Some(&Value::Bool(true)) {
            copy = base.clone();
            super::presentation::project(&mut copy, self.choice.as_deref(), &self.assets);
            &copy
        } else {
            base
        };
        let usable = online && !self.waiting();
        let table = mount.node(&self.lua, display, usable).map_err(invalid)?;
        Ok((mount, table))
    }
    fn remount(&mut self) -> io::Result<()> {
        if let Some(snapshot) = &self.snapshot {
            let (mount, root) = self.materialize(&snapshot.root, self.online)?;
            mount
                .overlay(&self.lua, &self.state, self.optimistic || !self.online)
                .map_err(invalid)?;
            self.lua.globals().set("document", root).map_err(invalid)?;
            self.mount = mount;
        }
        Ok(())
    }
    fn fetch(&mut self) -> io::Result<()> {
        if let Some(req) = self.assets.request() {
            self.send(req)?
        }
        Ok(())
    }
    fn batched_join(&self) -> bool {
        !self.options.binary && self.options.session.as_ref().is_some_and(|c| c.is_guest())
    }
    fn send(&mut self, r: Request) -> io::Result<()> {
        if let Some(worker) = &mut self.worker {
            return worker.send(r);
        }
        let profile = self.link_profile();
        let net = self.net.as_mut().ok_or_else(|| invalid("offline"))?;
        let packet = request_packet(&r, self.options.binary)?;
        net.send_packet(packet, profile)
    }
    fn invoke(&mut self, id: ActionId, seq: u64, data: Value) -> io::Result<()> {
        let stamp = self.started.elapsed().as_micros() as u64;
        self.send(Request::Invoke {
            id,
            seq,
            data,
            stamp,
        })?;
        self.inflight = seq;
        Ok(())
    }
    fn flush(&mut self, force: bool) -> io::Result<()> {
        if !self.online || (!force && self.inflight != 0) {
            return Ok(());
        }
        for (id, seq, value) in self.state.outgoing(force) {
            let field = &self.mount.actions[&id].binding.as_ref().unwrap().field;
            self.invoke(id, seq, json!({(field):value}))?;
        }
        Ok(())
    }
    fn apply(
        &mut self,
        snapshot: Box<Snapshot>,
        bytes: usize,
        core: &mut kui_core::Core,
    ) -> io::Result<()> {
        let first = !self.online;
        let expected = if first {
            1
        } else {
            self.snapshot.as_ref().unwrap().id + 1
        };
        if snapshot.id != expected || snapshot.ack > self.seq {
            return Err(invalid("bad document sequence"));
        }
        if let Some(seq) = snapshot.last_rejected {
            if seq == 0 || seq > snapshot.ack {
                return Err(invalid("invalid rejected sequence"));
            }
            eprintln!("kui connect: host rejected action {seq}");
            self.draft_warning = Some(Instant::now() + Duration::from_secs(8));
        }
        let restarted = self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.session != snapshot.session);
        if restarted {
            self.choice = None;
        }
        if first {
            self.assets.begin(snapshot.offer.as_ref(), core);
            if snapshot.offer.is_some() {
                eprintln!("kui resources: {}", self.assets.summary());
            }
        }
        let (mount, root) = self.materialize(&snapshot.root, true)?;
        if restarted && self.state.pending() > 0 {
            self.state = LocalState::default();
            self.draft_warning = Some(Instant::now() + Duration::from_secs(8));
            eprintln!("kui connect: new app session, cleared local drafts");
        }
        for id in mount.reconcile(&mut self.state, snapshot.ack, first) {
            self.draft_warning = Some(Instant::now() + Duration::from_secs(8));
            eprintln!(
                "kui connect: field {id} changed, disappeared or became unavailable before confirmation"
            );
        }
        mount
            .overlay(&self.lua, &self.state, self.optimistic)
            .map_err(invalid)?;
        self.lua.globals().set("document", root).map_err(invalid)?;
        let globals = self.lua.globals();
        globals.set("connected", true).map_err(invalid)?;
        globals.set("stream_id", self.generation).map_err(invalid)?;
        globals
            .set("host_session", snapshot.session.to_string())
            .map_err(invalid)?;
        // Several frames may arrive before the next draw. Fold each receipt
        // and subscribed revision into local state in delivery order.
        if let Ok(apply) = globals.get::<mlua::Function>("collection_apply") {
            apply.call::<()>(()).map_err(invalid)?;
        }
        self.mount = mount;
        if snapshot.ack >= self.inflight {
            self.inflight = 0
        }
        self.online = true;
        if first && let Some(ms) = self.options.disconnect_after.take() {
            self.cut = Some(Instant::now() + ms)
        }
        if snapshot.stamp > 0 {
            self.feedback = Some(
                (self.started.elapsed().as_micros() as u64).saturating_sub(snapshot.stamp) / 1000,
            );
        }
        self.bytes += bytes;
        if first || self.options.stats {
            eprintln!(
                "kui connect: stream {} document {}, {} actions, {bytes} B, {} B total, server response {} ms{}",
                self.generation,
                snapshot.id,
                self.mount.actions.len(),
                self.bytes,
                self.feedback.unwrap_or(0),
                self.options
                    .workspace
                    .as_ref()
                    .map_or_else(String::new, |name| format!(" · doc/{name}"))
            )
        }
        let id = snapshot.id;
        if self
            .interaction
            .update(&self.options, snapshot.root.props.get("kui_interaction"))
        {
            core.focus_window(kui_core::WindowId::MAIN);
        }
        self.can_resume = snapshot.revision.is_some();
        self.snapshot = Some(snapshot.into());
        self.send(Request::Applied(id))?;
        if first {
            self.fetch()?;
        }
        Ok(())
    }

    fn advance(&mut self, core: &mut kui_core::Core) -> io::Result<()> {
        while let Ok(Intent { id, data }) = self.intents.try_recv() {
            let Some(action) = self.mount.actions.get(&id) else {
                continue;
            };
            if self.mount.disabled.contains(&id) {
                continue;
            }
            if self.mount.selector == Some(id) {
                if let Some(key) = data.get("value").and_then(Value::as_str) {
                    let begin = Instant::now();
                    self.choice = Some(key.to_owned());
                    self.remount()?;
                    if self.options.stats {
                        eprintln!(
                            "kui: local layout {key}, {} us, no request",
                            begin.elapsed().as_micros()
                        );
                    }
                }
                continue;
            }
            self.seq += 1;
            if let Some(binding) = &action.binding {
                if let Some(value) = data.get(&binding.field)
                    && !binding_fits(
                        id,
                        self.seq,
                        &binding.field,
                        value,
                        self.pack.is_some() || self.options.binary,
                    )
                {
                    self.input_warning = Some(Instant::now() + Duration::from_secs(8));
                    continue;
                }
                if self.state.write(
                    action,
                    &self.mount.values[&id],
                    &data,
                    self.seq,
                    self.online,
                ) {
                    self.mount
                        .overlay(&self.lua, &self.state, self.optimistic || !self.online)
                        .map_err(invalid)?;
                }
            } else if self.online {
                let stamp = self.started.elapsed().as_micros() as u64;
                let Some(command) = self.mount.command(
                    &self.state,
                    Intent { id, data },
                    self.seq,
                    stamp,
                    self.pack.is_some() || self.options.binary,
                ) else {
                    self.input_warning = Some(Instant::now() + Duration::from_secs(8));
                    continue;
                };
                self.flush(true)?;
                // A document command may cancel or replace the active request.
                // Drop late browser replies immediately, before the round trip.
                self.interaction.cancel_launch();
                self.send(command)?;
                self.inflight = self.seq;
            }
        }
        let now = Instant::now();
        if self.cut.is_some_and(|t| t <= now) {
            self.cut = None;
            self.control(4)
        }
        if self.retry.is_some_and(|t| t <= now) {
            self.retry = None;
            if let Some(pack) = &self.pack {
                self.worker = Some(super::worker::Document::launch(
                    pack.clone(),
                    self.wake.clone(),
                ));
                self.send(Request::FollowSlots)?;
            } else {
                let wake = self.wake.clone().unwrap();
                let tx = self.tx.clone();
                let prefetch = self
                    .options
                    .session
                    .is_none()
                    .then(|| self.prefetch.clone());
                let binary = self.options.binary;
                let profile = self.options.profile;
                // Seed the background decoder with the last applied tree, never
                // an optimistic overlay or a queued, not-yet-applied frame.
                let retained = self
                    .snapshot
                    .clone()
                    .filter(|_| self.can_resume && self.batched_join());
                let cursor = retained
                    .as_ref()
                    .and_then(|s| Some([s.session, s.revision?]));
                link::open_with(
                    self.options.addr,
                    self.options.session.clone(),
                    self.generation,
                    VERSION,
                    self.batched_join()
                        .then_some(super::super::channel::GuestJoin { profile, cursor }),
                    resources::decoder(retained),
                    move |mut e| {
                        if let Event::Connected(g, net) = &mut e
                            && let Some(ref prefetch) = prefetch
                            && let Err(error) = send_shared_point(prefetch, net, binary, profile)
                        {
                            let _ = tx.send(Event::Closed(*g, error));
                            wake.wake();
                            return false;
                        }
                        if tx.send(e).is_err() {
                            return false;
                        }
                        wake.wake();
                        true
                    },
                );
            }
        }
        if let Some(worker) = &mut self.worker
            && let Some((len, frame)) = worker.poll()?
        {
            self.pending.push_back((now, len, Box::new(frame)));
        }
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Connected(g, net) if g == self.generation => {
                    // Keep the cursor through failed dials. After admission a
                    // failed first frame forces one clean snapshot next time.
                    self.can_resume = false;
                    self.net = Some(net);
                    if self.batched_join() {
                        self.pulse = Some(Pulse::new(now));
                        continue;
                    }
                    let resume = self
                        .lua
                        .globals()
                        .get::<Option<mlua::Function>>("collection_resume")
                        .map_err(invalid)?
                        .map(|f| f.call::<Option<Table>>(()))
                        .transpose()
                        .map_err(invalid)?
                        .flatten();
                    let join = if let Some(resume) = resume {
                        let data: Value = self
                            .lua
                            .from_value(mlua::Value::Table(resume))
                            .map_err(invalid)?;
                        Request::Resume {
                            client: self
                                .options
                                .client
                                .clone()
                                .unwrap_or_else(|| "Local".into()),
                            epoch: data["epoch"]
                                .as_str()
                                .ok_or_else(|| invalid("bad journal"))?
                                .into(),
                            pending: data["pending"].clone(),
                            watch: data["watch"].clone(),
                        }
                    } else {
                        match &self.options.client {
                            Some(name) => Request::Join {
                                cursor: None,
                                client: name.clone(),
                            },
                            None if self.gate.is_some() => {
                                self.pulse = Some(Pulse::new(now));
                                Request::FollowLeased
                            }
                            None if self.options.binary => Request::FollowSlots,
                            None => Request::Follow,
                        }
                    };
                    if self.options.session.is_some() {
                        self.pulse = Some(Pulse::new(now));
                    } else if let Some(point) = self.pin.seen() {
                        self.send(Request::Witness(point))?;
                    }
                    self.send(join)?;
                }
                Event::Closed(g, e) if g == self.generation => {
                    if e.to_string().starts_with("shared history unavailable") {
                        self.pin.blocked = Some("Shared history unavailable · Writes paused");
                    }
                    return Err(e);
                }
                Event::Frame(g, time, len, snap) if g == self.generation => {
                    self.enqueue(time, len, snap)?;
                }
                _ => (),
            }
        }
        while self.pending.front().is_some_and(|(due, ..)| *due <= now) {
            let (_, bytes, frame) = self.pending.pop_front().unwrap();
            let snap = match *frame {
                Frame::View(s) => Box::new(s),
                Frame::Routed(..)
                | Frame::Watch(_)
                | Frame::Reply(_)
                | Frame::Unavailable
                | Frame::Asset(..)
                | Frame::Renewed(..) => {
                    return Err(invalid("unexpected origin envelope"));
                }
                Frame::Browser(serial, handle) => {
                    self.interaction.reply(&self.options, serial, handle);
                    continue;
                }
                Frame::Echo(seq) => {
                    let p = self
                        .pulse
                        .as_mut()
                        .ok_or_else(|| invalid("unexpected probe"))?;
                    if seq <= p.echoed || seq > p.sent {
                        return Err(invalid("invalid probe echo"));
                    }
                    p.echoed = seq;
                    p.progress = now;
                    if std::mem::take(&mut p.waiting) {
                        self.remount()?;
                    }
                    continue;
                }
                Frame::Chunk(chunk) => {
                    self.assets.accept(chunk, core)?;
                    if self.options.stats {
                        eprintln!(
                            "kui resources: {} B payload, {}",
                            self.assets.received,
                            self.assets.summary()
                        );
                    }
                    self.remount()?;
                    self.fetch()?;
                    continue;
                }
            };
            if self.drop_receipt
                && snap
                    .root
                    .props
                    .get("reply")
                    .is_some_and(|r| r["changed"] == true && r["receipt"].is_object())
            {
                self.drop_receipt = false;
                eprintln!("kui connect: dropping committed receipt and disconnecting");
                self.detach(self.options.offline);
                break;
            }
            if self.options.session.is_none() {
                self.pin.accept(&snap.root.props)?;
            }
            self.apply(snap, bytes, core)?;
        }
        if let Some(p) = self.pulse.as_mut().filter(|p| p.next <= now) {
            let (seq, warn) = p.probe(now, self.options.profile, self.options.session.is_some())?;
            self.send(Request::Probe(seq))?;
            if warn {
                self.interaction.cancel_launch();
                self.remount()?;
            }
        }
        self.flush(false)
    }
    fn control(&mut self, n: u8) {
        if n == 8 {
            if let Some(path) = self.gate.clone() {
                std::thread::spawn(move || {
                    let path = std::path::PathBuf::from(path);
                    let result = if path.exists() {
                        std::fs::remove_file(path)
                    } else {
                        std::fs::write(path, "blocked")
                    };
                    if let Err(e) = result {
                        eprintln!("kui: UDP simulation: {e}");
                    }
                });
            }
        } else if n == 7 {
            if let Some(marker) = self.restart.clone() {
                std::thread::spawn(move || {
                    if let Err(e) = std::fs::write(marker, "manual") {
                        eprintln!("kui connect: restart failed: {e}");
                    }
                });
            }
        } else if n == 6 {
            if self.snapshot.as_ref().is_some_and(|s| {
                ["shared", "receipts"]
                    .iter()
                    .any(|key| s.root.props.get(*key) == Some(&Value::Bool(true)))
            }) {
                self.drop_receipt = !self.drop_receipt;
                eprintln!(
                    "kui connect: drop next write receipt = {}",
                    self.drop_receipt
                );
            }
        } else if n == 5 && self.collection() {
            return;
        } else if n == 5 {
            self.optimistic = !self.optimistic;
            if let Err(e) =
                self.mount
                    .overlay(&self.lua, &self.state, self.optimistic || !self.online)
            {
                eprintln!("kui connect: {e}");
            }
        } else if n == 4 && !self.denied {
            eprintln!(
                "kui connect: cutting connection for {:?}",
                self.options.offline
            );
            self.cut_single_origin();
            self.detach(self.options.offline)
        } else {
            self.options.profile.adjust(n);
            eprintln!("kui connect: {:?}", self.options.profile)
        }
        if let Some(w) = &self.wake {
            w.wake()
        }
    }
}

// Kept outside the document so status also works when the host is unreachable.
// A viewport float leaves the app's layout and scroll offsets alone.
fn connection_notice(
    ui: &mut Ui<'_>,
    online: bool,
    pending: usize,
    rejected: bool,
    mut messages: Vec<&str>,
) {
    if rejected {
        messages.push("Some changes were rejected · Check your edits");
    }
    if online && messages.is_empty() {
        return;
    }
    let mut message = messages.join("\n");
    if !online {
        if !message.is_empty() {
            message.push('\n');
        }
        match pending {
            0 => message.push_str("Offline · Reconnecting…"),
            1 => message.push_str("Offline · 1 local draft · Reconnecting…"),
            n => message.push_str(&format!("Offline · {n} local drafts · Reconnecting…")),
        }
    }
    ui.with_keyed(
        "kui:connection",
        NodeSpec::column()
            .max_width(ui.viewport().w)
            .float(
                FloatConfig::viewport()
                    .inside(Align::Center, Align::End)
                    .offset(0.0, -8.0)
                    .fit(),
            )
            .pad_xy(12.0, 7.0)
            .radius(7.0)
            .bg(Color::hex(0xffcf69ff))
            .live(Live::Polite),
        |ui| {
            for line in message.lines() {
                ui.text(
                    line,
                    TextStyle::new(13.0).bold().color(Color::hex(0x32220aff)),
                );
            }
        },
    );
}

impl App for Viewer {
    fn setup(&mut self, waker: Waker) {
        if let Some(vm) = &self.surface_vm {
            vm.set_app_data(waker.clone());
        }
        if let Some(inner) = &mut self.embedded {
            inner.setup(waker.clone());
        }
        self.wake = Some(waker)
    }
    fn on_input(&mut self, event: &InputEvent) -> bool {
        if self.pack.is_some() {
            return false;
        }
        if let InputEvent::KeyDown(k) = event {
            let n = match k.code {
                KeyCode::F(8) if self.gate.is_some() => 8,
                KeyCode::Char('8') if k.mods.ctrl && self.gate.is_some() => 8,
                KeyCode::F(7) if self.restart.is_some() => 7,
                KeyCode::Char('7') if k.mods.ctrl && self.restart.is_some() => 7,
                KeyCode::F(n @ 1..=6) => n,
                KeyCode::Char(c @ '1'..='6') if k.mods.ctrl => c as u8 - b'0',
                _ => return false,
            };
            if !k.repeat {
                self.control(n)
            }
            return true;
        }
        false
    }
    fn on_event(&mut self, ev: kui_core::UiEvent) {
        if ev.origin == OriginId::HOST
            && let Some(action) = ev.message::<String>()
            && let Some(request) =
                self.interaction
                    .click(&self.options, self.online && !self.waiting(), &action)
            && self.send(request).is_err()
        {
            self.interaction
                .reply(&self.options, self.interaction.serial(), None);
        }
        if ev.origin == OriginId::HOST
            && ev.message::<String>().as_deref() == Some("play-installed")
            && self.child.is_none()
            && let Some((_, dir)) = self.offered_app()
        {
            match std::env::current_exe()
                .and_then(|exe| std::process::Command::new(exe).arg("run").arg(dir).spawn())
            {
                Ok(child) => self.child = Some(child),
                Err(e) => eprintln!("kui connect: local app launch failed: {e}"),
            }
        }
    }
    fn after_input(&mut self, core: &mut kui_core::Core) {
        super::worker::dispatch(self.early_input.as_ref(), core);
    }
    fn before_frame(&mut self, core: &mut kui_core::Core) {
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(None) => (),
                Ok(Some(_)) => self.child = None,
                Err(e) => eprintln!("kui connect: local app: {e}"),
            }
        }
        if let Err(e) = self.advance(core) {
            self.detach(Duration::from_secs(1));
            if self.options.session.is_some() && e.kind() == io::ErrorKind::PermissionDenied {
                self.cut_single_origin();
                self.denied = true;
                self.retry = None;
                eprintln!("kui connect: {e}");
            } else {
                eprintln!("kui connect: {e}, retrying");
            }
        }
        // Only an actual placement starts the installed worker. A page cut
        // leaves the mount intact, including its independent action table.
        if let Some(inner) = &mut self.embedded
            && self.snapshot.is_some()
            && self.mount.surface.is_none()
        {
            inner.before_frame(core);
        }
    }
    fn view(&mut self, ui: &mut Ui<'_>) {
        ui.configure_root(NodeSpec::column().fill());
        crate::kit::seed(ui, self.kit);
        self.interaction
            .view(ui, &self.options, self.online && !self.waiting());
        if self.child.is_some() {
            ui.request_frame_at(ui.now() + 0.5);
        }
        if let Some((id, _)) = self.offered_app() {
            let running = self.child.is_some();
            let label = id.replace('-', " ");
            ui.with_keyed(
                "kui:installed",
                NodeSpec::row()
                    .grow_width()
                    .bg(Color::hex(0x20243aff))
                    .pad_xy(18., 6.)
                    .gap(14.)
                    .cross_align(Align::Center),
                |ui| {
                    kui_native::widgets::button_with(
                        ui,
                        "kui:play",
                        &if running {
                            format!("{label} is open")
                        } else {
                            format!("Play {label}")
                        },
                        kui_native::widgets::button_spec(&ui.theme(), &ui.metrics())
                            .on_click("play-installed")
                            .disabled(running),
                        None,
                    );
                    if ui.viewport().w >= 510.0 {
                        ui.text(
                            "Installed locally  ·  Opens in a new window",
                            TextStyle::new(13.).color(Color::hex(0xf7f4ebff)),
                        );
                    }
                },
            );
        }
        let p = self.options.profile;
        let status = if self.denied && self.options.session.as_ref().is_some_and(|c| c.is_guest()) {
            "Document unavailable"
        } else if self.denied {
            "Access denied"
        } else if let Some(reason) = self.pin.blocked {
            reason
        } else if self.drop_receipt {
            "F6 · Drop next receipt"
        } else if self.waiting() {
            "Waiting for host"
        } else if self.online {
            "Live"
        } else if self.snapshot.is_some() {
            "Offline"
        } else {
            "Connecting"
        };
        let rate = if p.kbps == 0 {
            "uncapped".into()
        } else {
            format!("{} kbps", p.kbps)
        };
        let pending = if self.state.pending() > 0 {
            format!(" · {} pending", self.state.pending())
        } else if self.inflight != 0 {
            " · pending".into()
        } else {
            String::new()
        };
        let feedback = self
            .feedback
            .map(|ms| format!(" · server {ms} ms"))
            .unwrap_or_default();
        let mode = if self.optimistic {
            "Optimistic"
        } else {
            "Confirmed"
        };
        let title = if let Some(profile) = &self.options.session {
            format!("kui://{} · {}", profile.name, profile.label())
        } else if self.embedded.is_some() {
            "Kui  /  Embedded worker".to_owned()
        } else if self.collection() {
            self.options.client.as_ref().map_or_else(
                || "Kui collection".to_owned(),
                |name| format!("Kui · {name}"),
            )
        } else {
            format!("Kui  /  Server  /  F5 {mode}")
        };
        let path = self
            .net
            .as_ref()
            .and_then(|net| net.path)
            .map_or(String::new(), |label| format!(" · {label}"));
        if self.worker.as_ref().is_some_and(|w| w.busy())
            || self.embedded.as_ref().is_some_and(|v| {
                v.worker.as_ref().is_some_and(|w| w.busy())
                    || (v.retry.is_some()
                        && self.snapshot.is_some()
                        && self.mount.surface.is_none())
            })
        {
            // Fallback for a child killed by the watchdog before its normal wake.
            ui.request_frame_at(ui.now() + 0.5);
        }
        if self.pack.is_some() {
            ui.window_title(if self.online {
                "Kui  /  Local worker"
            } else {
                "Kui  /  Starting local worker…"
            });
        } else {
            ui.window_title(&format!("{title}  /  {status}{path}{pending}  ·  {} ± {} ms each way  ·  {rate}{feedback}  ·  F3 profile  F4 cut",p.latency,p.jitter));
        }
        // An embedded document uses the guest's Lua view. Only the parent
        // renders native notices and schedules their expiry.
        let now = Instant::now();
        let guest = self
            .embedded
            .as_ref()
            .filter(|_| self.snapshot.is_some() && self.mount.surface.is_none());
        let input_warning = self
            .input_warning
            .max(guest.and_then(|v| v.input_warning))
            .filter(|t| *t > now);
        let draft_warning = self.draft_warning.filter(|t| *t > now);
        let guest_warning = guest.and_then(|v| v.draft_warning).filter(|t| *t > now);
        // Independent warnings can overlap for their entire lifetime.
        // Present them together in one live region with separate deadlines.
        let mut messages = Vec::new();
        if let Some(message) = self.pin.blocked {
            messages.push(message);
        }
        if input_warning.is_some() {
            messages.push("Edit too large · 16 KiB request limit");
        }
        if guest_warning.is_some() {
            messages.push("Embedded app · Some changes were rejected");
        }
        let visitor = self.options.session.as_ref().is_some_and(|c| c.is_guest());
        if self.denied {
            messages.push(if visitor {
                "Document unavailable · Check the guest link and document name"
            } else {
                "Access denied · Check enrollment and reopen the viewer"
            });
        } else if self.options.session.is_some() && !self.online && self.generation > 1 {
            messages.push(if visitor {
                "Guest session unavailable · Check the network and link · Retrying…"
            } else {
                "Session unavailable · Check the network and enrollment · Retrying…"
            });
        }
        let show_offline = !self.denied
            && self.pin.blocked.is_none()
            && self.snapshot.is_some()
            && !self.collection()
            && !self.online;
        connection_notice(
            ui,
            !show_offline,
            self.state.pending(),
            draft_warning.is_some(),
            messages,
        );
        if let Some(t) = [
            self.pulse.as_ref().map(|p| p.next),
            self.retry,
            self.cut,
            self.pending.front().map(|p| p.0),
            draft_warning,
            guest_warning,
            input_warning,
        ]
        .into_iter()
        .flatten()
        .min()
        {
            ui.request_frame_at(
                ui.now() + t.saturating_duration_since(Instant::now()).as_secs_f64(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kui_native::{Core, testing::Drive};

    #[test]
    fn shaped_documents_leave_room_for_heartbeats_until_silence_timeout() {
        let (ext, rx) = bridge().unwrap();
        let mut app = viewer(local_options(), OriginId::HOST, ext.lua().clone(), rx);
        let now = Instant::now();
        let mut p = Pulse::new(now);
        let mut profile = link::Profile::default();
        profile.adjust(3);
        profile.adjust(3);
        let due = Lane::default().due(now, 600 * 1024, profile);
        assert!(due > now + Duration::from_secs(19));
        app.pulse = Some(Pulse::new(now));
        for t in 0..=30 {
            let (seq, warn) = p
                .probe(now + Duration::from_secs(t), profile, true)
                .unwrap();
            assert_eq!(warn, t == 3);
            let frame = Box::new(Frame::Echo(seq));
            app.check_room(&frame).unwrap();
            app.pending.push_back((due, 16, frame));
        }
        assert!(
            p.probe(now + Duration::from_secs(31), profile, true)
                .is_err()
        );
        app.check_room(&Frame::Chunk(vec![])).unwrap();
    }

    #[test]
    fn predicted_values_drop_incompatible_display_props_until_confirmation() {
        let lua = Lua::new();
        for (kind, property, field, old, new, key, display) in [
            (
                "kit/checkbox",
                "checked",
                "checked",
                json!(false),
                json!(true),
                "mixed",
                json!(true),
            ),
            (
                "kit/slider",
                "value",
                "value",
                json!(0),
                json!(0.5),
                "value_label",
                json!("Unlimited"),
            ),
        ] {
            let node:Node=serde_json::from_value(json!({
                "kind":{"Component":kind},"props":{(property):old,(key):display},
                "events":{"change":{"id":1,"binding":{"property":property,"field":field,"draft":false}}}
            })).unwrap();
            let mut mount = Mount::default();
            let props = mount
                .node(&lua, &node, true)
                .unwrap()
                .get::<Table>("props")
                .unwrap();
            let mut state = LocalState::default();
            assert!(state.write(&mount.actions[&1], &old, &json!({(field):new}), 1, true));
            mount.overlay(&lua, &state, true).unwrap();
            assert!(!props.contains_key(key).unwrap());
            mount.overlay(&lua, &state, false).unwrap();
            assert_eq!(
                lua.from_value::<Value>(props.get(key).unwrap()).unwrap(),
                display
            );
        }
    }

    #[test]
    fn resumed_drafts_use_the_applied_tree_and_current_binding() {
        use super::super::patch::{self, Body};
        let lua = Lua::new();
        let base = std::sync::Arc::new(Snapshot {
            revision: Some(7), session: 99, id: 15, ack: 3,
            last_rejected: None, stamp: 0, offer: None,
            root: serde_json::from_value(json!({
                "kind":{"Component":"kit/text_field"}, "props":{"value":"old"},
                "events":{"change":{"id":1,"binding":{"field":"text","property":"value","draft":true}}}
            })).unwrap(),
        });
        for remote in ["old", "sent", "draft", "different"] {
            let mut cached = Mount::default();
            cached.node(&lua, &base.root, true).unwrap();
            let mut state = LocalState::default();
            let write = |state: &mut LocalState, seq, value| {
                assert!(state.write(
                    &cached.actions[&1],
                    &cached.values[&1],
                    &json!({"text":value}),
                    seq,
                    false
                ));
            };
            write(&mut state, 4, "sent");
            assert_eq!(state.outgoing(true).len(), 1);
            state.disconnect();
            write(&mut state, 5, "draft");
            let mut new = base.root.clone();
            new.props.insert("value".into(), json!(remote));
            let root = if remote == "old" {
                Body::Resume {
                    from: 7,
                    change: None,
                }
            } else {
                Body::resume(7, &base.root, &new).unwrap()
            };
            let wire = Snapshot {
                session: 99,
                revision: Some(if remote == "old" { 7 } else { 8 }),
                id: 1,
                ack: 0,
                last_rejected: None,
                stamp: 0,
                offer: None,
                root,
            }
            .encode()
            .unwrap();
            let decoded = patch::decoder(Some(base.clone()))(&wire[4..]).unwrap();
            assert_eq!(decoded.root, new);
            let mut live = Mount::default();
            live.node(&lua, &decoded.root, true).unwrap();
            let rejected = live.reconcile(&mut state, decoded.ack, true);
            assert_eq!(
                rejected,
                if remote == "different" {
                    vec![1]
                } else {
                    vec![]
                }
            );
            let expected = if matches!(remote, "old" | "sent") {
                vec![(1, 5, json!("draft"))]
            } else {
                vec![]
            };
            assert_eq!(state.outgoing(true), expected);
        }
    }

    #[test]
    fn disabled_fields_on_reconnect_cannot_silently_consume_a_draft() {
        let lua = Lua::new();
        for (remote, rejected) in [("old", vec![1]), ("edited", vec![])] {
            let mut node: Node = serde_json::from_value(json!({
                "kind":{"Component":"kit/text_field"}, "props":{"value":"old"},
                "events":{"change":{"id":1,"binding":{"field":"text","property":"value","draft":true}}}
            })).unwrap();
            let mut cached = Mount::default();
            cached.node(&lua, &node, false).unwrap();
            let mut state = LocalState::default();
            assert!(state.write(
                &cached.actions[&1],
                &cached.values[&1],
                &json!({"text":"edited"}),
                1,
                false
            ));
            node.props.insert("disabled".into(), json!(true));
            node.props.insert("value".into(), json!(remote));
            let mut live = Mount::default();
            let props = live
                .node(&lua, &node, true)
                .unwrap()
                .get::<Table>("props")
                .unwrap();
            assert!(!props.contains_key("on_change").unwrap());
            assert_eq!(live.reconcile(&mut state, 0, true), rejected);
            assert!(state.outgoing(true).is_empty());
        }
    }

    #[test]
    fn disconnect_disables_app_menu_shortcuts_until_resume() {
        let node: Node = serde_json::from_value(json!({
            "kind":"MenuBar", "props":{"standard_menus":true, "menu":[{"label":"File",
                "items":[{"label":"Save","id":"save","accel":"mod+s"},{"label":"Revert","enabled":false}]}]},
            "events":{"menu":{"id":1,"binding":null}}
        })).unwrap();
        let lua = Lua::new();
        for online in [false, true] {
            let bar = Mount::default().node(&lua, &node, online).unwrap();
            assert!(bar.get::<bool>("standard_menus").unwrap());
            assert_eq!(bar.contains_key("on_menu").unwrap(), online);
            let menus: Value = lua.from_value(bar.get("menu").unwrap()).unwrap();
            let file = &menus[0];
            assert_eq!(file["enabled"].as_bool().unwrap_or(true), online);
            assert_eq!(
                file["items"][0]["enabled"].as_bool().unwrap_or(true),
                online
            );
            assert_eq!(file["items"][1]["enabled"], false);
        }
    }

    #[test]
    fn submit_uses_pending_change_and_checks_the_whole_request() {
        let node: Node = serde_json::from_value(json!({
            "kind":{"Component":"kit/search"}, "props":{"value":"a"},
            "events":{"change":{"id":1,"binding":{"field":"text","property":"value","draft":true}},
                      "submit":{"id":2,"binding":null}}
        }))
        .unwrap();
        let lua = Lua::new();
        let mut mount = Mount::default();
        mount.node(&lua, &node, true).unwrap();
        let mut state = LocalState::default();
        let intent = |text: &str| Intent {
            id: 2,
            data: json!({"text":text}),
        };
        for binary in [true, false] {
            assert!(
                mount
                    .command(
                        &state,
                        intent(&"a".repeat(super::super::MAX_INPUT)),
                        1,
                        1,
                        binary
                    )
                    .is_none()
            );
        }
        assert!(state.write(
            &mount.actions[&1],
            &mount.values[&1],
            &json!({"text":"ab"}),
            1,
            true
        ));
        let Some(Request::Invoke { data, .. }) = mount.command(&state, intent("a"), 2, 1, true)
        else {
            panic!()
        };
        assert_eq!(data, json!({"text":"ab"}));
    }

    #[test]
    fn draft_budget_includes_envelope_and_json_escaping() {
        for binary in [false, true] {
            assert!(!binding_fits(
                1,
                1,
                "text",
                &json!("x".repeat(super::super::MAX_INPUT)),
                binary
            ));
            assert!(binding_fits(1, 2, "text", &json!("next"), binary));
        }
        let text = json!("\n".repeat(9000));
        assert!(binding_fits(1, 3, "text", &text, true));
        assert!(!binding_fits(1, 3, "text", &text, false));
    }

    #[test]
    fn adding_ctrl_while_a_digit_is_held_does_not_consume_its_release() {
        let (ext, rx) = bridge().unwrap();
        let mut app = viewer(local_options(), OriginId::HOST, ext.lua().clone(), rx);
        let mut digit = kui_core::KeyPress::new(KeyCode::Char('3'), Default::default());
        assert!(!app.on_input(&InputEvent::KeyDown(digit.clone())));
        digit.mods.ctrl = true;
        assert!(!app.on_input(&InputEvent::KeyUp(digit.released())));
    }

    #[test]
    fn mounted_guest_warnings_reach_the_outer_view_and_expire() {
        let build = |guest| {
            let (ext, rx) = bridge_for(guest).unwrap();
            viewer(local_options(), OriginId::HOST, ext.lua().clone(), rx)
        };
        let mut parent = build(false);
        parent.online = true;
        parent.retry = None;
        parent.snapshot = Some(std::sync::Arc::new(Snapshot {
            revision: None,
            session: 1,
            id: 1,
            ack: 0,
            last_rejected: None,
            stamp: 0,
            offer: None,
            root: serde_json::from_value(json!({"kind":"Row"})).unwrap(),
        }));
        let mut child = build(true);
        child.retry = None;
        child.input_warning = Some(Instant::now() + Duration::from_secs(8));
        parent.embedded = Some(Box::new(child));
        let mut d = Drive::new(Core::new(), 600., 400.);
        let key = "kui:connection";
        d.frame(&mut parent);
        assert!(d.texts_under(key)[0].contains("too large"));
        parent.mount.surface = Some("absent".into());
        d.frame(&mut parent);
        assert!(d.key_of(key).is_none());
        parent.mount.surface = None;
        let child = parent.embedded.as_mut().unwrap();
        child.draft_warning = child.input_warning;
        parent.draft_warning = child.input_warning;
        d.frame(&mut parent);
        let text = d.texts_under(key).join(" ");
        assert!(
            text.contains("too large")
                && text.contains("Embedded app")
                && text.contains("Check your edits"),
            "{text:?}"
        );
        parent.draft_warning = None;
        parent.embedded.as_mut().unwrap().input_warning = Some(Instant::now());
        d.frame(&mut parent);
        assert!(d.texts_under(key)[0].contains("rejected"));
        parent.embedded.as_mut().unwrap().draft_warning = Some(Instant::now());
        d.frame(&mut parent);
        assert!(d.key_of(key).is_none());
    }

    #[test]
    fn offline_notice_keeps_the_viewport_and_clears_on_restore() {
        struct Screen(bool, usize, bool);
        impl App for Screen {
            fn view(&mut self, ui: &mut Ui<'_>) {
                ui.configure_root(NodeSpec::column().fill());
                ui.leaf_keyed("app", NodeSpec::column().fill());
                connection_notice(ui, self.0, self.1, self.2, vec![]);
            }
        }
        let mut d = Drive::new(Core::new(), 420.0, 200.0);
        d.frame(&mut Screen(true, 1, false));
        assert!(d.key_of("kui:connection").is_none());
        let app = d.key_of("app").unwrap();
        let before = d.rect_of(app).unwrap();
        d.frame(&mut Screen(false, 1, false));
        assert_eq!(d.rect_of(app).unwrap(), before);
        let key = "kui:connection";
        let notice = d.key_of(key).unwrap();
        let rect = d.rect_of(notice).unwrap();
        assert!(rect.w > 100.0 && rect.x >= 0.0 && rect.x + rect.w <= 420.0);
        assert!(d.texts_under(key)[0].contains("1 local draft"));
        d.frame(&mut Screen(true, 0, true));
        assert!(d.texts_under(key)[0].contains("rejected"));
        d.frame(&mut Screen(true, 0, false));
        assert!(d.key_of(key).is_none());
        assert!(d.warnings().is_empty());
    }
    #[test]
    fn named_outboxes_separate_case_and_require_explicit_legacy_migration() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert_eq!(client_dir(root, None).unwrap(), root);
        let dir = |name| client_dir(root, Some(name));
        assert_eq!(dir("Local").unwrap(), root);
        assert_ne!(dir("local").unwrap(), root);
        std::fs::create_dir(root.join("Local")).unwrap();
        assert!(client_dir(root, None).is_err());
        assert!(dir("Local").is_err());
        let alice = dir("Alice").unwrap();
        std::fs::create_dir(&alice).unwrap();
        assert!(!dir("alice").unwrap().exists());
        assert_eq!(dir("CON").unwrap(), root.join("client.434f4e"));
        std::fs::create_dir(root.join("Bob")).unwrap();
        assert!(dir("bob").is_err());
        assert!(dir("Bob").is_err());
        assert!(root.join("Bob").exists());
        assert_eq!(dir("Alice").unwrap(), alice);
    }

    #[test]
    fn durable_outbox_reopens_as_a_query_and_clears_on_matching_receipt() {
        let tmp = tempfile::tempdir().unwrap();
        let start = |port| {
            let (ext, _) = bridge().unwrap();
            let lua = ext.lua();
            install_outbox(lua, tmp.path().to_owned(), port).unwrap();
            lua.load(r#"
            connected,stream_id,host_session=true,1,"123"
            function install(reply)
              document={name="kui/collection",props={key="list",journal=string.rep("b",32),
                shared=true,count=1,page_size=16,reply=reply,append={inputs={title={required=true}}}},
                children={item={row{}}}}
              collection_apply()
            end
            install({start=1,rows={{id=1,fields={title="old"}}}})
            "#).exec().unwrap();
            ext
        };
        let first = start(101);
        let id: String = first
            .lua()
            .load(
                r#"
            connected=false
            on_event({intent={kind="input",field="title"},change={text="saved"}})
            on_event({intent={kind="append"}})
            local r=collection_resume()
            assert(r.pending.kind=="append" and r.pending.values.title=="saved")
            return r.pending.op
        "#,
            )
            .eval()
            .unwrap();
        assert_eq!(id.len(), 32);
        drop(first);
        let second = start(202);
        second.lua().globals().set("expected", id).unwrap();
        second
            .lua()
            .load(
                r#"
            local r=collection_resume()
            assert(r.pending.kind=="recover" and r.pending.op==expected and not r.pending.values)
            stream_id=2
            install({op=expected,receipt={op="unrelated",decision="accepted"}})
            assert(collection_resume().pending.op==expected)
            stream_id=3
            install({op=expected,receipt={op=expected,decision="accepted"}})
            assert(collection_resume()==nil)
        "#,
            )
            .exec()
            .unwrap();
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    }
    #[test]
    fn cold_viewer_fetches_the_whole_page_after_a_single_row_reply() {
        for (count, pending, broken) in [
            (5, false, false),
            (5, true, false),
            (1, true, false),
            (1, false, true),
        ] {
            let (ext, intents) = bridge().unwrap();
            let lua = ext.lua();
            lua.globals().set("count", count).unwrap();
            lua.globals().set("pending", pending).unwrap();
            lua.globals().set("broken", broken).unwrap();
            lua.load(r#"
                connected, stream_id, host_session = true, 1, "1"
                local function noop() end
                local env = { viewport_w = 500, viewport_h = 500, scroll_geometry = noop,
                    request_frame_for = noop, set_scroll = noop, shift_scroll = noop }
                local saved = false
                function save_outbox() saved = true end
                function load_outbox()
                  if broken then error("unreadable") end
                  if pending then return {key="tasks",views={},sent="last",
                    queue={{kind="set",id=1,source="tasks",op="last",field="done",value=true}}} end
                end
                document = {name="kui/collection", props={
                    key="tasks",count=count,page_size=16,flags={done={}},on_collection={action_id=5},
                    reply={op="last",row={id=1,fields={done=true}}}
                },children={
                    layout={column{column{slot="items"},text("",{metric="status"})}},
                    item={row{height=32}}
                }}
                local layout = view(env)
                if broken then
                    on_event({id=1,intent={kind="toggle",field="done"}})
                    assert(view(env)[2].value:find("unreadable"))
                end
                assert(saved == pending)
            "#).exec().unwrap();
            if count > 1 {
                let page = intents.try_recv().unwrap().data;
                assert_eq!(page["kind"], "page");
                assert_eq!(page["start"], 1);
            }
            assert!(intents.try_recv().is_err());
        }
    }

    #[test]
    fn malformed_outbox_cannot_match_an_untagged_page_or_be_overwritten() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("collection-1234-42.json");
        let task = json!({"kind":"set","source":"tasks","id":1,"field":"done","value":true});
        let bad_set = |extra: Value| {
            let mut op = task.clone();
            op["op"] = json!("last");
            op.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            (json!([op]), json!({}))
        };
        for (queue, views) in [
            bad_set(json!({"id":4294967296_u64})),
            bad_set(json!({"base":-1})),
            bad_set(json!({"unexpected":true})),
            bad_set(json!({"op":"a".repeat(81)})),
            bad_set(json!({"value":"a".repeat(16384)})),
            (json!([task]), json!({})),
            (json!({"2":task}), json!({})),
            (
                json!([{"source":"tasks","op":"a","kind":"unknown"}]),
                json!({}),
            ),
            (
                json!([]),
                json!({"tasks":{"inserts":[{"origin":"x","error":"expired"}],"errors":{}}}),
            ),
            (
                json!([]),
                json!({"tasks":{"inserts":{"x":{"values":{},"error":"expired"}},"errors":{}}}),
            ),
            (
                json!([]),
                json!({"tasks":{"inserts":[],"errors":{"1":"failed"}}}),
            ),
        ] {
            let contents = json!({"key":"tasks","views":views,"queue":queue}).to_string();
            std::fs::write(&file, &contents).unwrap();
            let (ext, _) = bridge().unwrap();
            let lua = ext.lua();
            install_outbox(lua, tmp.path().to_owned(), 1234).unwrap();
            lua.load(
                r#"
                connected,stream_id,host_session=true,1,"42"
                document={name="kui/collection", props={
                    key="tasks",count=1,page_size=16,flags={done={}},append={inputs={title={}}},
                    reply={start=1,rows={{id=1,fields={done=false}}}}
                },children={item={row{height=32}}}}
                collection_apply()
                on_event({id=1,intent={kind="toggle",field="done"}})
            "#,
            )
            .exec()
            .unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), contents);
        }
    }

    #[test]
    fn collection_binds_literals_and_reconciles_assignments() {
        let (ext, intents) = bridge().unwrap();
        let lua = ext.lua();
        lua.load(r#"
            connected, stream_id, host_session = true, 1, "1"
            local function noop() end
            env = { viewport_w = 500, viewport_h = 500, scroll_geometry = noop,
                request_frame_for = noop, set_scroll = noop, shift_scroll = noop }
            function publish(reply)
                document = { name = "kui/collection", props = {
                    key = "catalog", count = 1, page_size = 16, reply = reply,
                    on_collection = { action_id = 17 },
                    flags = { picked = { tally = "total" } },
                    append = { inputs = { title = { required = true, max_bytes = 100 } } }
                }, children = {
                    layout = { column {
                        row { editor = "title", activate = {kind = "append"} },
                        column { slot = "items" }, text("", { metric = "queued" }),
                        text("", { metric = "status" })
                    } },
                    item = { row { height = 36, activate = {kind = "toggle", field = "picked"},
                        text("", { bind = "title" }), text("", { bind = "total" }) } }
                } }
            end
            base = {start = 1, rows = {{ id = 1, fields = {title = "A", picked = false, total = 7} }}}
            publish(base)
            local layout = view(env)
            connected = false
            local click = layout[2][1][1].on_click
            on_event(click)
            assert(view(env)[2][1][1][2].value == "8")
            on_event(click)
            assert(view(env)[3].value == "0")
            on_event(click)
            local change = layout[1].on_change
            change.change = {text = string.rep("x",101)}
            on_event(change)
            on_event(layout[1].on_submit)
            local rejected = view(env)
            assert(rejected[3].value == "1" and rejected[4].value:find("Offline"))
            assert(rejected[4].value:find("Limit exceeded"))
            change.change = {text = "return 1 + 2"}
            on_event(change)
            assert(not view(env)[4].value:find("Limit exceeded"))
            on_event(layout[1].on_submit)
            layout = view(env)
            assert(layout[1].value == "" and layout[3].value == "2")
            assert(layout[2][2][1][1].value == "return 1 + 2")
            connected, stream_id = true, 2
            publish(base)
            view(env)
            -- Inverting an in-flight assignment must enqueue a correction.
            on_event(click)
            assert(view(env)[2][1][1][2].value == "7")
        "#).exec().unwrap();
        let first = intents.try_recv().unwrap();
        assert_eq!(first.id, 17);
        assert_eq!(first.data["kind"], "set");
        assert_eq!(first.data["value"], true);
        lua.globals()
            .set("ack", first.data["op"].as_str().unwrap())
            .unwrap();
        lua.load(
            r#"
            publish({op = ack, row = {id = 1, fields = {title = "A", picked = true, total = 8}}})
            local layout = view(env)
            assert(layout[2][1][1][2].value == "7" and layout[3].value == "2")
        "#,
        )
        .exec()
        .unwrap();
        let second = intents.try_recv().unwrap();
        assert_eq!(second.data["kind"], "append");
        assert_eq!(second.data["values"]["title"], "return 1 + 2");
        lua.globals()
            .set("ack", second.data["op"].as_str().unwrap())
            .unwrap();
        lua.load(
            r#"
            publish({op = ack, unknown = "expired", error = "Review",
                row = {id=1,origin=ack,fields={title="recorded",picked=true,total=8}}})
            local rows=view(env)[2]
            assert(rows[1].key==ack and rows[2].key=="review/"..ack)
            on_event({intent = {kind = "edit"}, origin = ack})
            assert(view(env)[1].value == "return 1 + 2")
        "#,
        )
        .exec()
        .unwrap();
        let correction = intents.try_recv().unwrap();
        assert_eq!(correction.data["value"], false);
        assert!(intents.try_recv().is_err());
    }

    #[test]
    fn selection_keeps_drafts_and_routes_late_edits_to_hidden_rows() {
        let (ext, intents) = bridge().unwrap();
        let lua = ext.lua();
        lua.load(r#"
            connected, stream_id, host_session = true, 1, "1"
            local function noop() end
            env = { viewport_w = 500, viewport_h = 500, scroll_geometry = noop,
                request_frame_for = noop, set_scroll = noop, shift_scroll = noop }
            function publish(reply)
                document = {name = "kui/collection", props = {
                    key = "catalog", page_size = 8, initial = "a",
                    sources = {{key = "a"}, {key = "b"}}, counts = {a=1, b=1},
                    reply = reply, on_collection = {action_id = 9},
                    append = {inputs = {title = {required = true}}}, editable = {title = true}
                }, children = {
                    layout = {column {
                        row {activate = {kind="select",key="a"}}, row {activate = {kind="select",key="b"}},
                        row {editor="title", activate={kind="append"}}, column {slot="items"},
                        text("", {metric="queued"}), text("", {metric="status"})
                    }},
                    item = {column {activate={kind="edit",field="title"},
                        text("", {bind="title",height=32}), text("Review", {height=24,conflict=true})}}
                }}
                return view(env)
            end
            function page(key)
                return {source=key, start=1, rows={{id=1, revision=0, fields={title=key}}}}
            end
            function type_into(layout, value)
                local change = layout[3].on_change
                change.change = {text=value}
                on_event(change)
            end
            local a = publish(page("a"))
            type_into(a, "draft A")
            local layout = publish(page("b"))
            connected = false
            on_event(layout[2].on_click)
            local b = view(env)
            assert(b[3].value == "" and b[4][1][1][1].value == "b")
            type_into(b, "draft B")
            on_event(b[4][1][1].on_click)
            b = view(env)
            assert(b[3].value == "b")
            type_into(b, "revised B")
            on_event(b[3].on_submit)
            b = view(env)
            assert(b[4][1][1][1].value == "revised B" and b[3].value == "draft B")
            on_event(b[1].on_click)
            local previous = view(env)
            assert(previous[3].value == "draft A" and previous[4][1][1][1].value == "a")
            assert(previous[5].value == "1")
        "#).exec().unwrap();
        assert!(intents.try_recv().is_err());
        lua.load("connected, stream_id = true, 2; publish(page('a'))")
            .exec()
            .unwrap();
        let edit = intents.try_recv().unwrap().data;
        assert_eq!(edit["source"], "b");
        assert_eq!(edit["base"], 0);
        assert_eq!(edit["value"], "revised B");
        lua.globals()
            .set("op", edit["op"].as_str().unwrap())
            .unwrap();
        lua.load(r#"
            local a = publish({op=op, source="b", row={id=1, revision=1, fields={title="remote B"}}, error="stale"})
            assert(a[3].value == "draft A" and a[4][1][1][1].value == "a" and a[5].value == "0")
            on_event(a[2].on_click)
            local b = view(env)
            assert(b[4][1][1][1].value == "remote B" and b[3].value == "draft B")
            on_event(b[4][1][1].on_click)
            assert(view(env)[3].value == "revised B")
            on_event(view(env)[3].on_submit)
            pending_height = view(env)[4][1].height
            on_event(view(env)[4][1][1].on_click)
            assert(view(env)[6].value == "Waiting for the previous edit")
        "#).exec().unwrap();
        let retry = intents.try_recv().unwrap().data;
        lua.globals()
            .set("op", retry["op"].as_str().unwrap())
            .unwrap();
        lua.load(
            r#"
            local b = publish({op=op, source="b", error="Review", unknown="expired"})
            assert(b[4][1].height == pending_height + 24 and b[6].value == "Review")
            on_event(b[4][1][1].on_click)
            on_event(view(env)[3].on_submit)
            on_event(view(env)[4][1][1].on_click)
            assert(view(env)[6].value == "Waiting for the previous edit")
        "#,
        )
        .exec()
        .unwrap();
        let accepted = intents.try_recv().unwrap().data;
        lua.globals()
            .set("op", accepted["op"].as_str().unwrap())
            .unwrap();
        lua.load(
            r#"
            local b = publish({op=op,source="b",receipt={op=op,decision="accepted"}})
            assert(b[6].value:find("accepted") and b[5].value=="0")
        "#,
        )
        .exec()
        .unwrap();
        assert!(intents.try_recv().is_err());
    }
}
