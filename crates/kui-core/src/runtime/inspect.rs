//! The frame as a list a tool can read back: every node the last finished
//! frame laid out, with what it is, where layout put it, and the handful
//! of declarations that explain the rest. What a devtools tree view and
//! node inspector are built from.
//!
//! Off unless asked: a view runs every frame and the copy is O(nodes),
//! so a shipped app pays nothing. `Core::set_inspect(true)` turns the
//! snapshot on, and it is taken at the end of every finished frame from
//! then on — the tree itself is rebuilt from scratch next frame, so this
//! is the only reading of a frame that outlives it.

use super::*;
use crate::access::Role;
use crate::geom::{Edges, Rect};
use crate::spec::{Align, Dir, Sizing};
use crate::tree::{NIL, NodeContent, OriginId};

/// What kind of node a snapshot row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Box,
    Text,
    Edit,
    Image,
    Line,
    Cells,
    Fragment,
    Polygon,
    Path,
    Canvas,
}

impl NodeKind {
    pub fn name(self) -> &'static str {
        match self {
            NodeKind::Box => "box",
            NodeKind::Text => "text",
            NodeKind::Edit => "edit",
            NodeKind::Image => "image",
            NodeKind::Line => "line",
            NodeKind::Cells => "cells",
            NodeKind::Fragment => "fragment",
            NodeKind::Polygon => "polygon",
            NodeKind::Canvas => "canvas",
            NodeKind::Path => "path",
        }
    }
}

/// One node of the last finished frame.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeInfo {
    pub key: Key,
    pub parent: Option<Key>,
    /// Nesting depth; the root is 0.
    pub depth: u16,
    pub kind: NodeKind,
    /// The label it was opened under, when it was opened by one.
    pub label: Option<String>,
    /// Where layout put it, logical px — the host's viewport through
    /// [`Core::nodes`], the window's in the snapshot the panel reads.
    pub rect: Rect,
    pub dir: Dir,
    pub width: Sizing,
    pub height: Sizing,
    pub bg: Color,
    pub float: bool,
    /// The role the access tree reads for it — declared, or derived from
    /// what it is and does (a box with a click is a button). Plain
    /// structure has none.
    pub role: Option<Role>,
    /// A text node's content, cut to a line's worth.
    pub text: Option<String>,
    /// The declarations that make it interactive or special, by name:
    /// `click`, `drag`, `key`, `hover`, `hoverable`, `context-menu`,
    /// `modal`, `selectable`, `focusable`, `disabled`, `scroll`, `clip`,
    /// `transition`, and ADR 0069's `rules` (a `when` list), `lazy` and
    /// `hidden`.
    pub flags: Vec<&'static str>,
    /// The paint layer it is in: 0 in flow, else the rank of
    /// its float layer from the bottom, 1 being the first layer over the
    /// flow. What decides which of two nodes under one point is on top.
    pub layer: u16,
    /// Who declared it: the host, an extension, or the devtools.
    pub origin: OriginId,
    /// How many children it has.
    pub children: u32,
    /// The rest of the layout spec, for the inspector.
    pub padding: Edges,
    pub gap: f32,
    pub main_align: Align,
    pub cross_align: Align,
    pub wrap: bool,
    /// Whether it is a table (`LayoutSpec::table`): a column whose rows'
    /// cells line up.
    pub table: bool,
    /// The size floors and ceilings, as layout left them: a floor is the
    /// declared px, or the number a `fit` floor resolved to in the fit
    /// pass (the pass writes it back into the spec, so a declared `"fit"`
    /// reads as its measurement here, not as the word); `None` only for a
    /// fit floor the pass never measured. A ceiling is `None` when
    /// unbounded.
    pub min_w: Option<f32>,
    pub min_h: Option<f32>,
    pub max_w: Option<f32>,
    pub max_h: Option<f32>,
    /// The rest of the paint spec.
    pub radius: [f32; 4],
    pub border_w: f32,
    pub border_color: Color,
    pub opacity: f32,
    /// Its `backdrop_blur` radius in logical px, 0 for none (backlog
    /// F129).
    pub backdrop_blur: f32,
    /// Its turn in turns and its scale (ADR 0043): `0.0` and `1.0` for a
    /// node that declares none — what it is drawn through this frame,
    /// eased.
    pub rotate: f32,
    pub scale: f32,
    /// Its stretch across and down (`scaleX` / `scaleY`, ADR 0043's
    /// 2026-10-28 amendment): `1.0` each for a node that declares none.
    pub scale_x: f32,
    pub scale_y: f32,
    /// A scroller's offset, `None` for a node that does not scroll.
    pub scroll: Option<Vec2>,
    /// Every handler it declared, with the payload it would post:
    /// `click`, `drag`, `key` (the sink's tag), `hover`, `context-menu`,
    /// `force-click`, `layout`, `modal`.
    pub events: Vec<(&'static str, Value)>,
    /// The rest of its spec as rows — interaction, access, motion, and
    /// the layout and paint the fields above leave out — each marked set
    /// or left at its default: the devtools inspector's, for the node it
    /// has selected, and empty for every other node, so the snapshot
    /// costs no more for it. Not in [`Self::to_value`].
    pub detail: Vec<SpecRow>,
}

/// One row of a node's spec for the inspector ([`NodeInfo::detail`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SpecRow {
    /// `interaction`, `access`, `motion`, `layout`, `paint`, `text`.
    pub group: &'static str,
    pub name: &'static str,
    pub value: String,
    /// Declared: not the default a spec starts with.
    pub set: bool,
}

fn hex(c: crate::color::Color) -> String {
    if c.a == 0.0 {
        "none".into()
    } else {
        format!("#{:08x}", c.to_hex())
    }
}

/// The rows of `spec` the snapshot's own fields leave out; `text_color`
/// and `text_len` for a text node.
fn spec_rows(
    spec: &crate::spec::NodeSpec,
    text: Option<(crate::color::Color, usize)>,
) -> Vec<SpecRow> {
    let mut v: Vec<SpecRow> = Vec::new();
    let mut row = |group, name, value: String, set: bool| {
        v.push(SpecRow {
            group,
            name,
            value,
            set,
        });
    };
    let yes = |b: bool| if b { "yes" } else { "no" }.to_string();
    let opt_c = |c: Option<crate::color::Color>| c.map_or("—".to_string(), hex);
    let lower = |d: String| d.to_lowercase();
    let it = spec.interact();
    row(
        "interaction",
        "hover bg",
        opt_c(it.hover_bg),
        it.hover_bg.is_some(),
    );
    row(
        "interaction",
        "pressed bg",
        opt_c(it.pressed_bg),
        it.pressed_bg.is_some(),
    );
    row(
        "interaction",
        "focus bg",
        opt_c(it.focus_bg),
        it.focus_bg.is_some(),
    );
    row(
        "interaction",
        "drop bg",
        opt_c(it.drop_bg),
        it.drop_bg.is_some(),
    );
    row(
        "interaction",
        "cursor",
        spec.cursor.map_or("—".into(), |c| lower(format!("{c:?}"))),
        spec.cursor.is_some(),
    );
    row(
        "interaction",
        "hoverable",
        yes(spec.hoverable),
        spec.hoverable,
    );
    row(
        "interaction",
        "focusable",
        yes(spec.focusable),
        spec.focusable,
    );
    row(
        "interaction",
        "initial focus",
        yes(spec.initial_focus),
        spec.initial_focus,
    );
    row("interaction", "disabled", yes(spec.disabled), spec.disabled);
    row(
        "interaction",
        "selectable",
        yes(it.selectable),
        it.selectable,
    );
    row(
        "interaction",
        "focus region",
        yes(it.focus_region),
        it.focus_region,
    );
    row(
        "interaction",
        "reveal on hover",
        yes(it.reveal_on_hover),
        it.reveal_on_hover,
    );
    row(
        "interaction",
        "hover group",
        it.hover_group.map_or("—".into(), |g| format!("{g:016x}")),
        it.hover_group.is_some(),
    );
    row(
        "interaction",
        "sounds",
        format!(
            "{}{}",
            it.click_sound
                .map_or(String::new(), |s| format!("click {s:?} ")),
            it.hover_sound
                .map_or(String::new(), |s| format!("hover {s:?}"))
        ),
        it.click_sound.is_some() || it.hover_sound.is_some(),
    );
    row(
        "interaction",
        "window",
        spec.window.map_or("—".into(), |w| lower(format!("{w:?}"))),
        spec.window.is_some(),
    );
    let a = spec.access();
    row(
        "access",
        "role (declared)",
        a.role.map_or("—".into(), |r| r.name().to_string()),
        a.role.is_some(),
    );
    row(
        "access",
        "label",
        a.label.as_deref().unwrap_or("—").to_string(),
        a.label.is_some(),
    );
    row(
        "access",
        "description",
        a.description.as_deref().unwrap_or("—").to_string(),
        a.description.is_some(),
    );
    let checked = a.declared_checked();
    row(
        "access",
        "checked",
        checked.map_or("—".into(), yes),
        checked.is_some(),
    );
    row("access", "mixed", yes(a.mixed), a.mixed);
    row("access", "selected", yes(a.selected), a.selected);
    row(
        "access",
        "multiselectable",
        yes(a.multiselectable),
        a.multiselectable,
    );
    row(
        "access",
        "expanded",
        a.expanded.map_or("—".into(), yes),
        a.expanded.is_some(),
    );
    let num = |v: Option<f32>| v.map_or("—".to_string(), |v| format!("{v}"));
    row(
        "access",
        "value",
        format!(
            "{} in {}..{} step {}",
            num(a.value_now),
            num(a.value_min),
            num(a.value_max),
            num(a.value_step)
        ),
        a.value_now.is_some() || a.value_min.is_some() || a.value_max.is_some(),
    );
    row(
        "access",
        "value text",
        a.value_text.as_deref().unwrap_or("—").to_string(),
        a.value_text.is_some(),
    );
    row("access", "tooltip", yes(a.tooltip), a.tooltip);
    row(
        "access",
        "live",
        lower(format!("{:?}", a.live)),
        a.live != crate::access::Live::default(),
    );
    row(
        "motion",
        "transition",
        spec.transition.map_or("—".into(), |t| format!("{t:?}")),
        spec.transition.is_some(),
    );
    row("motion", "slide", yes(spec.slide), spec.slide);
    row("motion", "animate", yes(spec.animate), spec.animate);
    let anim = spec.anim();
    row(
        "motion",
        "keyframes",
        anim.keyframes.len().to_string(),
        !anim.keyframes.is_empty(),
    );
    row(
        "motion",
        "enter",
        yes(anim.enter.is_some()),
        anim.enter.is_some(),
    );
    row(
        "motion",
        "exit",
        yes(anim.exit.is_some()),
        anim.exit.is_some(),
    );
    row(
        "motion",
        "over siblings",
        yes(spec.over_siblings),
        spec.over_siblings,
    );
    row(
        "motion",
        "floats in order",
        yes(spec.floats_in_order),
        spec.floats_in_order,
    );
    let l = &spec.layout;
    row(
        "layout",
        "cross gap",
        format!("{}", l.cross_gap),
        l.cross_gap != 0.0,
    );
    row("layout", "aspect", format!("{}", l.aspect), l.aspect != 0.0);
    row("layout", "clip", yes(l.clip), l.clip);
    row(
        "layout",
        "scroll",
        match (l.scroll_x, l.scroll_y) {
            (true, true) => "x y".into(),
            (true, false) => "x".into(),
            (false, true) => "y".into(),
            _ => "—".into(),
        },
        l.scroll_x || l.scroll_y,
    );
    row(
        "layout",
        "scrollbar",
        lower(format!("{:?}", it.scrollbar)),
        it.scrollbar != crate::spec::Scrollbar::default(),
    );
    row(
        "layout",
        "overscroll",
        lower(format!("{:?}", it.overscroll)),
        it.overscroll != crate::spec::Overscroll::default(),
    );
    row(
        "layout",
        "float",
        l.float.map_or("—".into(), |f| format!("{f:?}")),
        l.float.is_some(),
    );
    row("layout", "anchor", yes(l.anchor), l.anchor);
    let st = &spec.style;
    let sh = &st.shadow;
    let shadow =
        sh.color.a > 0.0 && (sh.dx != 0.0 || sh.dy != 0.0 || sh.blur > 0.0 || sh.spread != 0.0);
    row(
        "paint",
        "shadow",
        if shadow {
            format!(
                "{} {} blur {} spread {} {}",
                sh.dx,
                sh.dy,
                sh.blur,
                sh.spread,
                hex(sh.color)
            )
        } else {
            "—".into()
        },
        shadow,
    );
    row("paint", "accent", yes(spec.accent), spec.accent);
    row(
        "paint",
        "gradient",
        yes(it.gradient.is_some()),
        it.gradient.is_some(),
    );
    row(
        "paint",
        "rules",
        it.rules
            .map_or("—".into(), |c| format!("{} {}", it.rule_w, hex(c))),
        it.rules.is_some(),
    );
    row("paint", "pixel snap", yes(st.pixel_snap), st.pixel_snap);
    // The `when` list (ADR 0069): each entry as a person reads it, marked
    // by whether this frame matched it.
    let rules = spec.rules_spec();
    for (k, rule) in rules.entries().iter().enumerate() {
        let on = rules.matched() & (1 << k) != 0;
        row(
            "rules",
            "when",
            format!(
                "{} {k}: {}",
                if on { "● matched" } else { "○" },
                rule.describe()
            ),
            true,
        );
    }
    if rules.min_column > 0.0 {
        row("rules", "min column", format!("{}", rules.min_column), true);
    }
    if let Some(l) = rules.lazy() {
        let ask = match (&l.needs, &l.query) {
            (Some((w, h)), _) => format!(
                "needs {} × {}",
                w.map_or("—".into(), |w| w.to_string()),
                h.map_or("—".into(), |h| h.to_string())
            ),
            (None, Some(q)) => format!("query {}", q.describe()),
            (None, None) => "—".into(),
        };
        let built = match l.built {
            Some(true) => "render",
            Some(false) => "fallback",
            None => "none yet",
        };
        row("rules", "lazy", format!("{ask} → {built}"), true);
    }
    row("rules", "hidden", yes(spec.hidden), spec.hidden);
    if let Some((color, len)) = text {
        row("text", "colour", hex(color), true);
        row("text", "length", format!("{len} bytes"), true);
    }
    v
}

impl NodeInfo {
    /// The row as plain data, every field under its snake_case name —
    /// the key and parent spelled by `h`, sizing as [`Sizing::describe`],
    /// colours as hex, enums by their schema names, `events` a map of
    /// handler name to payload.
    pub fn to_value(&self, h: crate::value::Handles) -> Value {
        Value::map([
            ("key", (h.key)(self.key)),
            ("parent", h.opt_key(self.parent)),
            ("depth", Value::Int(self.depth as i64)),
            ("kind", Value::str(self.kind.name())),
            ("label", Value::opt_str(&self.label)),
            ("rect", self.rect.to_value()),
            ("dir", Value::str(self.dir.name())),
            ("width", Value::Str(self.width.describe())),
            ("height", Value::Str(self.height.describe())),
            ("bg", Value::Int(self.bg.to_hex() as i64)),
            ("float", Value::Bool(self.float)),
            ("role", Value::opt(self.role, |r| Value::str(r.name()))),
            ("text", Value::opt_str(&self.text)),
            (
                "flags",
                Value::list(self.flags.iter().map(|f| Value::str(*f))),
            ),
            ("layer", Value::Int(self.layer as i64)),
            ("origin", Value::Int(self.origin.0 as i64)),
            ("children", Value::Int(self.children as i64)),
            (
                "padding",
                Value::map([
                    ("t", Value::float(self.padding.t)),
                    ("r", Value::float(self.padding.r)),
                    ("b", Value::float(self.padding.b)),
                    ("l", Value::float(self.padding.l)),
                ]),
            ),
            ("gap", Value::float(self.gap)),
            ("main_align", Value::str(self.main_align.name())),
            ("cross_align", Value::str(self.cross_align.name())),
            ("wrap", Value::Bool(self.wrap)),
            ("table", Value::Bool(self.table)),
            ("min_width", Value::opt_float(self.min_w)),
            ("min_height", Value::opt_float(self.min_h)),
            ("max_width", Value::opt_float(self.max_w)),
            ("max_height", Value::opt_float(self.max_h)),
            ("radius", Value::floats(&self.radius)),
            ("border_width", Value::float(self.border_w)),
            (
                "border_color",
                Value::Int(self.border_color.to_hex() as i64),
            ),
            ("opacity", Value::float(self.opacity)),
            ("backdrop_blur", Value::float(self.backdrop_blur)),
            ("rotate", Value::float(self.rotate)),
            ("scale", Value::float(self.scale)),
            ("scale_x", Value::float(self.scale_x)),
            ("scale_y", Value::float(self.scale_y)),
            ("scroll", Value::opt(self.scroll, Vec2::to_value)),
            (
                "events",
                Value::Map(
                    self.events
                        .iter()
                        .map(|(name, v)| (name.to_string(), v.clone()))
                        .collect(),
                ),
            ),
        ])
    }
}

const TEXT_CUT: usize = 60;

impl Core {
    /// Turns the per-frame snapshot on or off (see the module doc). Off by
    /// default; a devtool that reads [`Self::nodes`] turns it on once.
    /// The host's ask alone: the core's own devtools panel asks for the
    /// snapshot separately, per frame, while its tree tab shows or it is
    /// picking, and neither ask turns the other off.
    pub fn set_inspect(&mut self, on: bool) {
        self.inspect = on;
        if !on && !self.dt_inspect {
            self.inspected.clear();
        }
    }

    /// Whether the host asked for the snapshot.
    pub fn inspect(&self) -> bool {
        self.inspect
    }

    /// The last finished frame's nodes, in tree order — empty until
    /// [`Self::set_inspect`] asked for them and a frame has finished since.
    /// Rects in the host's viewport coordinates, like every other readback
    /// (`layout_of`, `scroll_geometry`, `text_hit`): under a left dock the
    /// snapshot itself is kept in window px for the panel's outlines, and
    /// this is the translated copy.
    pub fn nodes(&self) -> Vec<NodeInfo> {
        let mut out = self.snapshot().to_vec();
        let shift = self.dt_shift();
        if shift != Vec2::ZERO {
            for n in &mut out {
                n.rect.x -= shift.x;
                n.rect.y -= shift.y;
            }
        }
        out
    }

    /// Inspection with complete visible text, for assertions and stored history.
    pub fn nodes_full(&self) -> Vec<NodeInfo> {
        let mut nodes = self.nodes();
        for node in &mut nodes {
            if let Some(text) = self.text_of(node.key) {
                node.text = Some(text);
            }
        }
        nodes
    }

    /// Full visible text of a node from the finished frame. Concealed
    /// editors return the text shown to the user, never their secret.
    pub fn text_of(&self, key: Key) -> Option<String> {
        let i = self.tree.keys.iter().position(|k| *k == key)?;
        match self.tree.content[i] {
            NodeContent::Text(id) => Some(self.text.content(id).to_string()),
            NodeContent::Edit(_) => self.edit.shown_text(key),
            _ => None,
        }
    }

    /// Inspectable core state for a historical frame, without runtime handles.
    pub fn inspection_state(&self) -> Value {
        let editors = self
            .snapshot()
            .iter()
            .filter_map(|node| {
                let text = self.edit.shown_text(node.key)?;
                let selection = self.edit.caret_and_selection(node.key);
                Some(Value::map([
                    ("key", Value::Str(format!("{:016x}", node.key.0))),
                    ("text", Value::Str(text)),
                    (
                        "caret",
                        selection.map_or(Value::Null, |v| Value::Int(v.0 as i64)),
                    ),
                    (
                        "selection",
                        selection.and_then(|v| v.1).map_or(Value::Null, |v| {
                            Value::List(vec![Value::Int(v.0 as i64), Value::Int(v.1 as i64)])
                        }),
                    ),
                ]))
            })
            .collect::<Vec<_>>();
        Value::map([
            (
                "focus",
                self.focus()
                    .map_or(Value::Null, |k| Value::Str(format!("{:016x}", k.0))),
            ),
            ("focus_visible", Value::Bool(self.focus_visible())),
            ("time", Value::Float(self.now())),
            ("editors", Value::List(editors)),
            ("animations", self.anim.inspection_state()),
        ])
    }

    /// The snapshot as kept: rects in window px, which is what the
    /// devtools panel outlines with, docked or not.
    pub(crate) fn snapshot(&self) -> &[NodeInfo] {
        &self.inspected
    }

    /// Called at the end of `finish_frame`, after layout.
    pub(crate) fn snapshot_nodes(&mut self) {
        if !self.inspect && !self.dt_inspect {
            // Nobody asked this frame: no copy, and nothing stale to read.
            self.inspected.clear();
            return;
        }
        let detail_for = self.devtools_detail_key();
        let tree = &self.tree;
        let n = tree.len();
        let mut out = Vec::with_capacity(n);
        let mut depth = vec![0u16; n];
        // A float root's rank in the paint stack, bottom to top — the stack
        // `emit_frame` left, which is the order it painted the layers in.
        let layer_of: rustc_hash::FxHashMap<Key, u16> = self
            .float_stack
            .iter()
            .enumerate()
            .map(|(pos, &(k, _))| (k, pos as u16 + 1))
            .collect();
        let mut children = vec![0u32; n];
        for i in 1..n {
            children[tree.parent[i] as usize] += 1;
        }
        for i in 0..n {
            let parent = if i == 0 {
                None
            } else {
                let p = tree.parent[i] as usize;
                depth[i] = depth[p] + 1;
                Some(tree.keys[p])
            };
            let spec = &tree.specs[i];
            let (kind, text) = match tree.content[i] {
                NodeContent::Container => (NodeKind::Box, None),
                NodeContent::Text(id) => {
                    let s = self.text.content(id);
                    let cut = s.char_indices().nth(TEXT_CUT).map_or(s.len(), |(i, _)| i);
                    let mut t = s[..cut].to_string();
                    if cut < s.len() {
                        t.push('…');
                    }
                    (NodeKind::Text, Some(t))
                }
                NodeContent::Edit(_) => (NodeKind::Edit, None),
                NodeContent::Image(..) => (NodeKind::Image, None),
                NodeContent::Line(_) => (NodeKind::Line, None),
                NodeContent::Cells(_) => (NodeKind::Cells, None),
                NodeContent::Canvas(_) => (NodeKind::Canvas, None),
                NodeContent::Fragment(_) => (NodeKind::Fragment, None),
                NodeContent::Polygon(_) => (NodeKind::Polygon, None),
                NodeContent::Path(_) => (NodeKind::Path, None),
            };
            let rect = if i == 0 {
                Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h)
            } else {
                Rect::from_pos_size(tree.pos[i], tree.size[i])
            };
            let ev = spec.events();
            let it = spec.interact();
            let mut flags = Vec::new();
            if ev.on_click().is_some() {
                flags.push("click");
            }
            if ev.on_drag().is_some() {
                flags.push("drag");
            }
            if ev.on_key().is_some() {
                flags.push("key");
            }
            if ev.on_hover().is_some() {
                flags.push("hover");
            }
            if ev.on_drop().is_some() {
                flags.push("drop");
            }
            if ev.on_context_menu().is_some() {
                flags.push("context-menu");
            }
            if ev.modal().is_some() {
                flags.push("modal");
            }
            if spec.hoverable {
                flags.push("hoverable");
            }
            if it.selectable {
                flags.push("selectable");
            }
            if spec.focusable {
                flags.push("focusable");
            }
            if spec.disabled {
                flags.push("disabled");
            }
            if spec.layout.scroll_x || spec.layout.scroll_y {
                flags.push("scroll");
            } else if spec.layout.clip {
                flags.push("clip");
            }
            if spec.transition.is_some() {
                flags.push("transition");
            }
            if let Some(r) = spec.rules_ref() {
                if !r.entries().is_empty() {
                    flags.push("rules");
                }
                if r.lazy().is_some() {
                    flags.push("lazy");
                }
            }
            if tree.is_hidden(i) {
                flags.push("hidden");
            }
            let mut events = Vec::new();
            for (name, v) in [
                ("click", ev.on_click()),
                ("drag", ev.on_drag()),
                ("key", ev.on_key()),
                ("hover", ev.on_hover()),
                ("drop", ev.on_drop()),
                ("context-menu", ev.on_context_menu()),
                ("force-click", ev.on_force_click()),
                ("button", ev.on_button()),
                ("layout", ev.on_layout()),
                ("modal", ev.modal()),
            ] {
                if let Some(v) = v {
                    events.push((name, v.clone()));
                }
            }
            let layer =
                if self.tree.any_float && self.float_root.len() > i && self.float_root[i] != NIL {
                    layer_of
                        .get(&tree.keys[self.float_root[i] as usize])
                        .copied()
                        .unwrap_or(0)
                } else {
                    0
                };
            let floor = |m: crate::spec::Min| (!m.is_fit()).then(|| m.resolved());
            let ceiling = |v: f32| v.is_finite().then_some(v);
            let l = &spec.layout;
            out.push(NodeInfo {
                layer,
                origin: tree.origins[i],
                children: children[i],
                padding: l.padding,
                gap: l.gap,
                main_align: l.main_align,
                cross_align: l.cross_align,
                wrap: l.wrap,
                table: l.is_table(),
                min_w: floor(l.min_w),
                min_h: floor(l.min_h),
                max_w: ceiling(l.max_w_px()),
                max_h: ceiling(l.max_h_px()),
                radius: spec.style.radius,
                border_w: spec.style.border_w,
                border_color: spec.style.border_color,
                opacity: spec.style.opacity,
                backdrop_blur: spec.interact().backdrop_blur,
                rotate: spec.transform_spec().map_or(0.0, |t| t.rotate),
                scale: spec.transform_spec().map_or(1.0, |t| t.scale),
                scale_x: spec.transform_spec().map_or(1.0, |t| t.stretch.x),
                scale_y: spec.transform_spec().map_or(1.0, |t| t.stretch.y),
                scroll: (l.scroll_x || l.scroll_y).then(|| self.scroll.drawn(tree.keys[i])),
                events,
                detail: if Some(tree.keys[i]) == detail_for {
                    let text = match tree.content[i] {
                        NodeContent::Text(id) => {
                            Some((self.text.frame_color(id), self.text.content_len(id)))
                        }
                        _ => None,
                    };
                    spec_rows(spec, text)
                } else {
                    Vec::new()
                },
                key: tree.keys[i],
                parent,
                depth: depth[i],
                kind,
                label: self.key_labels.label_of(tree.keys[i]).map(str::to_string),
                rect,
                dir: spec.layout.dir,
                width: spec.layout.width,
                height: spec.layout.height,
                bg: spec.style.bg,
                float: spec.layout.float.is_some(),
                role: crate::access::derived_role(tree, i),
                text,
                flags,
            });
        }
        self.inspected = out;
    }
}
