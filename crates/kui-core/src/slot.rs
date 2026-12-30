//! Components (ADR 0060, ADR 0067): what an extension provides for a host
//! to place, with props in and the host's own messages out.
//!
//! A placement is a position, not a node. `Ui::component` (or
//! `component_with`, with the host's children) is a call the host makes
//! anywhere among its children, and the instance draws then and there, as
//! children of the node the host is inside. The drawing is done by
//! whatever implements [`Fill`], which the frame was begun with
//! (`Core::frame_with`); the windowed runner hands in its [`Extensions`].
//! An app that loads no extensions never meets this module.
//!
//! Names are namespaced, and the host decides the namespace. An extension
//! names what it provides in its own vocabulary (`"panel"`, `"button"`, no
//! `/` in them). The host gives each extension a namespace when it loads
//! it ([`Extensions::push_as`]; [`Extensions::push`] uses the extension's
//! own name) and places by full name: `ui.component("fs/panel", &props)` is
//! the `"panel"` of the extension the host calls `fs`. The same plugin
//! loaded twice is two namespaces.
//!
//! ```rust
//! use kui_core::slot::{full_name, split_name, Extensions, ROOT_COMPONENT};
//!
//! assert_eq!(full_name("fs", "panel"), "fs/panel");
//! assert_eq!(split_name("left/fs/panel"), ("left/fs", "panel"));
//! assert_eq!(split_name("root"), ("", ROOT_COMPONENT));
//!
//! // The runner's list; `push_as(namespace, Box<dyn Extension>)` loads one.
//! let exts = Extensions::new();
//! assert!(exts.is_empty());
//! ```
//!
//! Every extension provides `"root"` ([`ROOT_COMPONENT`]), its `view`: one
//! that provides nothing else is placed as `ns/root` once after the host's
//! view, and a host that places `ns/root` itself moves it there. A `root`
//! is drawn fresh every frame — a view's state can change without an event
//! the core sees — where every other instance is replayed while what it
//! read holds.
//!
//! An extension may host extensions of its own, by the same mechanism one
//! level down: [`Fill::add`] loads one while a frame is being built, under
//! a namespace of its own in the same list; a guest places components like
//! anyone, except that it cannot place its own while it draws without a
//! spare handle ([`Extension::reentry`]; otherwise `recursive-component`).
//!
//! Each instance is keyed by where it was placed. It can hold the host's
//! own children — the fill marks where with `Ui::children(group)`, and the
//! host's [`Children`] builds them under the host's origin — and its events
//! reach whoever placed it as the messages passed in its props: the
//! extension answers an event with [`emit`], and [`Extensions::route`]
//! delivers the placer's message for that prop.

use crate::input::UiEvent;
use crate::key::Key;
use crate::runtime::Extension;
use crate::tree::OriginId;
use crate::ui::Ui;
use crate::value::Value;
use crate::window::WindowId;

/// Which component instance an extension is drawing, handed to
/// `Extension::view` and `Extension::component`.
#[derive(Clone, Copy, Debug)]
pub struct Instance<'a> {
    /// The component in the extension's own vocabulary — one it lists in
    /// `components`, or `"root"`.
    pub name: &'a str,
    /// The namespace the host gave this extension: what makes `name` a
    /// full name (`namespace/name`), and what tells one load of a plugin
    /// loaded twice from the other.
    pub namespace: &'a str,
    /// The props whoever placed it passed. Declared every frame and never
    /// retained — read it, do not keep it.
    pub params: &'a Value,
    /// The instance's own key: where it was placed (or its `key` prop),
    /// and the namespace the extension's nodes are keyed under.
    pub key: Key,
    /// The contribution slot it was placed in (ADR 0067, decision 13), or
    /// `None` for a placement by name.
    pub slot: Option<&'a str>,
}

/// One component an extension adds to a contribution slot (ADR 0067): the
/// slot's name — any string, by the convention `owner.place` — and one of
/// the components the extension provides. A host's `Ui::slot(name, props)`
/// places every contribution to `name`, by `order`, breaking ties in load order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contribution {
    pub slot: String,
    pub component: String,
    /// Where it goes among the slot's contributions: lower first, ties in
    /// load order. 0 by default.
    pub order: i32,
}

impl Contribution {
    pub fn new(slot: impl Into<String>, component: impl Into<String>) -> Self {
        Contribution {
            slot: slot.into(),
            component: component.into(),
            order: 0,
        }
    }

    pub fn order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }
}

/// The component every extension provides: its `view`.
pub const ROOT_COMPONENT: &str = "root";

/// What separates a namespace from a component name in a full name. A
/// namespace may contain it (the host chooses namespaces, and `"left/fs"`
/// is a fine one); a name an extension lists may not, so a full name
/// splits at its last one.
pub const NAMESPACE_SEPARATOR: char = '/';

/// `Value::Null` with a `'static` address, for an instance with no props.
pub static NULL_PARAMS: Value = Value::Null;

/// The host's children of a component instance, by group: what a fill's
/// `Ui::children(group)` builds, at the place the fill marked, under the
/// host's origin. A closure `|group, ui| …` is one; the unnamed group is
/// `""`.
pub trait Children {
    fn build(&mut self, group: &str, ui: &mut Ui<'_>);
}

impl<F: FnMut(&str, &mut Ui<'_>)> Children for F {
    fn build(&mut self, group: &str, ui: &mut Ui<'_>) {
        self(group, ui)
    }
}

/// The reply an extension answers an event with to raise one of its
/// component's events (ADR 0060): `prop` names the event prop the host
/// passed its message in (`"onSelect"`, or Lua's `"on_select"`), `fields`
/// what rides with it (`Value::Null` for nothing). [`Extensions::route`]
/// delivers the host's message for that prop, on the instance the event
/// came from, as an [`EventKind::Component`](crate::input::EventKind)
/// event; a prop the host left out delivers nothing.
pub fn emit(prop: &str, fields: Value) -> Value {
    Value::map([(EMIT_PROP, Value::str(prop)), (EMIT_FIELDS, fields)])
}

/// The two keys an [`emit`] reply is spelled with: reserved, so a reply
/// of the extension's own cannot be read as one.
pub const EMIT_PROP: &str = "$emit";
pub const EMIT_FIELDS: &str = "$fields";

/// An [`emit`] reply's prop and fields, or `None` for any other reply.
pub fn emit_of(reply: &Value) -> Option<(&str, &Value)> {
    let prop = reply.get_str(EMIT_PROP)?;
    Some((prop, reply.get(EMIT_FIELDS).unwrap_or(&NULL_PARAMS)))
}

/// The slot owns its key. Providers see just the remaining props.
#[doc(hidden)]
pub fn provider_props(props: &Value) -> std::borrow::Cow<'_, Value> {
    if let Value::Map(entries) = props
        && entries.iter().any(|(k, _)| k == "key")
    {
        return std::borrow::Cow::Owned(Value::Map(
            entries
                .iter()
                .filter(|(k, _)| k != "key")
                .cloned()
                .collect(),
        ));
    }
    std::borrow::Cow::Borrowed(props)
}

/// Whether a component prop is an event prop: `on` and then an upper-case
/// letter (`onSelect`) or an underscore (Lua's `on_select`).
pub fn is_event_prop(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() > 2 && b.starts_with(b"on") && (b[2].is_ascii_uppercase() || b[2] == b'_')
}

/// Whether event prop `prop` (either spelling) is the one whose field is
/// `field` — `onSelect` and `on_select` both match `select` — without
/// building the field.
pub fn prop_is_field(prop: &str, field: &str) -> bool {
    let rest = prop.strip_prefix("on").unwrap_or(prop);
    let rest = rest.strip_prefix('_').unwrap_or(rest);
    let mut a = rest.chars();
    let mut b = field.chars();
    match (a.next(), b.next()) {
        (Some(x), Some(y)) => x.to_lowercase().eq(std::iter::once(y)) && a.eq(b),
        (None, None) => true,
        _ => false,
    }
}

/// The field an event prop's data rides in on the host's message:
/// `onSelect` and `on_select` are both `select`.
pub fn event_field(prop: &str) -> String {
    let rest = prop.strip_prefix("on").unwrap_or(prop);
    let rest = rest.strip_prefix('_').unwrap_or(rest);
    let mut out = String::with_capacity(rest.len());
    let mut chars = rest.chars();
    if let Some(c) = chars.next() {
        out.extend(c.to_lowercase());
    }
    out.extend(chars);
    out
}

/// How many times an emit may be answered by another before the rest go to
/// the host instead ([`Extensions::route`]): a guest that placed a guest
/// hears its events and may emit in turn. Nesting is a few levels deep in
/// anything sane; this is the bound that keeps two extensions answering
/// each other from being an infinite loop.
pub const MAX_EMIT_HOPS: usize = 16;

impl Instance<'_> {
    /// The `"root"` instance as a test drives an extension without a
    /// runner: no namespace, no props, keyed under the root. The runner's
    /// own is `Instance { name: "root", namespace: <the host's> }`, keyed
    /// under `"ns/root"`.
    pub fn root() -> Instance<'static> {
        Instance {
            name: ROOT_COMPONENT,
            namespace: "",
            params: &NULL_PARAMS,
            key: Key::ROOT.str(ROOT_COMPONENT),
            slot: None,
        }
    }

    /// The full name a host places it by: `namespace/name`, or just `name`
    /// with no namespace (`Instance::root`).
    pub fn full_name(&self) -> String {
        full_name(self.namespace, self.name)
    }
}

/// `namespace/name`, or `name` alone when the namespace is empty.
pub fn full_name(namespace: &str, name: &str) -> String {
    if namespace.is_empty() {
        name.to_owned()
    } else {
        format!("{namespace}{NAMESPACE_SEPARATOR}{name}")
    }
}

/// The one entry in `Extension::components` that means "every name placed
/// under my namespace": for an extension that learns what it provides
/// after it loads (views registered at runtime).
pub const ANY_COMPONENT: &str = "*";

/// Splits a full name at its last separator into (namespace, name);
/// a name with none has the empty namespace.
pub fn split_name(full: &str) -> (&str, &str) {
    match full.rfind(NAMESPACE_SEPARATOR) {
        Some(i) => (&full[..i], &full[i + 1..]),
        None => ("", full),
    }
}

/// What draws components: the runner's extension list, or a test's
/// stand-in. A frame begun with `Core::frame_with` carries one;
/// `Ui::component` calls [`Fill::component`] at the position the host
/// placed it, and `Ui::finish` calls [`Fill::finish`] once the host's view
/// is done.
pub trait Fill {
    /// A frame starts in this window. Instance keys are local to its tree;
    /// a shared extension list must retain other windows' event routes.
    fn begin(&mut self, _window: WindowId) {}
    /// After the host's view, place every `ns/root` the host did not.
    fn finish(&mut self, ui: &mut Ui<'_>);
    /// After the final layout, forget instances this window no longer
    /// places. A bounded layout retry can still bring a placement back.
    fn presented(&mut self) {}
    /// Loads `ext` under `namespace`, mid-frame, and answers with the
    /// origin it got — what a guest that hosts guests of its own calls
    /// (`env.add_extension` in Lua). It joins the same list as everyone
    /// else, so `namespace` has to be free of the host's names too.
    ///
    /// The default refuses: a `Fill` that is not a list of extensions has
    /// nowhere to put one.
    fn add(&mut self, namespace: &str, ext: Box<dyn Extension>) -> Result<OriginId, String> {
        let _ = ext;
        Err(format!(
            "cannot load `{namespace}`: this frame was begun with something other than an \
             extension list to draw its components"
        ))
    }
    /// Fill the component instance placed as `full_name` at `key` now,
    /// with `props` as the host passed them and `children` building the
    /// host's own children where the fill asks (ADR 0060); answers
    /// whether anything provides the component. The default provides
    /// none.
    fn component(
        &mut self,
        full_name: &str,
        key: Key,
        props: &Value,
        children: &mut dyn Children,
        ui: &mut Ui<'_>,
    ) -> bool {
        let _ = (full_name, key, props, children, ui);
        false
    }
    /// An instance was placed this frame, filled or replayed: what lets
    /// [`Extensions::route`] find the host's message for an event prop
    /// after the frame. `slot` is the slot the placer's own nodes are in
    /// (`None` for the host's view). Answers whether the instance heard
    /// one of its own events since it was last filled or replaced the
    /// component at this key, both of which invalidate replay ([`FillAnswer::Heard`](crate::FillAnswer::Heard)).
    /// The default keeps nothing and heard nothing.
    fn placed(
        &mut self,
        full_name: &str,
        key: Key,
        props: &Value,
        placer: OriginId,
        slot: Option<Key>,
    ) -> bool {
        let _ = (full_name, key, props, placer, slot);
        false
    }
    /// Restore the input that requested this draw, including for a
    /// component drawn inline by its own provider via `Ui::component_by`.
    fn begin_fill(&mut self, _key: Key, _core: &mut crate::Core) {}

    /// The full names of the components contributed to the slot `slot`
    /// (ADR 0067), by `order` with ties in load order. The default has none.
    fn contributions(&self, slot: &str) -> Vec<String> {
        let _ = slot;
        Vec::new()
    }
    /// How many components a placement would ask for, without drawing them.
    fn slot_contributors(&self, slot: &str) -> usize {
        self.contributions(slot).len()
    }
    /// Replace a provider's contributions when the filler supports a registry.
    fn set_contributions(
        &mut self,
        namespace: &str,
        _contributions: Vec<Contribution>,
    ) -> Result<(), String> {
        Err(format!(
            "cannot update `{namespace}` without an extension list"
        ))
    }
    /// Load a new extension sharing an existing provider's interpreter.
    fn share_extension(
        &mut self,
        source: &str,
        _namespace: &str,
        _components: Vec<String>,
        _contributions: Vec<Contribution>,
    ) -> Result<OriginId, String> {
        Err(format!("cannot share `{source}` without an extension list"))
    }
}

/// A component table and its contributions validated together.
pub struct Exports {
    components: Vec<String>,
    contributions: Vec<Contribution>,
}

impl Exports {
    pub fn new(
        name: &str,
        components: Vec<String>,
        contributions: Vec<Contribution>,
    ) -> Result<Self, String> {
        Self::validate(name, &components, &contributions)?;
        Ok(Self {
            components,
            contributions,
        })
    }
    fn validate(
        name: &str,
        components: &[String],
        contributions: &[Contribution],
    ) -> Result<(), String> {
        if let Some(bad) = components
            .iter()
            .find(|s| s.is_empty() || s.contains(NAMESPACE_SEPARATOR))
        {
            return Err(format!(
                "extension `{}` lists component {bad:?}: a name is one word without `{}` — the \
                 host adds the namespace",
                name, NAMESPACE_SEPARATOR
            ));
        }
        validate_contributions(name, components, contributions)
    }
}

/// Publish validated exports to a mounted extension at the next frame.
#[derive(Clone, Default)]
pub struct Reload(std::rc::Rc<std::cell::Cell<Option<Exports>>>);

impl Reload {
    pub fn replace(&self, exports: Exports) {
        self.0.set(Some(exports));
    }
}

/// One loaded extension: its namespace, itself, and the answers of its
/// that are read while it is busy.
struct Entry {
    namespace: String,
    /// `None` for exactly as long as this extension is drawing: `fill_one`
    /// takes it out so the list is free to draw what the extension itself
    /// places, and puts it back after. One of its own components placed
    /// while it draws therefore takes a spare, or finds nobody, which is
    /// the cycle warning rather than a borrow panic.
    ext: Option<Box<dyn Extension>>,
    /// Second handles onto the extension (`Extension::reentry`), for a
    /// component of its own placed while it draws — inside a host's
    /// children of one of its instances. One deeper than the deepest
    /// nesting so far; each comes back after its fill.
    spares: Vec<Box<dyn Extension>>,
    /// The last successful registration, readable while `ext` is taken.
    name: String,
    components: Vec<String>,
    reload: Option<Reload>,
    /// The current list, initially from `Extension::contributions`.
    contributions: Vec<Contribution>,
    /// The generation its `root` was last placed in by someone: a root
    /// placed this frame is not placed again after the host's view.
    root_placed: u32,
}

#[derive(Default)]
struct RootSnapshot {
    /// A refresh can change placements without loading an extension.
    contributions_current: bool,
    extension_count: usize,
    revisions: Vec<(usize, Option<u64>)>,
}

/// The runner's extensions, each under the namespace the host gave it.
/// Origins are positions here: the host is `OriginId::HOST` and the
/// extension at index `i` is `OriginId(i + 1)`, which is what an event's
/// origin indexes back into.
#[derive(Default)]
pub struct Extensions {
    list: Vec<Entry>,
    roots: rustc_hash::FxHashMap<WindowId, RootSnapshot>,
    /// Each window's component instances from its last frame: where
    /// events go and the messages its host passed for them (ADR 0060).
    instances: rustc_hash::FxHashMap<(WindowId, Key), PlacedInstance>,
    window: WindowId,
    /// Bumped by every `finish`: unplaced instances of that window drop.
    generation: u32,
    /// Instances an event reached since they were last placed: their
    /// extension may have changed what it would draw, so the next
    /// placement asks it rather than replaying.
    heard: rustc_hash::FxHashMap<(WindowId, Key), crate::input::DeferredInput>,
}

/// What [`Extensions::route`] needs of a placed instance after the frame.
struct PlacedInstance {
    owner: crate::runtime::Placement,
    mounted_at: u32,
    provider: usize,
    name: Box<str>,
    /// The origin that placed it, and the instance the placer's own nodes
    /// are in (`None` for the host's view).
    placer: OriginId,
    slot: Option<Key>,
    /// The event props the host passed, as (field, message), in prop
    /// order: `onSelect` and Lua's `on_select` are both `select`, so an
    /// extension emits one name whichever binding placed it.
    events: Vec<(String, Value)>,
    generation: u32,
}

impl PlacedInstance {
    fn mount(&self) -> crate::runtime::Placement {
        self.owner.mounted(self.mounted_at)
    }

    /// Whether `props`' event props are exactly these, without building
    /// a list to compare: a frame that passes the same ones allocates
    /// nothing.
    fn same_events(&self, props: &Value) -> bool {
        let Value::Map(entries) = props else {
            return self.events.is_empty();
        };
        let mut mine = self.events.iter();
        for (k, v) in entries
            .iter()
            .filter(|(k, v)| is_event_prop(k) && *v != Value::Null)
        {
            match mine.next() {
                Some((field, mv)) if prop_is_field(k, field) && mv == v => {}
                _ => return false,
            }
        }
        mine.next().is_none()
    }

    fn events_of(props: &Value) -> Vec<(String, Value)> {
        match props {
            Value::Map(entries) => entries
                .iter()
                // A null message is none declared: a binding that spells an
                // unset prop as null leaves the event undeclared.
                .filter(|(k, v)| is_event_prop(k) && *v != Value::Null)
                .map(|(k, v)| (event_field(k), v.clone()))
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Registration and replacement use the same component vocabulary, even
/// while the provider itself is out of the list drawing a component.
fn validate_contributions(
    provider: &str,
    components: &[String],
    contributions: &[Contribution],
) -> Result<(), String> {
    let any = components.iter().any(|c| c == ANY_COMPONENT);
    // Order changes placement, but is not part of the instance key.
    let mut seen = rustc_hash::FxHashSet::default();
    for c in contributions {
        if !seen.insert((&c.slot, &c.component)) {
            return Err(format!(
                "extension `{provider}` contributes `{}` to slot `{}` twice",
                c.component, c.slot
            ));
        }
        if c.slot.is_empty() {
            return Err(format!(
                "extension `{provider}` contributes `{}` to a slot with no name",
                c.component
            ));
        }
        if c.component.is_empty()
            || c.component.contains(NAMESPACE_SEPARATOR)
            || !(any || c.component == ROOT_COMPONENT || components.contains(&c.component))
        {
            return Err(format!(
                "extension `{provider}` contributes `{}` to slot `{}`, a component it does not provide: list it in its components",
                c.component, c.slot
            ));
        }
    }
    Ok(())
}

impl Extensions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `ext` under its own name as the namespace — `import fs` binds
    /// `fs`. `push_as` with an empty namespace, which means the same.
    pub fn push(&mut self, ext: Box<dyn Extension>) -> Result<(), String> {
        self.push_as(String::new(), ext)
    }

    /// Adds `ext` under `namespace` — `import fs as left`. An empty
    /// namespace means the extension's own name: the rule is here, once,
    /// so that a host taking the namespace from outside the program (a C
    /// argument, a Node option, a Lua call) passes it through rather than
    /// substituting `name()` first — three of them did, and a fourth did
    /// not. Fails when that name is empty too, when the namespace is
    /// already taken (two extensions cannot share one, since full names
    /// would collide), or when a component the extension lists contains
    /// the separator (a name is the extension's own word; the host adds
    /// the namespace).
    pub fn push_as(
        &mut self,
        namespace: impl Into<String>,
        ext: Box<dyn Extension>,
    ) -> Result<(), String> {
        self.insert(namespace.into(), ext).map(|_| ())
    }

    /// Attach a provider whose exports can be replaced between builds.
    pub fn push_reloadable_as(
        &mut self,
        namespace: &str,
        ext: Box<dyn Extension>,
    ) -> Result<Reload, String> {
        let id = self.insert(namespace.to_owned(), ext)?;
        let reload = Reload::default();
        self.list[id.0 as usize - 1].reload = Some(reload.clone());
        Ok(reload)
    }

    fn validate_registration(
        &self,
        namespace: &str,
        name: &str,
        components: &[String],
        contributions: &[Contribution],
    ) -> Result<(), String> {
        if namespace.is_empty() {
            return Err(
                "extension needs a namespace: it names itself nothing and none was given"
                    .to_owned(),
            );
        }
        if let Some(taken) = self.list.iter().find(|e| e.namespace == namespace) {
            return Err(format!(
                "namespace `{namespace}` is already `{}`'s; give `{}` another with `push_as`",
                taken.name, name
            ));
        }
        Exports::validate(name, components, contributions)
    }

    /// `push_as` answering with the origin the extension got, which is
    /// what [`Fill::add`] hands back to a guest that loaded one.
    fn insert(&mut self, namespace: String, ext: Box<dyn Extension>) -> Result<OriginId, String> {
        let namespace = if namespace.is_empty() {
            ext.name().to_owned()
        } else {
            namespace
        };
        self.validate_registration(
            &namespace,
            ext.name(),
            ext.components(),
            ext.contributions(),
        )?;
        let origin = OriginId(self.list.len() as u16 + 1);
        let mut ext = ext;
        // A root-only script can gain local components on a watch reload.
        // Its normal handle is busy when it replaces a child during a fill.
        let spares = ext.reentry().into_iter().collect();
        self.list.push(Entry {
            namespace,
            name: ext.name().to_owned(),
            components: ext.components().to_vec(),
            reload: None,
            contributions: ext.contributions().to_vec(),
            ext: Some(ext),
            spares,
            root_placed: self.generation.wrapping_sub(1),
        });
        Ok(origin)
    }

    /// Register another extension over `source`'s interpreter. The new
    /// namespace has its own origin, components and contributions. List
    /// components the source provides, or any names for a wildcard source.
    pub fn share_extension(
        &mut self,
        source: &str,
        namespace: &str,
        components: Vec<String>,
        contributions: Vec<Contribution>,
    ) -> Result<OriginId, String> {
        let entry = self
            .list
            .iter()
            .find(|e| e.namespace == source)
            .ok_or_else(|| format!("unknown extension `{source}`"))?;
        // Sharing can change event routing in the source interpreter.
        // Reject invalid requests before asking it to make the handle.
        self.validate_registration(namespace, &entry.name, &components, &contributions)?;
        let any = entry.components.iter().any(|name| name == ANY_COMPONENT);
        for (i, component) in components.iter().enumerate() {
            if components[..i].contains(component) {
                return Err(format!(
                    "component `{component}` listed twice for `{namespace}`"
                ));
            }
            if !any && component != ROOT_COMPONENT && !entry.components.contains(component) {
                return Err(format!(
                    "extension `{source}` does not provide component `{component}`"
                ));
            }
        }
        let ext = entry
            .ext
            .as_ref()
            .or_else(|| entry.spares.last())
            .ok_or_else(|| format!("cannot share `{source}` while it is drawing"))?;
        let shared = ext
            .share(components, contributions)
            .ok_or_else(|| format!("extension `{source}` does not support sharing"))?;
        self.insert(namespace.to_owned(), shared)
    }

    /// Count the components contributed to `slot`, without sorting, placing
    /// or allocating their full names. A provider can contribute several.
    pub fn slot_contributors(&self, slot: &str) -> usize {
        self.list
            .iter()
            .flat_map(|e| &e.contributions)
            .filter(|c| c.slot == slot)
            .count()
    }

    /// Replace all of `namespace`'s slot contributions. Invalid lists leave
    /// the current list intact. Subsequent slot placements see the new list.
    /// Surviving components keep their instance keys across reordering. Each
    /// window unmounts removed instances when it finishes its next build.
    pub fn set_contributions(
        &mut self,
        namespace: &str,
        contributions: Vec<Contribution>,
    ) -> Result<(), String> {
        let entry = self
            .list
            .iter_mut()
            .find(|e| e.namespace == namespace)
            .ok_or_else(|| format!("unknown extension `{namespace}`"))?;
        if entry.contributions != contributions {
            validate_contributions(namespace, &entry.components, &contributions)?;
            entry.contributions = contributions;
            for snapshot in self.roots.values_mut() {
                snapshot.contributions_current = false;
            }
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The extension an event's origin names, if any. `None` while that
    /// extension is drawing — nothing routes events mid-frame — and for
    /// an origin no extension has.
    pub fn by_origin(&mut self, origin: OriginId) -> Option<&mut (dyn Extension + 'static)> {
        let i = (origin.0 as usize).checked_sub(1)?;
        self.list.get_mut(i)?.ext.as_deref_mut()
    }

    /// The namespace the host gave the extension at `origin`.
    pub fn namespace_of(&self, origin: OriginId) -> Option<&str> {
        let i = (origin.0 as usize).checked_sub(1)?;
        self.list.get(i).map(|e| e.namespace.as_str())
    }

    /// Every (namespace, extension), in origin order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &dyn Extension)> {
        self.list
            .iter()
            .filter_map(|e| Some((e.namespace.as_str(), &**e.ext.as_ref()?)))
    }

    /// Delivers `events` to the extensions they came from and hands
    /// `to_host` everything addressed to the host: the host's own events,
    /// and the component events of every instance the host placed.
    ///
    /// An instance a *guest* placed raises its events to that guest
    /// instead, as one more event, and whatever the guest emits in turn
    /// travels the same way, up to [`MAX_EMIT_HOPS`] levels. An answer that
    /// is not an [`emit`] is dropped (ADR 0067). This is the loop every
    /// host routes with; one that grew its own would disagree with the
    /// others about who hears a nested plugin.
    pub fn route(
        &mut self,
        events: impl IntoIterator<Item = UiEvent>,
        mut to_host: impl FnMut(UiEvent),
    ) {
        // Nobody to deliver to: every event is the host's, and the walk
        // below would only queue them up to say so. This is every host
        // that loaded nothing, so it is the common case.
        if self.list.is_empty() {
            events
                .into_iter()
                .filter(UiEvent::deliverable)
                .for_each(to_host);
            return;
        }
        let mut queue: std::collections::VecDeque<(OriginId, usize, UiEvent)> = events
            .into_iter()
            .filter(UiEvent::deliverable)
            .map(|ev| (ev.origin, 0, ev))
            .collect();
        while let Some((to, depth, ev)) = queue.pop_front() {
            if to == OriginId::HOST {
                to_host(ev);
                continue;
            }
            let Some(ext) = self.by_origin(to) else {
                // An origin nothing answers to: the host asked for the
                // frame that made it, so it still hears about it.
                to_host(ev);
                continue;
            };
            let replies = ext.on_event(&ev);
            if let Some(inst) = ev.instance
                && self.instances.contains_key(&(ev.window, inst))
            {
                self.heard
                    .entry((ev.window, inst))
                    .or_default()
                    .include(&ev);
            }
            for payload in replies {
                // A component's event (ADR 0060): the host's own message
                // for the prop, on the instance the event came from, to
                // whoever placed it.
                if let Some((prop, fields)) = emit_of(&payload)
                    && let Some(inst) = ev.instance
                    && let Some(rec) = self.instances.get(&(ev.window, inst))
                {
                    let Some((field, message)) = rec
                        .events
                        .iter()
                        .find(|(field, _)| prop_is_field(prop, field))
                    else {
                        continue;
                    };
                    let mut out =
                        UiEvent::component(rec.placer, inst, message, field, fields.clone());
                    out.window = ev.window;
                    out.instance = rec.slot;
                    out.input_frame = ev.input_frame;
                    out.input_scope = ev.outer_input_scope();
                    out.key_repeat = ev.key_repeat;
                    // Who raised it: what tells a slot's contributors
                    // apart, since each raises the host's one message.
                    out.from = self.namespace_of(ev.origin).map(str::to_owned);
                    if rec.placer == OriginId::HOST || depth + 1 >= MAX_EMIT_HOPS {
                        to_host(out);
                    } else {
                        queue.push_back((rec.placer, depth + 1, out));
                    }
                }
            }
        }
    }

    /// Conservative check for callers without a window ID.
    pub fn roots_unchanged(&self) -> bool {
        self.heard.is_empty() && self.roots.keys().all(|&w| self.roots_unchanged_for(w))
    }

    /// Only the roots drawn into this window's retained tree can validate it.
    pub fn roots_unchanged_for(&self, window: WindowId) -> bool {
        if self.heard.keys().any(|(w, _)| *w == window) {
            return false;
        }
        self.roots.get(&window).is_some_and(|snapshot| {
            snapshot.contributions_current
                && snapshot.extension_count == self.list.len()
                && snapshot.revisions.iter().all(|&(i, rev)| {
                    rev.is_some() && self.list[i].ext.as_ref().and_then(|x| x.root_state()) == rev
                })
        })
    }

    /// Retire the routing records of a window that has closed. Other
    /// windows keep their instances and pending component invalidations.
    pub fn forget_window(&mut self, window: WindowId) {
        self.roots.remove(&window);
        self.retire_instances(window, None);
        for entry in &mut self.list {
            if let Some(ext) = entry.ext.as_mut() {
                ext.unmount(window, None);
            }
        }
        self.heard.retain(|(w, _), _| *w != window);
    }

    fn retire_instances(&mut self, window: WindowId, keep: Option<u32>) {
        self.instances.retain(|&(w, key), r| {
            if w != window || keep == Some(r.generation) {
                return true;
            }
            if let Some(ext) = self.list[r.provider].ext.as_mut() {
                ext.unmount(w, Some(key));
            }
            false
        });
    }

    /// Draws `name` of the extension at `i` as its origin, at the cursor.
    ///
    /// The extension comes *out* of the list for the duration, so the
    /// list itself stays free to draw what this extension places while it
    /// draws — and so one of its own components placed meanwhile takes a
    /// spare handle, or is the cycle.
    fn fill_one(
        &mut self,
        i: usize,
        name: &str,
        key: Key,
        params: &Value,
        children: &mut dyn Children,
        ui: &mut Ui<'_>,
    ) {
        let ns = self.list[i].namespace.clone();
        let ext_name = self.list[i].name.clone();
        // Busy drawing: a component of its own placed inside one of its
        // instances' host children is drawn by a spare handle.
        let (mut ext, spare) = match self.list[i].ext.take() {
            Some(ext) => (ext, false),
            None => match self.list[i].spares.pop() {
                Some(mut s) => {
                    if self.list[i].spares.is_empty()
                        && let Some(deeper) = s.reentry()
                    {
                        self.list[i].spares.push(deeper);
                    }
                    (s, true)
                }
                None => {
                    let full = full_name(&ns, name);
                    ui.core()
                        .warn(crate::diag::recursive_component(&ext_name, &full, key));
                    return;
                }
            },
        };
        let in_slot = ui.core().take_placing_slot();
        let slot = Instance {
            name,
            namespace: &ns,
            params,
            key,
            slot: in_slot.as_deref(),
        };
        let origin = OriginId(i as u16 + 1);
        let body = |ui: &mut Ui<'_>| {
            let drawn = if name == ROOT_COMPONENT {
                ext.view(&slot, ui)
            } else {
                ext.component(&slot, ui)
            };
            if let Err(err) = drawn {
                ui.core().taint_kept("its view failed");
                ui.core().warn(crate::diag::extension_view_error(
                    &ext_name,
                    &slot.full_name(),
                    slot.key,
                    &err,
                ));
                ui.text(
                    &format!("[{ext_name}] {err}"),
                    crate::spec::TextStyle::new(13.0)
                        .color(crate::color::Color::rgb8(0xe8, 0x5d, 0x5d)),
                );
            }
        };
        ui.fill_instance(origin, &slot, self, children, body);
        if name == ROOT_COMPONENT {
            self.roots
                .entry(self.window)
                .or_default()
                .revisions
                .push((i, ext.root_state()));
        }
        if spare {
            self.list[i].spares.push(ext);
        } else {
            self.list[i].ext = Some(ext);
        }
    }
}

impl TryFrom<Vec<Box<dyn Extension>>> for Extensions {
    type Error = String;

    /// Each under its own name; fails as `push` does — two extensions of
    /// one name need `push_as`.
    fn try_from(exts: Vec<Box<dyn Extension>>) -> Result<Self, String> {
        let mut out = Self::new();
        for ext in exts {
            out.push(ext)?;
        }
        Ok(out)
    }
}

/// The runner's loop, as a `Fill`. A placed name is split at its last
/// `/` into the namespace and the extension's own component name; the
/// extension under that namespace draws it if it provides the name (`root`
/// always). A view that errors leaves its message in the tree (red, where
/// the instance would have been) and raises `extension-view-error`.
impl Fill for Extensions {
    fn begin(&mut self, window: WindowId) {
        self.window = window;
        for entry in &mut self.list {
            if let Some(exports) = entry.reload.as_ref().and_then(|r| r.0.take()) {
                entry.components = exports.components;
                entry.contributions = exports.contributions;
                for snapshot in self.roots.values_mut() {
                    snapshot.contributions_current = false;
                }
            }
        }
        let snapshot = self.roots.entry(window).or_default();
        snapshot.revisions.clear();
        // A plugin loaded mid-frame may contribute to a slot the host
        // already checked or drew. Keep the count before that insertion.
        snapshot.extension_count = self.list.len();
        snapshot.contributions_current = true;
    }

    fn finish(&mut self, ui: &mut Ui<'_>) {
        // The instances this frame placed are the ones whose events can
        // still arrive; the rest are gone (ADR 0060).
        let generation = self.generation;
        // `heard` is pruned at the end, not here: the roots drawn below
        // place their instances after this point, and an instance a root
        // places (every instance of a runner app, whose view is its
        // extension's root) heard its event before this frame's placement
        // recorded it again. Pruned here, the event was forgotten and the
        // instance replayed what it showed before it: a select's menu
        // that a press outside never closed.
        // By index rather than over a snapshot: a root drawn here may load
        // an extension of its own, which joins the end of the list, and
        // the frame it arrived on is the frame it should draw on.
        let mut i = 0;
        while i < self.list.len() {
            // An extension providing nothing but its `root`, which the host
            // did not place: drawn after the host's view, in list order —
            // the fill every extension got before components existed.
            if self.list[i].components.is_empty() && self.list[i].root_placed != generation {
                let full = full_name(&self.list[i].namespace, ROOT_COMPONENT);
                if let Some(key) = ui.core().root_fill_key(&full) {
                    self.placed(&full, key, &NULL_PARAMS, OriginId::HOST, None);
                    self.fill_one(
                        i,
                        ROOT_COMPONENT,
                        key,
                        &NULL_PARAMS,
                        &mut |_: &str, _: &mut Ui<'_>| {},
                        ui,
                    );
                }
            }
            i += 1;
        }
        // A child can remove itself through an emit. Its closing
        // gesture still matters when focus returns to a surviving node.
        for (&(window, key), input) in &self.heard {
            if window == self.window
                && let Some(record) = self.instances.get(&(window, key))
                && record.generation != generation
            {
                ui.core().remember_removed_input(record.mount(), input);
            }
        }
        self.generation = generation.wrapping_add(1);
    }

    fn presented(&mut self) {
        self.retire_instances(self.window, Some(self.generation.wrapping_sub(1)));
        // Both evaluations of a bounded build have the same cause.
        // Other windows have yet to draw their own responses.
        self.heard.retain(|(w, _), _| *w != self.window);
    }

    fn add(&mut self, namespace: &str, ext: Box<dyn Extension>) -> Result<OriginId, String> {
        self.insert(namespace.to_owned(), ext)
    }

    fn component(
        &mut self,
        full_name: &str,
        key: Key,
        props: &Value,
        children: &mut dyn Children,
        ui: &mut Ui<'_>,
    ) -> bool {
        let (ns, name) = split_name(full_name);
        let Some(i) = self.list.iter().position(|e| e.namespace == ns) else {
            return false;
        };
        let comps = &self.list[i].components;
        let root = name == ROOT_COMPONENT;
        if !root && !comps.iter().any(|c| c == name || c == ANY_COMPONENT) {
            return false;
        }
        if root {
            self.list[i].root_placed = self.generation;
        }
        self.fill_one(i, name, key, props, children, ui);
        true
    }

    fn placed(
        &mut self,
        full_name: &str,
        key: Key,
        props: &Value,
        placer: OriginId,
        slot: Option<Key>,
    ) -> bool {
        let generation = self.generation;
        let address = (self.window, key);
        let heard = !self.heard.is_empty() && self.heard.contains_key(&address);
        let (ns, name) = split_name(full_name);
        let parent = slot
            .and_then(|k| self.instances.get(&(self.window, k)))
            .map(PlacedInstance::mount);
        let owner = crate::runtime::Placement::new(key, ns, name, parent);
        let mut replaced = false;
        if let Some(rec) = self.instances.get_mut(&address) {
            if rec.owner == owner && rec.name.as_ref() == full_name {
                if !rec.same_events(props) {
                    rec.events = PlacedInstance::events_of(props);
                }
                rec.placer = placer;
                rec.slot = slot;
                rec.generation = generation;
                return heard;
            }
            // A key identifies a position. A different component at that
            // position must start fresh, even with exactly the same props.
            // A component may replace its own child while the main
            // handle is drawing. Its spare shares the same owner state.
            let provider = &mut self.list[rec.provider];
            if let Some(ext) = provider.ext.as_mut().or_else(|| provider.spares.last_mut()) {
                ext.unmount(self.window, Some(key));
            }
            self.instances.remove(&address);
            self.heard.remove(&address);
            replaced = true;
        }
        if let Some(provider) = self.list.iter().position(|e| e.namespace == ns) {
            self.instances.insert(
                address,
                PlacedInstance {
                    owner,
                    mounted_at: generation,
                    provider,
                    name: full_name.into(),
                    placer,
                    slot,
                    events: PlacedInstance::events_of(props),
                    generation,
                },
            );
        }
        heard || replaced
    }

    fn begin_fill(&mut self, key: Key, core: &mut crate::Core) {
        if let Some(record) = self.instances.get(&(self.window, key)) {
            core.bind_mount(record.mount());
        }
        if let Some(input) = self.heard.get(&(self.window, key)) {
            core.set_fill_input(input.clone());
        }
    }

    fn slot_contributors(&self, slot: &str) -> usize {
        Extensions::slot_contributors(self, slot)
    }
    fn set_contributions(
        &mut self,
        namespace: &str,
        contributions: Vec<Contribution>,
    ) -> Result<(), String> {
        Extensions::set_contributions(self, namespace, contributions)
    }
    fn share_extension(
        &mut self,
        source: &str,
        namespace: &str,
        components: Vec<String>,
        contributions: Vec<Contribution>,
    ) -> Result<OriginId, String> {
        Extensions::share_extension(self, source, namespace, components, contributions)
    }

    fn contributions(&self, slot: &str) -> Vec<String> {
        let mut found: Vec<(i32, String)> = self
            .list
            .iter()
            .flat_map(|e| {
                e.contributions
                    .iter()
                    .filter(|c| c.slot == slot)
                    .map(|c| (c.order, full_name(&e.namespace, &c.component)))
            })
            .collect();
        // Stable: equal orders keep load order.
        found.sort_by_key(|(order, _)| *order);
        found.into_iter().map(|(_, name)| name).collect()
    }
}

impl<F: Fill + ?Sized> Fill for &mut F {
    fn begin(&mut self, window: WindowId) {
        F::begin(&mut **self, window);
    }
    fn finish(&mut self, ui: &mut Ui<'_>) {
        F::finish(&mut **self, ui);
    }
    fn presented(&mut self) {
        F::presented(&mut **self);
    }
    fn add(&mut self, namespace: &str, ext: Box<dyn Extension>) -> Result<OriginId, String> {
        F::add(&mut **self, namespace, ext)
    }
    fn component(
        &mut self,
        full_name: &str,
        key: Key,
        props: &Value,
        children: &mut dyn Children,
        ui: &mut Ui<'_>,
    ) -> bool {
        F::component(&mut **self, full_name, key, props, children, ui)
    }
    fn placed(
        &mut self,
        full_name: &str,
        key: Key,
        props: &Value,
        placer: OriginId,
        slot: Option<Key>,
    ) -> bool {
        F::placed(&mut **self, full_name, key, props, placer, slot)
    }
    fn begin_fill(&mut self, key: Key, core: &mut crate::Core) {
        F::begin_fill(&mut **self, key, core);
    }
    fn contributions(&self, slot: &str) -> Vec<String> {
        F::contributions(&**self, slot)
    }
    fn slot_contributors(&self, slot: &str) -> usize {
        F::slot_contributors(&**self, slot)
    }
    fn set_contributions(
        &mut self,
        namespace: &str,
        contributions: Vec<Contribution>,
    ) -> Result<(), String> {
        F::set_contributions(&mut **self, namespace, contributions)
    }
    fn share_extension(
        &mut self,
        source: &str,
        namespace: &str,
        components: Vec<String>,
        contributions: Vec<Contribution>,
    ) -> Result<OriginId, String> {
        F::share_extension(&mut **self, source, namespace, components, contributions)
    }
}

impl<F: Fill + ?Sized> Fill for Box<F> {
    fn begin(&mut self, window: WindowId) {
        F::begin(&mut **self, window);
    }
    fn finish(&mut self, ui: &mut Ui<'_>) {
        F::finish(&mut **self, ui);
    }
    fn presented(&mut self) {
        F::presented(&mut **self);
    }
    fn add(&mut self, namespace: &str, ext: Box<dyn Extension>) -> Result<OriginId, String> {
        F::add(&mut **self, namespace, ext)
    }
    fn component(
        &mut self,
        full_name: &str,
        key: Key,
        props: &Value,
        children: &mut dyn Children,
        ui: &mut Ui<'_>,
    ) -> bool {
        F::component(&mut **self, full_name, key, props, children, ui)
    }
    fn placed(
        &mut self,
        full_name: &str,
        key: Key,
        props: &Value,
        placer: OriginId,
        slot: Option<Key>,
    ) -> bool {
        F::placed(&mut **self, full_name, key, props, placer, slot)
    }
    fn begin_fill(&mut self, key: Key, core: &mut crate::Core) {
        F::begin_fill(&mut **self, key, core);
    }
    fn contributions(&self, slot: &str) -> Vec<String> {
        F::contributions(&**self, slot)
    }
    fn slot_contributors(&self, slot: &str) -> usize {
        F::slot_contributors(&**self, slot)
    }
    fn set_contributions(
        &mut self,
        namespace: &str,
        contributions: Vec<Contribution>,
    ) -> Result<(), String> {
        F::set_contributions(&mut **self, namespace, contributions)
    }
    fn share_extension(
        &mut self,
        source: &str,
        namespace: &str,
        components: Vec<String>,
        contributions: Vec<Contribution>,
    ) -> Result<OriginId, String> {
        F::share_extension(&mut **self, source, namespace, components, contributions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_props_and_their_fields_in_both_spellings() {
        assert!(is_event_prop("onSelect"));
        assert!(is_event_prop("on_select"));
        assert!(!is_event_prop("one"));
        assert!(!is_event_prop("on"));
        assert_eq!(event_field("onSelect"), "select");
        assert_eq!(event_field("on_select"), "select");
        assert_eq!(event_field("onRowClick"), "rowClick");
        assert!(prop_is_field("onSelect", "select"));
        assert!(prop_is_field("on_select", "select"));
        assert!(!prop_is_field("onSelected", "select"));
        assert!(!prop_is_field("onSelect", "selected"));
    }

    #[test]
    fn an_emit_reply_reads_back() {
        let r = emit("onSave", Value::Int(3));
        assert_eq!(emit_of(&r), Some(("onSave", &Value::Int(3))));
        assert_eq!(emit_of(&Value::map([("save", Value::Bool(true))])), None);
    }
}
