//! The frame builder: what a view calls between `begin_frame` and
//! `finish_frame` to declare the tree — open, close, text, editors,
//! images — with each spec eased against its transitions and keyframes
//! as it is opened, and the hover / press queries a view styles by.

use super::*;

use crate::schema::{Identity, PropsOut};
use crate::slots::one;

/// What a node opened through [`Core::open_from`] holds: a box (left open
/// for its children), a fragment (likewise), a `cells` grid or a stroke
/// (leaves, closed by the door).
pub enum Content<'a> {
    Box,
    /// A fragment: the function (and its image, if any) and the params.
    Fragment(crate::fragment::FragmentRef, &'a [f32]),
    Canvas(&'a [crate::Drawing]),
    Cells(&'a crate::cells::CellGrid<'a>),
    Line(&'a [Vec2], Stroke),
    /// A filled polygon; the fill is the spec's `bg`.
    Polygon(&'a [Vec2]),
    /// A path: its ops, the fill rule, and a stroke if it has one. The
    /// fill is the spec's `bg`.
    Path(
        &'a [crate::path::PathOp],
        crate::path::FillRule,
        Option<Stroke>,
        Option<crate::path::Turn>,
    ),
    /// The same from a `d` string, parsed here by the one parser; one
    /// that does not parse raises `path-malformed` under the node's key.
    PathD(
        &'a str,
        crate::path::FillRule,
        Option<Stroke>,
        Option<crate::path::Turn>,
    ),
    /// The same from the flat op form (`Path::to_floats`), read here; one
    /// that is not the form raises `path-malformed` under the node's key
    /// as a `d` that does not parse does.
    PathFlat(
        &'a [f32],
        crate::path::FillRule,
        Option<Stroke>,
        Option<crate::path::Turn>,
    ),
    /// An SVG document (ADR 0063): a box the core fills with a path per
    /// shape or one rasterized image, and closes. Its `color` is the
    /// prop list's text colour.
    Svg(
        super::SvgSource<'a>,
        crate::svg::SvgMode,
        crate::svg::SvgFit,
    ),
}

/// Whether a transitioning node has a transform slot to ease: it declares
/// a turn or a scale, or its entrance or a stop names one (ADR 0043). Two
/// box checks for the node that does none of it.
#[inline]
fn turns(spec: &NodeSpec) -> bool {
    spec.interact
        .as_deref()
        .is_some_and(|i| i.transform.is_some())
        || spec.anim.as_deref().is_some_and(anim_turns)
}

/// [`turns`]'s half for the animation group, out of line: inlined, its
/// scan of the stops made `prepare_spec` too big to inline into
/// `open_content`, and every node paid the call (ADR 0043's amendment).
#[inline(never)]
fn anim_turns(a: &crate::spec::AnimSpec) -> bool {
    a.enter.is_some_and(|e| e.turns()) || a.keyframes.iter().any(|k| k.turns())
}

/// The transform slot's lanes a node declares: `[rotate, scale, dx, dy]`,
/// the identity for a node that declares none (ADR 0043; the move is
/// backlog C105's, in the two lanes that were spare).
#[inline]
fn transform_lanes(spec: &NodeSpec) -> [f32; 4] {
    let t = spec.transform_spec().unwrap_or_default();
    let [r, s, ..] = crate::geom::Transform::lanes(t.rotate, t.scale);
    let d = t.offset().unwrap_or_default();
    [r, s, d.x, d.y]
}

/// The stretch's lanes a node declares: `[scaleX, scaleY, 0, 0]`, `[1, 1,
/// 0, 0]` for a node that declares none (ADR 0043's 2026-10-28
/// amendment). A factor that is not a finite number is none.
#[inline]
fn stretch_lanes(spec: &NodeSpec) -> [f32; 4] {
    let t = spec.transform_spec().unwrap_or_default();
    [
        crate::geom::finite_or(t.stretch.x, 1.0),
        crate::geom::finite_or(t.stretch.y, 1.0),
        0.0,
        0.0,
    ]
}

/// A node's keyframes flattened per slot for `ease_spec`, built once per
/// node per frame (only for nodes that declare keyframes).
struct Tracks {
    width: Option<keyframes::Stops>,
    height: Option<keyframes::Stops>,
    bg: Option<keyframes::Stops>,
    radius: Option<keyframes::Stops>,
    opacity: Option<keyframes::Stops>,
}

impl Tracks {
    fn of(spec: &NodeSpec) -> Self {
        let frames = &spec.anim().keyframes;
        let offsets = keyframes::short_offsets(frames);
        // Each slot's stops in lanes, the node's own value at the ends the
        // stops do not reach; a sizing with no amount (`fit`) has no track.
        let track = |slot: Slot, base: Option<[f32; 4]>| {
            keyframes::track(frames, &offsets, base?, |k| k.lanes(slot))
        };
        Tracks {
            width: track(Slot::Width, spec.layout.width.amount().map(one)),
            height: track(Slot::Height, spec.layout.height.amount().map(one)),
            bg: track(Slot::Bg, Some(spec.style.bg.lanes())),
            radius: track(Slot::Radius, Some(spec.style.radius)),
            opacity: track(Slot::Opacity, Some(one(spec.style.opacity))),
        }
    }

    fn get(&self, slot: Slot) -> Option<&Track> {
        match slot {
            Slot::Width => self.width.as_deref(),
            Slot::Height => self.height.as_deref(),
            Slot::Bg => self.bg.as_deref(),
            Slot::Radius => self.radius.as_deref(),
            Slot::Opacity => self.opacity.as_deref(),
            // Eased apart, in `ease_transform`.
            Slot::Transform => None,
            // Keyframing a shadow would need stops for four more numbers
            // and a color; a shadow tweens with `transition` and no more.
            Slot::Border | Slot::Pos | Slot::Shadow | Slot::ShadowColor => None,
        }
    }
}

impl Core {
    // -- Frame builder ------------------------------------------------------
    // Flat, non-panicking, callable through FFI. Misuse (close past the root,
    // building outside a frame) is ignored rather than UB or panic.

    /// Tags subsequently created nodes with an origin (set by the runner
    /// before handing the frame to an extension).
    pub fn set_origin(&mut self, origin: OriginId) {
        self.origin = origin;
    }

    /// Replaces the implicit root's spec (e.g. to make the top level a row).
    /// Root sizing is resolved against the viewport regardless.
    pub fn configure_root(&mut self, mut spec: NodeSpec) {
        if let Some(app) = self.dt_app {
            // The host's tree is wrapped for the devtools (ADR 0024,
            // decision 2): the spec is split between the two nodes.
            self.devtools_configure_root(app, spec);
            return;
        }
        if !self.tree.is_empty() {
            self.reframe_note_root(&spec);
            self.resolve_rules(Key::ROOT, &mut spec);
            self.ease_spec(Key::ROOT, &mut spec);
            self.tree.note(&spec, &NodeContent::Container);
            if spec.rules_ref().is_some() && self.tree.ruled.first() != Some(&0) {
                self.tree.ruled.insert(0, 0);
            }
            self.tree.specs[0] = spec;
        }
    }

    /// Replaces a transitioning node's animatable values with this frame's
    /// eased ones. Nodes without a transition cost one branch — inlined at
    /// the call site, so it is a branch and not a call that returns.
    /// A slot the node's keyframes name is sampled from its cycle instead
    /// of tweened.
    #[inline]
    pub(super) fn ease_spec(&mut self, key: Key, spec: &mut NodeSpec) {
        if let Some(t) = spec.transition {
            // A turn the node starts declaring eases in from upright when
            // the node was already drawn: read before `ease_transitioning`
            // marks its other slots used this frame.
            let declares = turns(spec);
            let upright = declares && self.anim.turn_starts_upright(key);
            let unstretched = declares && self.anim.stretch_starts_unstretched(key);
            self.ease_transitioning(key, spec, t);
            // The turn and the scale (ADR 0043) are eased apart, after the
            // other slots and out of line, so `ease_transitioning` is the
            // code it was before ADR 0043 (a test for the turn inside it
            // measured about 2% on a frame of 10,000 transitioning boxes).
            // A turn the node stops declaring eases back to upright on the
            // tween it had.
            if declares || self.anim.turn_live(key) {
                self.ease_transform(key, spec, t, upright, unstretched);
            }
        }
    }

    #[inline(never)]
    fn ease_transitioning(&mut self, key: Key, spec: &mut NodeSpec, t: crate::anim::Transition) {
        let tracks = (!spec.anim().keyframes.is_empty()).then(|| Tracks::of(spec));
        // Under reduced motion a cycle holds still unless it is essential
        // (backlog C107).
        let still = tracks.is_some() && self.holds_cycles(spec);
        // One lookup for the whole node. Every slot below used to reach
        // `AnimStore` by key on its own, which was seven to nine hashes and
        // probes of the same entry per transitioning node, per frame.
        let mut anim = self.anim.node(key);
        let track = |slot: Slot| tracks.as_ref().and_then(|k| k.get(slot));
        let enter = spec.anim().enter.unwrap_or_default();
        let iterations = spec.anim().iterations;
        // Each slot: sampled from its track when keyframed, else tweened
        // toward its declared value from where the entrance says it starts.
        let mut ease = |slot: Slot, target: [f32; 4]| match track(slot) {
            Some(track) if still => crate::anim::held_still(track, t, iterations).unwrap_or(target),
            Some(track) => anim.sample(track, t, iterations).unwrap_or(target),
            None => anim.drive(slot, enter.lanes(slot), target, t, true),
        };
        let mut sizing = |slot: Slot, s: Sizing| match s.amount() {
            Some(v) => s.with_amount(ease(slot, one(v))[0]),
            None => s,
        };
        spec.layout.width = sizing(Slot::Width, spec.layout.width);
        spec.layout.height = sizing(Slot::Height, spec.layout.height);
        let mut color = |slot: Slot, c: Color| Color::from_lanes(ease(slot, c.lanes()));
        spec.style.bg = color(Slot::Bg, spec.style.bg);
        spec.style.border_color = color(Slot::Border, spec.style.border_color);
        spec.style.shadow.color = color(Slot::ShadowColor, spec.style.shadow.color);
        let sh = spec.style.shadow;
        let geom = ease(Slot::Shadow, [sh.dx, sh.dy, sh.blur, sh.spread]);
        spec.style.shadow.dx = geom[0];
        spec.style.shadow.dy = geom[1];
        spec.style.shadow.blur = geom[2].max(0.0);
        spec.style.shadow.spread = geom[3];
        spec.style.opacity = ease(Slot::Opacity, one(spec.style.opacity))[0].clamp(0.0, 1.0);
        spec.style.radius = ease(Slot::Radius, spec.style.radius);
    }

    /// The transform slot of a transitioning node that turns
    /// ([`turns`]): sampled from its stops when they name `rotate`,
    /// `scale` or a stretch, else tweened from where its entrance says.
    /// Two legs, each eased the same way: the turn, the scale and the move
    /// (`[rotate, scale, dx, dy]`), and the stretch (`[scaleX, scaleY]`).
    /// The eased lanes land on the spec's transform, allocated for an
    /// entrance or a cycle that turns a node declaring none.
    #[cold]
    #[inline(never)]
    fn ease_transform(
        &mut self,
        key: Key,
        spec: &mut NodeSpec,
        t: crate::anim::Transition,
        upright: bool,
        unstretched: bool,
    ) {
        // Already drawn upright, the turn eases in from there; a node new
        // this frame enters as its `enter` says.
        const UPRIGHT: [f32; 4] = [0.0, 1.0, 0.0, 0.0];
        const UNSTRETCHED: [f32; 4] = [1.0, 1.0, 0.0, 0.0];
        let declared = spec.interact().transform.is_some();
        let base = transform_lanes(spec);
        let sbase = stretch_lanes(spec);
        let frames = &spec.anim().keyframes;
        // A stop's lanes are filled from the node's own transform, so a
        // stop naming only `rotate` keeps the scale.
        let (track, strack) = if frames.is_empty() {
            (None, None)
        } else {
            let offsets = keyframes::short_offsets(frames);
            (
                keyframes::track(frames, &offsets, base, |k| k.transform_lanes(base)),
                keyframes::track(frames, &offsets, sbase, |k| k.stretch_lanes(sbase)),
            )
        };
        let held = self.holds_cycles(spec);
        let iterations = spec.anim().iterations;
        let enter = spec.anim().enter;
        let v = match track {
            Some(track) if held => crate::anim::held_still(&track, t, iterations).unwrap_or(base),
            Some(track) => self
                .anim
                .sample_cycle(key, &track, t, iterations)
                .unwrap_or(base),
            None => {
                let from = if upright {
                    Some(UPRIGHT)
                } else {
                    enter.and_then(|e| e.transform_lanes(base))
                };
                let v = self.anim.drive_turn(key, from, base, t);
                if !declared && v == UPRIGHT {
                    self.anim.forget_settled_turn(key, UPRIGHT);
                }
                v
            }
        };
        let sv = match strack {
            Some(track) if held => crate::anim::held_still(&track, t, iterations).unwrap_or(sbase),
            Some(track) => self
                .anim
                .sample_cycle(key, &track, t, iterations)
                .unwrap_or(sbase),
            // Nothing stretches, nor did: no tween to keep.
            None if sbase == UNSTRETCHED
                && !enter.is_some_and(|e| e.scale_x.is_some() || e.scale_y.is_some())
                && !self.anim.stretch_live(key) =>
            {
                UNSTRETCHED
            }
            None => {
                let from = if unstretched {
                    Some(UNSTRETCHED)
                } else {
                    enter.and_then(|e| e.stretch_lanes(sbase))
                };
                let v = self.anim.drive_stretch(key, from, sbase, t);
                if sbase == UNSTRETCHED && v == UNSTRETCHED {
                    self.anim.forget_settled_stretch(key, UNSTRETCHED);
                }
                v
            }
        };
        if declared || v != base || sv != sbase {
            let tr = spec.transform_mut();
            tr.rotate = v[0];
            tr.scale = v[1];
            tr.translate = crate::geom::Vec2::new(v[2], v[3]);
            tr.stretch = crate::geom::Vec2::new(sv[0], sv[1]);
        }
    }

    /// Whether node `spec`'s keyframe cycle holds still this frame: the
    /// user asked for reduced motion and the node did not say its motion
    /// is essential (backlog C107). A cycle that runs for ever is then
    /// not run, the node showing its own props, and a finite one rests
    /// where it ends ([`crate::anim::held_still`]).
    #[inline]
    pub(crate) fn holds_cycles(&self, spec: &NodeSpec) -> bool {
        self.env.system.motion.is_reduced() && !spec.anim().essential_motion
    }

    /// The root node's key — for hover/press queries or `set_key_focus` when
    /// the root itself declares the interaction (e.g. a root-level key sink).
    pub fn root_key(&self) -> Key {
        self.tree.keys.first().copied().unwrap_or(Key(0))
    }

    pub(crate) fn current(&self) -> u32 {
        self.stack.last().copied().unwrap_or(0)
    }

    /// The key a child of the current node is derived from: the node's own
    /// key, except inside a slot fill at the depth the fill began, where it
    /// is the fill's namespace (`Core::fill`). One
    /// compare on the auto-key path; `ns_depth` is `usize::MAX` outside a
    /// fill.
    #[inline]
    pub(crate) fn parent_key(&self) -> Key {
        if self.stack.len() == self.ns_depth {
            self.ns_key
        } else {
            // Outside a frame — or in the devtools' own window, where the
            // root is deferred (ADR 0024, decision 6) — there is no node
            // to derive from, and the open that follows is a no-op.
            self.tree
                .keys
                .get(self.current() as usize)
                .copied()
                .unwrap_or(Key::ROOT)
        }
    }

    #[inline]
    pub(crate) fn auto_key(&mut self) -> Key {
        let parent = self.parent_key();
        let i = self.counters.last().copied().unwrap_or(0);
        if let Some(c) = self.counters.last_mut() {
            *c += 1;
        }
        parent.index(i)
    }

    /// The key a child labeled `label` would get — usable before creating it,
    /// e.g. to check hover state for styling.
    pub fn child_key(&self, label: &str) -> Key {
        self.parent_key().str(label)
    }

    /// The key the `i`th child gets from auto-keying — what `open_indexed`
    /// opens with, usable before the node exists.
    pub fn child_key_indexed(&self, i: u64) -> Key {
        self.parent_key().index(i)
    }

    pub fn is_hovered(&self, key: Key) -> bool {
        let v = self.interaction.is_hovered(key);
        self.note_read(|| replay::Read::Hover(key, v));
        v
    }

    /// Whether files dragged in from the OS are over `key`.
    pub fn is_drop_target(&self, key: Key) -> bool {
        let v = self.interaction.is_drop_target(key);
        self.note_read(|| replay::Read::Drop(key, v));
        v
    }

    /// The zone the dragged files are over, if any — what a driver
    /// answers the OS with.
    pub fn drop_target(&self) -> Option<Key> {
        self.interaction.drop_target()
    }

    pub fn is_pressed(&self, key: Key) -> bool {
        let v = self.interaction.is_pressed(key);
        self.note_read(|| replay::Read::Pressed(key, v));
        v
    }

    /// Whether any member of hover group `group` (see
    /// `NodeSpec::hover_group`) is hovered.
    pub fn is_group_hovered(&self, group: u64) -> bool {
        let v = self.interaction.is_group_hovered(group);
        self.note_read(|| replay::Read::GroupHover(group, v));
        v
    }

    /// Whether hover group `group` is pressed (press started on a member,
    /// pointer still over one).
    pub fn is_group_pressed(&self, group: u64) -> bool {
        let v = self.interaction.is_group_pressed(group);
        self.note_read(|| replay::Read::GroupPressed(group, v));
        v
    }

    /// Raises `unclosed-node` when the view returned with nodes still open
    /// (backlog F230): read before the core builds its own fills, panel
    /// and menu, which would land inside them. The host's floor is the
    /// root, or the devtools dock's app container when it wraps the view.
    pub(crate) fn check_unclosed(&mut self) {
        let floor = if self.dt_app.is_some() {
            self.ns_depth
        } else {
            1
        };
        let open = self.stack.len().saturating_sub(floor);
        if open > 0 && !self.dt_window {
            let key = self.tree.keys[self.current() as usize];
            self.diag.raise(crate::diag::unclosed_node(key, open));
        }
    }

    /// Raises `layout-of-without-handler` for each key `layout_of` found
    /// nothing for and this frame declares without tracking. The first
    /// read of a tracked node is the documented `None` and stays silent.
    pub(crate) fn check_layout_misses(&mut self) {
        let misses = std::mem::take(self.layout_misses.get_mut());
        for key in misses {
            let Some(i) = self.tree.keys.iter().position(|k| *k == key) else {
                continue;
            };
            let spec = &self.tree.specs[i];
            if !spec.track_layout && spec.events().on_layout().is_none() {
                self.diag.raise(crate::diag::layout_of_without_handler(key));
            }
        }
    }

    /// Events raised outside `handle_input`: the `resize` a changed
    /// viewport produced at `begin_frame`, and `on_hover` enter/leave
    /// caused by a finished frame changing what sits under a still cursor.
    /// Frame drivers route these after `finish_frame`; they also ride along
    /// with the next `handle_input` result, so a driver that never calls
    /// this merely sees them a little later.
    pub fn take_pending_events(&mut self) -> Vec<UiEvent> {
        self.drain_timers();
        let mut out = std::mem::take(&mut self.pending);
        out.append(&mut self.interaction.take_pending());
        self.resolve_window_facts(&mut out);
        self.devtools_consume(&mut out);
        self.perf_events(&out);
        self.devtools_translate(&mut out);
        self.stamp(&mut out);
        self.note_taken_fields(&mut out);
        self.devtools_log(&out);
        out
    }

    /// Swaps in the hover / pressed / focus background the spec declares
    /// for the node's (or its group's) current state: pressed wins over
    /// keyboard-visible focus wins over hover. Hovered is the pointer over
    /// the node or anything inside it (`hover_chain`); pressed stays the
    /// node the press began on. A disabled node keeps its
    /// plain `bg`. Runs before easing so a `transition` tweens between
    /// the states.
    #[inline]
    fn resolve_hover_style(&self, key: Key, spec: &mut NodeSpec) {
        // Runs for every node of every frame, and almost every node declares
        // none of this — so the early-out is one null check on the boxed
        // group rather than three `Option`s read out of the spec, and it is
        // inlined so the check is a branch rather than a call (C15).
        if spec.interact.is_some() {
            self.resolve_declared_hover_style(key, spec);
        }
    }

    #[inline(never)]
    fn resolve_declared_hover_style(&self, key: Key, spec: &mut NodeSpec) {
        // Before the backgrounds, and whether or not it declares any: a
        // revealed node is hidden by its opacity, which the transition
        // then eases (ADR 0051).
        if spec.interact().reveal_on_hover && !self.revealed(key) {
            spec.style.opacity = 0.0;
        }
        let Some(interact) = spec.interact.as_deref() else {
            return;
        };
        let (hover_bg, pressed_bg, focus_bg, drop_bg, group) = (
            interact.hover_bg,
            interact.pressed_bg,
            interact.focus_bg,
            interact.drop_bg,
            interact.hover_group,
        );
        if spec.disabled
            || (hover_bg.is_none()
                && pressed_bg.is_none()
                && focus_bg.is_none()
                && drop_bg.is_none())
        {
            return;
        }
        // Dragged files over the zone win over every pointer state: a
        // press cannot be held while the OS holds a drag (ADR 0031,
        // decision 3).
        if let Some(c) = drop_bg
            && self.interaction.is_drop_target(key)
        {
            spec.style.bg = c;
            return;
        }
        let pressed = self.interaction.is_pressed(key)
            || group.is_some_and(|g| self.interaction.is_group_pressed(g));
        let hovered = pressed
            || self.interaction.is_hovered(key)
            || self.hover_chain.contains(&key)
            || group.is_some_and(|g| self.interaction.is_group_hovered(g));
        let focused = self.focus_visible && self.key_focus() == Some(key);
        if pressed && let Some(c) = pressed_bg {
            spec.style.bg = c;
        } else if focused && let Some(c) = focus_bg {
            spec.style.bg = c;
        } else if hovered && let Some(c) = hover_bg {
            spec.style.bg = c;
        }
    }

    /// Whether the `reveal_on_hover` node `key`, about to open under the
    /// current node, is drawn (ADR 0051): its anchor — the nearest
    /// ancestor with a hit region of its own — was hovered, held a press,
    /// or held keyboard-visible focus in the frame that finished, as the
    /// keys `note_reveal_anchors` took from it say; or the focus is in
    /// the node itself. With no anchor it is drawn, and
    /// `reveal-without-anchor` says why it never hides.
    #[cold]
    fn revealed(&self, key: Key) -> bool {
        if self.reveal_focus.contains(&key) {
            return true;
        }
        let mut n = if self.stack.is_empty() {
            NIL
        } else {
            self.current()
        };
        while n != NIL {
            let i = n as usize;
            if self.tree.specs[i].hover_tracked() {
                let anchor = self.tree.keys[i];
                return self.reveal_pointer.contains(&anchor)
                    || (self.focus_visible && self.reveal_focus.contains(&anchor));
            }
            n = self.tree.parent[i];
        }
        true
    }

    /// Takes, from the frame about to be cleared, the keys from the
    /// hovered node, the pressed one and the focused one up to the root:
    /// what `revealed` reads the next frame's anchors against. The
    /// pointer's are the nodes the last hit test found in this very tree,
    /// so a key there is found by its index here. The hovered node's chain
    /// is taken every frame, for `hover_bg`; the rest only when the frame
    /// declared a `reveal_on_hover` node, and are emptied otherwise.
    pub(crate) fn note_reveal_anchors(&mut self) {
        self.reveal_pointer.clear();
        self.reveal_focus.clear();
        self.hover_chain.clear();
        let tree = &self.tree;
        let up = |from: Option<Key>, out: &mut Vec<Key>| {
            let Some(mut n) = from.and_then(|k| tree.index_of(k)).map(|i| i as u32) else {
                return;
            };
            while n != NIL {
                out.push(tree.keys[n as usize]);
                n = tree.parent[n as usize];
            }
        };
        up(self.interaction.hovered(), &mut self.hover_chain);
        if !tree.any_reveal {
            return;
        }
        self.reveal_pointer.extend_from_slice(&self.hover_chain);
        up(self.interaction.pressed_key(), &mut self.reveal_pointer);
        up(self.focus, &mut self.reveal_focus);
    }

    /// Physical modifier state as of the last `InputEvent::Modifiers`.
    pub fn modifiers(&self) -> crate::input::KeyMods {
        let m = self.interaction.modifiers();
        self.note_read(|| replay::Read::Mods(m));
        m
    }

    /// Where the pointer is, in this window's logical viewport
    /// coordinates, as of the last `CursorMoved` — `None` once it has
    /// left the window. What a view that follows the pointer reads (the
    /// devtools' picker outlines the node under it); a control that wants
    /// to *react* to the pointer declares `hoverable` or `on_hover` and
    /// lets the core do the hit test.
    pub fn cursor(&self) -> Option<Vec2> {
        let p = self.interaction.cursor().map(|p| p.minus(self.dt_shift()));
        self.note_read(|| replay::Read::Cursor(p));
        p
    }

    /// Where the pointer is over node `key` (backlog C119), as of the
    /// last frame: `x` and `y` its place from the node's top-left, through
    /// any turn the node is drawn under (ADR 0043), and `w` and `h` the
    /// node's size — so it is over the node while `0 <= x < w` and `0 <=
    /// y < h`. `None` while the pointer is outside the window, and for a
    /// node the last frame gave neither a hit region (a `hoverable`, an
    /// `on_hover`, anything that takes the pointer) nor an `on_layout`
    /// rect. A view that follows the pointer reads it every frame it is
    /// drawn, and a pointer move is a frame: a chart's crosshair at the
    /// pointer's x wants nothing else. Read only while it matters — over
    /// the node — a kept fill runs again when it changes, and only then.
    pub fn pointer_in(&self, key: Key) -> Option<Rect> {
        let r = self.pointer_in_raw(key);
        self.note_measurement(replay::Read::PointerIn(key, r));
        r
    }

    pub(crate) fn pointer_in_raw(&self, key: Key) -> Option<Rect> {
        let raw = self.interaction.cursor()?;
        if let Some(h) = self.interaction.hits.iter().rev().find(|h| h.key == key) {
            let p = match &h.turn {
                Some(t) => t.transform.unapply(raw),
                None => raw,
            };
            return Some(Rect::new(
                p.x - h.rect.x,
                p.y - h.rect.y,
                h.rect.w,
                h.rect.h,
            ));
        }
        let r = self.layout_of_raw(key)?;
        let p = raw.minus(self.dt_shift());
        Some(Rect::new(p.x - r.x, p.y - r.y, r.w, r.h))
    }

    // The open chain is inlined end to end (`Ui::open` → here →
    // `open_with_key` → `Tree::push`): a `NodeSpec` is 224 bytes and moved
    // by value at every step, and each step that is a real call is a copy
    // of all of them. Inlined, the spec the view built travels by pointer
    // and is copied once, into the tree (C15).
    #[inline]
    pub fn open(&mut self, spec: NodeSpec) -> Key {
        let key = self.auto_key();
        self.open_with_key(key, spec);
        key
    }

    #[inline]
    pub fn open_keyed(&mut self, label: &str, spec: NodeSpec) -> Key {
        let key = self.child_key(label);
        if self.tree.is_empty() {
            // No frame to open into (the same no-op as `open_with_key`),
            // and so no node for the label to name.
            return key;
        }
        self.open_with_key(key, spec);
        self.note_label(key, label);
        key
    }

    /// The inverse of [`Self::key_of`]: the label `key` was opened under
    /// — in the frame being built so far, else in the last one — or
    /// `None` for an auto-keyed node or a key no frame has declared. What
    /// a reader holding a key from an event or from `focus()` turns back
    /// into the name the view gave it.
    pub fn label_of(&self, key: Key) -> Option<&str> {
        self.key_labels
            .label_of(key)
            .or_else(|| self.key_labels_last.label_of(key))
    }

    /// The key of the node opened under the key label `label`
    /// (`open_keyed`; a `key` prop in JSX or a Lua table — not the `label`
    /// row, the accessible name, which [`Self::key_named`] reads) in the
    /// last finished frame — or, while
    /// a frame is being built, in it so far and then in the last one. The
    /// door for a caller that holds only strings: keys are hashes of the
    /// path from the root, and that path runs through auto-keyed
    /// ancestors nothing outside the build can spell, so "focus the node
    /// I just declared" is this and not `child_key`. None when no node
    /// declared the label. Labels are unique among siblings, not across a
    /// tree, so two nodes may share one under different parents. A guest
    /// asking from inside a fill is answered from the nodes that fill
    /// opened and no one else's — it cannot know what the host, another
    /// guest or its own other slots called theirs, and its env is a
    /// reading of its own view (F157); before its first fill has declared
    /// the label, nothing answers. The host, whose frame it is, from its
    /// own first and from everyone's when it opened none. Within that, the
    /// first in tree order wins and an `ambiguous-key` warning says so.
    pub fn key_of(&mut self, label: &str) -> Option<Key> {
        self.find_label(label, true)
    }

    /// A geometry lookup that cannot yet resolve its label can become
    /// a measurement on retry. An unrelated focus lookup is not one.
    #[doc(hidden)]
    pub fn measurement_key(&mut self, label: &str) -> Option<Key> {
        let key = self.key_of(label);
        if key.is_none() && self.build_pass == super::BuildPass::First {
            self.note_measurement(super::replay::Read::LabelMissing {
                label: label.into(),
                origin: self.origin,
                ns: self.label_ns,
                guest: self.origin != crate::tree::OriginId::HOST,
            });
        }
        key
    }

    /// The one label lookup: the first node in tree order
    /// opened under `label` in the frame being built, and — with
    /// `fall_back` and a build under way — in the last frame when this
    /// one has not declared it yet; an `ambiguous-key` warning when more
    /// than one did. `key_of` falls back; `resolve_regions` runs at the
    /// frame's end, when this frame's labels are the whole story.
    ///
    /// Asked from inside a fill, only the nodes that fill opened answer
    /// (backlog F157): one extension may fill many slots, each a view of
    /// its own, and a view that asks for its node before declaring it —
    /// at the top of its view, on its first frame — must get nothing, not
    /// the node a sibling fill of its origin declared under the same name.
    /// The host, outside any fill, asks as it always did.
    pub(crate) fn find_label(&mut self, label: &str, fall_back: bool) -> Option<Key> {
        let last_too = fall_back && self.building;
        let guest = self.origin != crate::tree::OriginId::HOST;
        let ask = |labels: &crate::key::LabelIndex| {
            if guest {
                labels.find_in_fill(label, self.origin, self.label_ns)
            } else {
                labels.find_for(label, self.origin)
            }
        };
        let (first, count) = {
            let mut hits = ask(&self.key_labels);
            if hits.0.is_none() && last_too {
                hits = ask(&self.key_labels_last);
            }
            let Some(first) = hits.0 else {
                // A fill asking for a node it has not declared yet — its
                // own scroller, on its first frame — read "none": a fill
                // kept with that answer must run again once the label
                // answers, or it replays its first frame for good.
                if fall_back {
                    let (origin, ns) = (self.origin, self.label_ns);
                    self.note_read(|| replay::Read::LabelMissing {
                        label: label.into(),
                        origin,
                        ns,
                        guest,
                    });
                    // And the frame that lays it out owes the one built
                    // against it, or the guess stays on screen until the
                    // next event (`unanswered_reads_answer`).
                    if self.building {
                        self.label_misses.push((label.into(), origin, ns, guest));
                    }
                }
                return None;
            };
            (first, hits.1)
        };
        if count > 1 {
            self.diag
                .raise(crate::diag::ambiguous_key(label, first, count));
        }
        Some(first)
    }

    /// Whether a label this build asked for and found undeclared
    /// ([`Self::find_label`]) was then declared and laid out as something a
    /// query reads — a scroll container (`scroll_geometry`) or an
    /// `on_layout` node (`layout_of`). The view that asked built by a
    /// guess: a list's rows by a screenful of the window, a chart by a
    /// width it made up. Called after layout; drains the misses.
    pub(crate) fn unanswered_reads_answer(&mut self) -> bool {
        let misses = std::mem::take(&mut self.label_misses);
        let frame_no = self.frame_no;
        misses.iter().any(|(label, origin, ns, guest)| {
            let found = if *guest {
                self.key_labels.find_in_fill(label, *origin, *ns).0
            } else {
                self.key_labels.find_for(label, *origin).0
            };
            found.is_some_and(|key| {
                self.scroll.laid_in(key, frame_no)
                    || self
                        .layouts
                        .get(&key)
                        .is_some_and(|record| record.seen == frame_no)
            })
        })
    }

    /// Whether `label` answers for a fill of `origin` under `ns` (or the
    /// host) in this frame's labels or the last's: what a
    /// [`replay::Read::LabelMissing`] asks again.
    pub(crate) fn label_answers(
        &self,
        label: &str,
        origin: crate::tree::OriginId,
        ns: Key,
        guest: bool,
    ) -> bool {
        let ask = |labels: &crate::key::LabelIndex| {
            if guest {
                labels.find_in_fill(label, origin, ns).0.is_some()
            } else {
                labels.find_for(label, origin).0.is_some()
            }
        };
        ask(&self.key_labels) || ask(&self.key_labels_last)
    }

    /// `open_keyed` in the sibling-index namespace: the key auto-keying
    /// would have given the `i`th child. A list that builds only rows
    /// 900..930 opens each with its *data* index, so row 900 keeps the key
    /// it has when the whole list is built — hover, focus, edit buffers and
    /// tweens follow the row instead of the slot it happens to occupy.
    #[inline]
    pub fn open_indexed(&mut self, i: u64, spec: NodeSpec) -> Key {
        let key = self.child_key_indexed(i);
        let at = self.tree.len() as u32;
        self.open_with_key(key, spec);
        // Remembered for the node that was actually pushed, so a selection
        // inside a virtual row can be ordered by the row's place in the
        // *data* when the row itself is not built (ADR 0017, tier 3).
        if self.tree.len() as u32 > at {
            self.tree.indexed.push((self.current(), i));
            if self.keeping() {
                self.keep_op(replay::Op::Indexed(i));
            }
        }
        key
    }

    /// Declares how many indexed rows the *open* node's virtual list has,
    /// built or not (`rowCount`): what Select All inside a `selectable`
    /// virtual list spans, since the built rows are all the core can see.
    /// `widgets::uniform_list` and `widgets::list`
    /// call it on their container; a list composed by hand calls it
    /// inside the container's `with`. Nothing, outside any node.
    pub fn row_count(&mut self, n: u64) {
        if self.tree.is_empty() || self.stack.is_empty() {
            return;
        }
        let at = self.current();
        self.tree.row_counts.push((at, n));
        if self.keeping() {
            self.keep_op(replay::Op::RowCountOpen(n));
        }
    }

    /// Opens a node under a key the caller built; see `Ui::open_key`.
    #[inline]
    pub fn open_key(&mut self, key: Key, spec: NodeSpec) -> Key {
        self.open_with_key(key, spec);
        key
    }

    #[inline]
    pub(crate) fn open_with_key(&mut self, key: Key, spec: NodeSpec) {
        // A memo can replay a lazy branch without calling its renderer.
        let resume = self.build_pass == BuildPass::Retry
            && spec.rules_ref().and_then(|r| r.lazy()).is_some();
        self.open_container(key, spec);
        if resume {
            self.resume_commands();
        }
    }

    fn open_container(&mut self, key: Key, spec: NodeSpec) {
        // The spec as declared, before hover, accent and easing touch
        // it (ADR 0045): a replay resolves those for its own frame.
        if self.keeping() {
            self.keep_open(key, &spec);
        }
        self.open_content(key, spec, NodeContent::Container);
    }

    /// `open_with_key` with the node named `label` for `key_of`, the way
    /// `open_keyed` names its node — for a key the caller fixed rather
    /// than derived (a devtools tab's body).
    #[cfg(feature = "devtools")]
    pub(crate) fn open_with_key_named(&mut self, key: Key, label: &str, spec: NodeSpec) {
        if self.tree.is_empty() {
            return;
        }
        self.open_with_key(key, spec);
        self.note_label(key, label);
    }

    /// `open_with_key` for a node that is a box in every way but what it
    /// paints: the caller supplies the content and closes the node. What
    /// the node asks of the frame is noted by `Tree::push`, the same for a
    /// box, a `fragment` and every leaf.
    fn open_content(&mut self, key: Key, mut spec: NodeSpec, content: NodeContent) {
        if self.tree.is_empty() {
            return;
        }
        self.prepare_spec(key, &mut spec, None);
        // `NodeSpec::tooltip`: the hint floats on this node's `close`, the
        // way a parsed `tooltip` prop's does. One pointer check for a node
        // that declares no access group.
        let tip = match spec.access.as_deref() {
            Some(a) if a.tooltip => a.description.clone(),
            _ => None,
        };
        let parent = self.current();
        self.rooms_before_push(parent, key);
        let idx = self.tree.push(parent, key, self.origin, spec, content);
        self.reframe_placed(key, idx);
        self.stack.push(idx);
        self.counters.push(0);
        if let Some(tip) = tip {
            self.spec_hint(key, tip);
        }
    }

    /// The hint of a node that declared [`NodeSpec::tooltip`], recorded
    /// whether or not it is hovered: whether it shows is `close`'s to say,
    /// once the children that may be hovered are in (backlog F179). The
    /// description is shared, not copied. Not journaled as an `Op::Hint`:
    /// a kept fill's replayed `Op::Open` comes back through here.
    #[cold]
    #[inline(never)]
    fn spec_hint(&mut self, key: Key, tip: crate::access::Label) {
        self.hints.push((self.stack.len(), key, tip));
    }

    // A childless box can skip pushing and popping a scope. Use the
    // ordinary scope when a tooltip or a departing child can add content,
    // or when a slot is recording the open and close for replay.
    pub(crate) fn leaf(&mut self, mut spec: NodeSpec) -> Key {
        let key = self.auto_key();
        if self.keeping()
            || !self.rooms.is_empty()
            || spec.access.as_deref().is_some_and(|a| a.tooltip)
        {
            self.open_with_key(key, spec);
            self.close();
        } else if !self.tree.is_empty() {
            self.prepare_spec(key, &mut spec, None);
            self.push_leaf(key, spec, NodeContent::Container);
        }
        key
    }

    /// Pushes a leaf — a node that is never left open for children: a
    /// `cells` grid, an editor, an image, a stroke, a fill, a path — under
    /// the current node. The one door every leaf goes through, so a leaf
    /// whose spec asks for its tooltip drawn (`AccessSpec::tooltip`) has it
    /// floated here once rather than by six doors. One pointer check for a
    /// leaf that declares no access group.
    #[inline]
    fn push_leaf(&mut self, key: Key, spec: NodeSpec, content: NodeContent) {
        let parent = self.current();
        self.rooms_before_push(parent, key);
        let idx = self.tree.push(parent, key, self.origin, spec, content);
        self.reframe_placed(key, idx);
        // Read off the pushed spec rather than before the push, so nothing
        // is held across `Tree::push` on the path every leaf takes.
        if self.tree.specs[idx as usize]
            .access
            .as_deref()
            .is_some_and(|a| a.tooltip)
        {
            self.leaf_hint(key, idx);
        }
    }

    /// The hint of the leaf just pushed, floated while it is hovered: a
    /// leaf holds no children, so the hint cannot be its last child the
    /// way `close` floats a box's, and it floats beside the leaf anchored
    /// to it instead (`widgets::leaf_hint`, backlog RG113). The string is
    /// the leaf's description, which is what `apply_tooltip` set it to.
    #[cold]
    #[inline(never)]
    fn leaf_hint(&mut self, key: Key, idx: u32) {
        if !self.is_hovered(key) {
            return;
        }
        let Some(tip) = self
            .tree
            .specs
            .get(idx as usize)
            .and_then(|s| s.access.as_deref())
            .and_then(|a| a.description.clone())
        else {
            return;
        };
        self.pause_keeping();
        crate::widgets::leaf_hint(&mut Ui::wrap(self), key, &tip);
        self.resume_keeping();
    }

    /// What every node's spec goes through between the door and the tree,
    /// in this order — one pipeline for a box, a leaf, a stroke and a
    /// fill alike (AR16: five doors ran five subsets of it, and a wedge's
    /// `hover_bg` never painted). The one paint the environment decides
    /// (`accent`): the theme's accent, which is the OS's where the host
    /// reported one, the app's where it pinned one, and kui's otherwise;
    /// before the hover resolution, so a node that
    /// declares both still hovers to what it declared. Then the hover /
    /// pressed / focus background for the node's state, then the eased
    /// values a transition, entrance or keyframes put over the declared
    /// ones.
    #[inline]
    fn prepare_spec(&mut self, key: Key, spec: &mut NodeSpec, placement: Option<Rect>) {
        // A node whose look the frame decides keeps its declared spec
        // while the build may be built again (backlog C138).
        if self.reframe.logging && (spec.transition.is_some() || spec.rules_ref().is_some()) {
            self.reframe_note(key, spec, placement);
        }
        self.prepare_spec_again(key, spec, placement);
    }

    /// [`Self::prepare_spec`]'s pipeline itself, which `Core::reframe`
    /// runs again on the specs it kept.
    #[inline]
    pub(super) fn prepare_spec_again(
        &mut self,
        key: Key,
        spec: &mut NodeSpec,
        placement: Option<Rect>,
    ) {
        if spec.accent && self.has_accent_raw() {
            spec.style.bg = self.theme.accent;
        }
        self.resolve_hover_style(key, spec);
        // The `when` list after the shorthands, which are entries ahead
        // of it (ADR 0069, decision 6), and before the easing, so what an
        // entry sets tweens under the node's transition.
        self.resolve_rules(key, spec);
        self.ease_spec(key, spec);
        if let Some(rect) = placement {
            Self::float_box_for(spec, rect);
        }
    }

    /// The layout of a node placed by its own geometry — a stroke, a fill:
    /// never in layout, a float at `rect` in the
    /// parent's box space sized exactly to it, the declared float's
    /// *anchor* kept and every sizing, clamp and scroll row overridden,
    /// since the box is the shape's own and not a size the view chose or
    /// a tween may lag.
    fn float_box_for(spec: &mut NodeSpec, rect: Rect) {
        let anchor = spec
            .layout
            .float
            .map_or(crate::spec::FloatAnchor::Parent, |f| f.anchor);
        spec.layout.float = Some(crate::spec::FloatConfig {
            anchor,
            offset: crate::spec::Vec2Offset {
                x: rect.x,
                y: rect.y,
            },
            // A stroke drawn in its parent's box is the parent's content,
            // so the parent's clip holds it as it holds a child (F78; ADR
            // 0010 decision 5, as amended by F90 and ADR 0074): never
            // `escape`, whatever the declared float said. A
            // viewport-anchored one leaves regardless
            // (`FloatConfig::clipped_by_parent`).
            escape: false,
            ..crate::spec::FloatConfig::default()
        });
        spec.layout.width = Sizing::Fixed(rect.w);
        spec.layout.height = Sizing::Fixed(rect.h);
        spec.layout.min_w = crate::spec::Min::AUTO;
        spec.layout.max_w = f32::INFINITY;
        spec.layout.min_h = crate::spec::Min::AUTO;
        spec.layout.max_h = f32::INFINITY;
        spec.layout.clip = false;
        spec.layout.scroll_x = false;
        spec.layout.scroll_y = false;
    }

    #[inline]
    pub fn close(&mut self) {
        // The tooltip prop's third effect, for the node being closed: its
        // hint floats below it as its last child while it is hovered. One
        // length check per close for a frame that declared no hints.
        if let Some((depth, _, _)) = self.hints.last()
            && *depth == self.stack.len()
        {
            let (_, key, hint) = self.hints.pop().unwrap();
            if self.hint_shows(key) {
                // The core's own nodes, not the fill's (ADR 0045).
                self.pause_keeping();
                crate::widgets::hover_hint_of(&mut Ui::wrap(self), key, &hint);
                self.resume_keeping();
            }
        }
        if self.stack.len() > 1 {
            // A room kept after the node's last child (backlog C110).
            self.rooms_before_close(self.current());
            if self.keeping() {
                self.keep_op(replay::Op::Close);
            }
            self.stack.pop();
            self.counters.pop();
        }
    }

    /// Whether the box being closed, `key`, floats its hint: while the
    /// pointer is over it or over anything inside it — a child that
    /// tracks the pointer takes the hover, and the hint stayed only over
    /// the box's bare background — unless a hint inside it already
    /// floated, so the innermost `tooltip` under the pointer is the one
    /// shown, as a browser's `title` is (backlog F179). The box's subtree
    /// is every node pushed since it opened, so the descendant test is a
    /// scan of those keys, run only for a box with a hint whose own
    /// region is not the hovered one. A descendant floated against
    /// something other than its parent — the viewport, as a dialog or a
    /// toast is, or another node by key — is placed somewhere else, so
    /// the pointer over it, or over anything in it, is not over the box
    /// (backlog RG160); one floated against its parent, a badge or a
    /// menu below a trigger, still is, as a positioned child is under a
    /// browser's `title`.
    #[cold]
    #[inline(never)]
    fn hint_shows(&self, key: Key) -> bool {
        let at = self.current();
        if self.floated_hint != NIL && self.floated_hint > at {
            return false;
        }
        if self.is_hovered(key) {
            return true;
        }
        // Keyboard focus shows it too, as the pointer does: a bar of a
        // chart reached by the arrows says what it is, where it showed the
        // hint of whatever the pointer had last been left over. Only focus
        // the keyboard put there — a click focuses and hovers at once.
        if self.is_focused(key) && self.focus_visible() {
            return true;
        }
        let Some(h) = self.interaction.hovered() else {
            return false;
        };
        let Some(off) = self.tree.keys[at as usize + 1..]
            .iter()
            .position(|k| *k == h)
        else {
            return false;
        };
        let mut n = at + 1 + off as u32;
        while n != at {
            if self.tree.specs[n as usize]
                .layout
                .float
                .is_some_and(|f| f.anchor != crate::spec::FloatAnchor::Parent)
            {
                return false;
            }
            n = self.tree.parent[n as usize];
        }
        true
    }

    /// Notes that a hint floats at the next node pushed, so every box with
    /// a `tooltip` that encloses it keeps its own down (`hint_shows`). The
    /// hint helpers call it, not their callers: a stock button, toggle or
    /// slider floats its own hint from inside its body, and a box around
    /// one floated a second hint over it until the helper said so
    /// (backlog RG159).
    pub(crate) fn note_floated_hint(&mut self) {
        self.floated_hint = self.tree.len() as u32;
    }

    /// Records the hover hint of the node just opened (the top of the
    /// stack): `close` floats `widgets::hover_hint` below it while it is
    /// hovered. The one place that decides *when* a tooltip shows, so a
    /// binding that parsed the string cannot show it some other way.
    pub fn hint(&mut self, key: Key, text: impl Into<String>) {
        let text = text.into();
        if self.keeping() {
            self.keep_op(replay::Op::Hint {
                key,
                text: text.as_str().into(),
            });
        }
        self.hints.push((self.stack.len(), key, text.into()));
    }

    /// Opens a lazy branch's node (ADR 0069, decisions 13–16) under the
    /// next auto key, and says which branch to build inside it: `render`
    /// when the last layout offered the room it `needs` (or its `query`
    /// held), `fallback` otherwise, and neither on the first frame, before
    /// any layout — the core lays out first, then the runner builds the
    /// frame again ([`Core::rerun_owed`]). Build the branch as the node's
    /// children and end with [`Core::lazy_close`]. The flat door under
    /// `Ui::lazy`, Lua's lazy table, `<Lazy>` and `kui_lazy`.
    pub fn lazy_open(&mut self, spec: crate::rules::LazySpec) -> Option<bool> {
        let key = self.auto_key();
        self.lazy_open_key(key, spec, None, false)
    }

    /// [`Self::lazy_open`] for a binding that took the decision itself,
    /// before the core could be asked — a Node view encodes its tree
    /// before the frame lowers it — with what the last frame's layout
    /// decided ([`Self::hosted_lazy_choices`]): the node is opened as
    /// `built` says, and a disagreement with this frame's layout asks for
    /// the build again as any crossing does. `label` keys it as
    /// `lazy_open_keyed` does.
    pub fn lazy_open_as(
        &mut self,
        label: Option<&str>,
        spec: crate::rules::LazySpec,
        built: Option<bool>,
    ) -> Option<bool> {
        let key = match label {
            Some(l) => self.child_key(l),
            None => self.auto_key(),
        };
        let built = self.lazy_open_key(key, spec, Some(built), false);
        if !self.tree.is_empty() {
            self.lazy_hosted.push(key);
            if let Some(l) = label {
                self.note_label(key, l);
            }
        }
        built
    }

    /// What the last layout decided for each branch opened through
    /// [`Self::lazy_open_as`], in the order the build opened them: what a
    /// Node view reads the next build's choices from, by position.
    pub fn hosted_lazy_choices(&self) -> &[Option<bool>] {
        &self.lazy_hosted_choices
    }

    /// [`Self::lazy_open`] under a label key.
    pub fn lazy_open_keyed(&mut self, label: &str, spec: crate::rules::LazySpec) -> Option<bool> {
        let key = self.child_key(label);
        let built = self.lazy_open_key(key, spec, None, false);
        if !self.tree.is_empty() {
            self.note_label(key, label);
        }
        built
    }

    /// A binding with optional renderers must establish that the chosen
    /// renderer exists before restoring commands from the previous pass.
    #[doc(hidden)]
    pub fn lazy_open_renderer<T, E>(
        &mut self,
        label: Option<&str>,
        spec: crate::rules::LazySpec,
        pick: impl FnOnce(bool) -> Result<Option<T>, E>,
    ) -> Result<Option<T>, E> {
        let key = match label {
            Some(name) => self.child_key(name),
            None => self.auto_key(),
        };
        let built = self.lazy_open_key(key, spec, None, true);
        if let Some(name) = label {
            self.note_label(key, name);
        }
        let selected = match built.map(pick).transpose() {
            Ok(renderer) => renderer.flatten(),
            Err(e) => {
                self.lazy_close();
                return Err(e);
            }
        };
        if self.build_pass == BuildPass::Retry {
            if selected.is_some() {
                self.resume_commands();
            } else {
                self.release_empty_renderer();
            }
        }
        Ok(selected)
    }

    fn lazy_open_key(
        &mut self,
        key: Key,
        mut spec: crate::rules::LazySpec,
        taken: Option<Option<bool>>,
        defer_commands: bool,
    ) -> Option<bool> {
        if self.tree.is_empty() {
            return None;
        }
        if let Some(q) = spec.query.as_mut()
            && q.state_mask != 0
        {
            q.state_mask = 0;
            q.state_want = 0;
            self.diag.raise_once(crate::diag::QUERY_STATE, key, || {
                "this lazy branch's query names a state condition, which was left out: a \
                 hover must not build or drop a subtree — a `when` entry is how a node looks \
                 different while hovered"
                    .into()
            });
        }
        // The parent reads its own size in the axes the branch names, so
        // it is a container there (decision 8).
        let (w, h) = spec.axes();
        let parent = self.current() as usize;
        let pkey = self.tree.keys[parent];
        for (reads, width) in [(w, true), (h, false)] {
            let l = &mut self.tree.specs[parent].layout;
            let sizing = if width { &mut l.width } else { &mut l.height };
            if reads && *sizing == Sizing::Fit {
                *sizing = Sizing::Grow(1.0);
                let axis = if width { "width" } else { "height" };
                self.diag.raise_once(crate::diag::QUERY_ON_FIT, pkey, || {
                    format!(
                        "a lazy branch inside reads this node's {axis}, which comes from its \
                         content (`fit`) and would loop; it takes the room its parent offers \
                         instead, as `grow` would — give it a {axis} that is not `fit`"
                    )
                });
            }
        }
        // Replay checks reads before it re-enters this fill.
        let owner = self.current_placement();
        let built = taken.unwrap_or_else(|| self.lazy_decision(key, owner, &spec));
        self.note_read(|| replay::Read::Lazy(key, owner, Box::new(spec.clone()), built));
        spec.built = built;
        let mut node = NodeSpec::column();
        // The branch takes the room its parent offers in the axes the
        // query reads, as the parent is a container there (backlog F255):
        // a render that wants the room — a `grow` column, a split — gets
        // it, not its content's size. A branch by `needs` keeps its fit,
        // or exactly what it needs once built.
        let queried = spec.query.is_some();
        if queried && w {
            node.layout.width = Sizing::Grow(1.0);
        }
        if queried && h {
            node.layout.height = Sizing::Grow(1.0);
        }
        if built == Some(true)
            && let Some((nw, nh)) = spec.needs
        {
            // At exactly the size it needs, so the decision never feeds
            // back into the room it was taken from.
            if let Some(nw) = nw {
                node.layout.width = Sizing::Fixed(nw);
            }
            if let Some(nh) = nh {
                node.layout.height = Sizing::Fixed(nh);
            }
        }
        if built.is_none() {
            node.hidden = true;
        }
        node.rules_mut().lazy = Some(spec);
        if defer_commands {
            self.open_container(key, node);
        } else {
            self.open_with_key(key, node);
        }
        built
    }

    /// Closes the lazy branch's node [`Self::lazy_open`] opened. A branch
    /// that built nothing — no `fallback`, or none yet — is hidden, so an
    /// empty branch takes no room and no gap.
    pub fn lazy_close(&mut self) {
        if self.stack.len() > 1 {
            let at = self.current() as usize;
            if self.tree.first_child[at] == NIL {
                self.tree.specs[at].hidden = true;
                self.tree.any_hidden = true;
            }
        }
        self.close();
    }

    /// What a lazy branch at `key` decides now, from the last layout's
    /// room: `None` before any layout has offered it any.
    pub(crate) fn lazy_decision(
        &self,
        key: Key,
        owner: Option<Placement>,
        spec: &crate::rules::LazySpec,
    ) -> Option<bool> {
        let memo = self
            .lazy_memo
            .get(&key)
            .filter(|m| self.report_is_recent(m.seen) && m.owner == owner)?;
        let mut held = memo.held;
        Some(spec.decide(memo.room, memo.parent, &self.rule_facts(0), &mut held))
    }

    /// Names the node under `key` `label` for `key_of`: what every keyed
    /// door does after its push, and what a kept fill journals.
    pub(crate) fn note_label(&mut self, key: Key, label: &str) {
        self.key_labels.push(key, label, self.origin, self.label_ns);
        if self.keeping() {
            self.keep_op(replay::Op::Label {
                key,
                label: label.into(),
            });
        }
    }

    /// Opens a node the way a parsed prop list says — under the data
    /// index, the label or the next auto key; taking keyboard focus when
    /// `keyFocus` asked; floating its `tooltip` on `close` while hovered —
    /// with whatever the node holds. The one door for every binding that
    /// lowers props, so the identity match, the focus edge and the hint
    /// are not re-derived per binding per element (they were, eight, five
    /// and four times). A box or a fragment is left open for its children,
    /// and its hint floats as its last child on `close`; a `cells` grid, a
    /// `line`, a `polygon` and a `path` are leaves, and theirs floats
    /// beside the leaf, anchored to it (`PropsOut::for_leaf`, backlog
    /// RG113). Returns the key.
    pub fn open_from(&mut self, props: PropsOut, content: Content<'_>) -> Key {
        // An `svg` is a box the core fills and closes: its hint floats as
        // a box's does, from inside it, so it is not a leaf here.
        let leaf = !matches!(
            content,
            Content::Box | Content::Fragment(..) | Content::Svg(..)
        );
        let props = if leaf { props.for_leaf() } else { props };
        let PropsOut {
            spec,
            style,
            key: label,
            index,
            row_count,
            key_focus,
            tooltip,
            window_events,
            ..
        } = props;
        let identity = match (index, &label) {
            (Some(i), _) => Identity::Index(i),
            (None, Some(label)) => Identity::Label(label),
            (None, None) => Identity::Auto,
        };
        let key = match identity {
            Identity::Auto => self.auto_key(),
            Identity::Label(l) => self.child_key(l),
            Identity::Index(i) => self.child_key_indexed(i),
        };
        if window_events.is_some() {
            self.warn(crate::diag::window_events_off_root(key));
        }
        let at = self.tree.len() as u32;
        // The svg takes its hint into the box it closes itself.
        let mut tooltip = tooltip;
        match content {
            Content::Box => self.open_with_key(key, spec),
            Content::Fragment(frag, params) => self.fragment_with_key(key, frag, params, spec),
            Content::Canvas(layers) => self.canvas_with_key(key, layers.into(), spec),
            Content::Cells(grid) => self.cells_at(key, grid, spec),
            Content::Line(points, stroke) => self.line_with_key(key, points, &stroke, spec),
            Content::Polygon(points) => self.polygon_with_key(key, points, spec),
            Content::Path(ops, rule, stroke, turn) => {
                self.path_with_key(key, ops, rule, stroke, turn, spec)
            }
            Content::PathD(d, rule, stroke, turn) => {
                self.path_node_d(key, d, rule, stroke, turn, spec)
            }
            Content::PathFlat(floats, rule, stroke, turn) => {
                self.path_node_flat(key, floats, rule, stroke, turn, spec)
            }
            Content::Svg(src, mode, fit) => {
                let opts = super::SvgOpts {
                    mode,
                    fit,
                    color: style.color,
                };
                self.svg_with_key(key, src, opts, spec, tooltip.take())
            }
        }
        // Bookkeeping for the node that was actually pushed: the label
        // `key_of` resolves through, or the data index a selection inside
        // a virtual row is ordered by when the row is not built (ADR 0017).
        if self.tree.len() as u32 > at {
            // A departing sibling may have inserted a room before this
            // node. An SVG may also have pushed children after it.
            let mut at = at;
            if matches!(identity, Identity::Index(_)) || row_count.is_some() {
                while self.tree.keys[at as usize] != key && at + 1 < self.tree.len() as u32 {
                    at += 1;
                }
            }
            match identity {
                Identity::Label(l) => self.note_label(key, l),
                Identity::Index(i) => {
                    self.tree.indexed.push((at, i));
                    if self.keeping() {
                        self.keep_op(replay::Op::Indexed(i));
                    }
                }
                Identity::Auto => {}
            }
            if let Some(n) = row_count {
                self.tree.row_counts.push((at, n));
                if self.keeping() {
                    self.keep_op(replay::Op::RowCount(n));
                }
            }
        }
        if key_focus {
            self.set_key_focus(Some(key));
        }
        // A leaf's hint was asked of its door by `for_leaf`, above.
        if let Some(hint) = tooltip
            && !leaf
        {
            self.hint(key, hint);
        }
        key
    }

    /// The root the way a parsed prop list says: its title, whether it
    /// wants the window on top, its keyboard secure, its Option keys as
    /// Alt or its input method off, the windows it declares, the messages
    /// its window's events arrive as, its spec, and keyboard focus on it
    /// when asked — what a binding's root op does, once.
    pub fn configure_root_from(&mut self, props: PropsOut) {
        if let Some(title) = &props.title {
            self.set_window_title(title);
        }
        if props.always_on_top {
            self.set_always_on_top(true);
        }
        if props.secure_input {
            self.set_secure_input(true);
        }
        if props.option_as_alt != crate::OptionAsAlt::None {
            self.set_option_as_alt(props.option_as_alt);
        }
        if props.ime_off {
            self.set_ime_off(true);
        }
        for (name, cfg, lifecycle) in props.windows {
            self.declare_window_with(&name, cfg, lifecycle);
        }
        if let Some(events) = props.window_events {
            self.set_window_events(events);
        }
        self.configure_root(props.spec);
        if props.key_focus {
            let root = self.root_key();
            self.set_key_focus(Some(root));
        }
    }

    /// The colour a text that names none takes, opened under the node at
    /// the top of the stack: the nearest `text_color` on it or above it —
    /// as the rules that hold this frame set it, a node's `when` having
    /// resolved as it opened — else the theme's foreground (backlog C130).
    /// One flag read in a frame where nothing declares one.
    #[inline]
    pub(crate) fn inherited_text_color(&self) -> crate::color::Color {
        if self.tree.any_text_color && !self.tree.is_empty() {
            let mut n = self.current();
            loop {
                if let Some(c) = self.tree.specs[n as usize].interact().text_color {
                    return c;
                }
                match self.tree.parent[n as usize] {
                    crate::tree::NIL => break,
                    p => n = p,
                }
            }
        }
        self.theme.fg
    }

    pub fn text_node(&mut self, content: &str, style: TextStyle) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.auto_key();
        if self.keeping() {
            self.keep_text(key, content, style);
        }
        self.text_with_key(key, content, style);
    }

    /// [`Self::text_node`] under a key the caller derived.
    pub(crate) fn text_with_key(&mut self, key: Key, content: &str, style: TextStyle) {
        if self.tree.is_empty() {
            return;
        }
        // A style that named no colour takes the nearest `text_color`
        // above it (backlog C130), else the theme's foreground, here, at
        // the one door text comes through, so the shaping cache, the
        // display list and every binding downstream see a real colour
        // (ADR 0019).
        let style = style.or_fg(self.inherited_text_color());
        let tid = {
            let sess = &mut *self.session.state();
            self.text
                .add(content, &style, &sess.resources, &mut sess.fonts)
        };
        let parent = self.current();
        self.rooms_before_push(parent, key);
        self.tree.push(
            parent,
            key,
            self.origin,
            NodeSpec::default(),
            NodeContent::Text(tid),
        );
    }

    /// A cell grid as one leaf node, sized `cols × cell_w` by `rows ×
    /// cell_h`. `spec` is the node's:
    /// an `on_key` makes it the terminal's sink, an `on_click` / `on_drag`
    /// carry `cell: {row, col}` on their events.
    pub fn cells(&mut self, grid: &crate::cells::CellGrid<'_>, spec: NodeSpec) {
        let key = self.auto_key();
        self.cells_at(key, grid, spec);
    }

    /// [`Self::cells`] under a declared key.
    pub fn cells_keyed(&mut self, label: &str, grid: &crate::cells::CellGrid<'_>, spec: NodeSpec) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.child_key(label);
        self.cells_at(key, grid, spec);
        // Like every other keyed door: the label after the node, so a
        // frame with no root records no name (AR16).
        self.note_label(key, label);
    }

    /// [`Self::cells`] under a data index; see [`Self::open_indexed`].
    pub fn cells_indexed(&mut self, i: u64, grid: &crate::cells::CellGrid<'_>, spec: NodeSpec) {
        let key = self.child_key_indexed(i);
        self.cells_at(key, grid, spec);
    }

    fn cells_at(&mut self, key: Key, grid: &crate::cells::CellGrid<'_>, mut spec: NodeSpec) {
        if self.tree.is_empty() {
            return;
        }
        // The node's box is a box like any leaf's: its `hoverBg` lights
        // and its `transition` tweens the bg, the opacity, the size. The
        // cells inside it are a picture the app redraws, and nothing here
        // touches them (AR5).
        // A grid is a picture the app redraws, not a spec to journal.
        self.taint_kept("it drew a cells grid");
        self.prepare_spec(key, &mut spec, None);
        let (rows, cols) = crate::cells::bounded(grid.rows, grid.cols);
        if (rows, cols) != (grid.rows, grid.cols) {
            self.warn(crate::diag::cells_too_large(
                key,
                (grid.rows, grid.cols),
                (rows, cols),
            ));
        }
        let grid = &crate::cells::CellGrid {
            rows,
            cols,
            ..*grid
        };
        let cid = self.cells.add(key, grid);
        self.push_leaf(key, spec, NodeContent::Cells(cid));
    }

    /// An editable text node. State (buffer, cursor, selection) is retained
    /// by key across frames; edits arrive via `handle_input` and come back to
    /// the host as the `change`/`submit`/`cancel`/`boundary` messages
    /// `spec` declares rows for. Read with `edit_text`.
    /// `initial` is the text a new editor starts from, its seed; with
    /// [`EditOptions::value`] set it is the editor's value instead, which
    /// the editor is brought to on every frame it differs.
    pub fn text_edit(
        &mut self,
        label: &str,
        initial: &str,
        opts: &EditOptions,
        mut spec: NodeSpec,
    ) -> Key {
        if self.tree.is_empty() {
            return Key::ROOT;
        }
        let key = self.child_key(label);
        if self.keeping() {
            self.keep_op(replay::Op::Edit {
                key,
                label: label.into(),
                initial: initial.into(),
                opts: Box::new(opts.clone()),
                spec: Box::new(replay::KeptSpec::new(&spec)),
            });
        }
        // A value with nowhere to hear the edits it would follow reverts
        // every keystroke (ADR 0047, decision 8).
        if opts.value && spec.events().on_change().is_none() {
            self.warn(crate::diag::edit_value_without_handler(key, label));
        }
        self.prepare_spec(key, &mut spec, None);
        // The same stamp the two text funnels make: an editor that named
        // no text colour and no selection tint takes the theme's, so a
        // field and a label beside it agree on both (ADR 0019).
        let opts = &EditOptions {
            style: opts.style.or_fg(self.theme.fg),
            accent: Some(opts.accent.unwrap_or(self.theme.selection)),
            ..opts.clone()
        };
        {
            let origin = self.origin;
            let scale = self.scale;
            let sess = &mut *self.session.state();
            // A `set_edit_text` by label, held for the frame that would
            // declare the name (backlog F32): claimed here, where the
            // label and its key are both in hand, and before `declare`,
            // which is what turns it into this key's seed.
            self.edit
                .claim_label(key, label, &mut sess.fonts, &sess.resources);
            self.edit.declare(
                key,
                initial,
                opts,
                origin,
                scale,
                &mut sess.fonts,
                &sess.resources,
            );
        }
        // Autofocus takes the keyboard only while nothing holds it — never
        // from a control Tab landed on — and only on the frame the editor
        // starts being declared (`docs/adr/0022`, decision 9): asked every
        // frame, it would take focus straight back from every blur, and an
        // app with an autofocus field could never have nothing focused.
        if opts.autofocus {
            self.autofocus.push(key);
            if self.key_focus().is_none() && !spec.disabled && !self.autofocus_last.contains(&key) {
                self.focus_on_declaration(key);
            }
        }
        self.push_leaf(key, spec, NodeContent::Edit(key));
        // A leaf keyed by its label, like `open_keyed`: `key_of` must find
        // the editor an app wants to focus by name. Not journaled: the
        // `Edit` op names its label, and a replay comes back through here.
        self.key_labels.push(key, label, self.origin, self.label_ns);
        key
    }

    /// A registered image (see `Resources::add_image`). Fit sizing takes
    /// the image's pixel dimensions as logical px; a Fit height against a
    /// resolved width preserves the aspect ratio. `style.radius` rounds the
    /// corners. Linear sampling, stretched to the box: [`Self::image_node_with`]
    /// takes the two rows that say otherwise.
    pub fn image_node(&mut self, id: crate::resources::ImageId, spec: NodeSpec) {
        self.image_node_with(id, crate::resources::ImageOpts::default(), spec);
    }

    /// [`Self::image_node`] with its `sampling` and `fit` rows: how texels are
    /// read between pixels, and how the pixels
    /// meet a box of another aspect. The box — its layout, hit region and
    /// access rect — is the same in every mode.
    pub fn image_node_with(
        &mut self,
        id: crate::resources::ImageId,
        opts: crate::resources::ImageOpts,
        spec: NodeSpec,
    ) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.auto_key();
        if self.keeping() {
            self.keep_op(replay::Op::Image {
                key,
                id,
                opts,
                spec: Box::new(replay::KeptSpec::new(&spec)),
            });
        }
        self.image_with_key(key, id, opts, spec);
    }

    /// [`Self::image_node_with`] under a key the caller derived.
    pub(crate) fn image_with_key(
        &mut self,
        key: Key,
        id: crate::resources::ImageId,
        opts: crate::resources::ImageOpts,
        mut spec: NodeSpec,
    ) {
        if self.tree.is_empty() {
            return;
        }
        self.prepare_spec(key, &mut spec, None);
        self.push_leaf(key, spec, NodeContent::Image(id, opts));
    }

    pub(crate) fn canvas_with_key(
        &mut self,
        key: Key,
        layers: crate::canvas::Layers,
        mut spec: NodeSpec,
    ) {
        if self.tree.is_empty() {
            return;
        }
        if self.keeping() {
            self.keep_op(replay::Op::Canvas {
                key,
                layers: layers.clone(),
                spec: Box::new(replay::KeptSpec::new(&spec)),
            });
        }
        self.prepare_spec(key, &mut spec, None);
        let index = self.tree.canvases.len() as u32;
        self.tree.canvases.push(layers);
        self.push_leaf(key, spec, NodeContent::Canvas(index));
    }

    /// A box a registered WGSL function paints.
    ///
    /// An ordinary node in every other respect: it lays out where it is
    /// declared, sizes from `spec`, rounds by `radius`, clips, fades with
    /// its subtree's opacity, takes input like any box, and may hold
    /// children — which paint over it, so a gradient card is a `fragment`
    /// with a title and buttons inside it.
    ///
    /// It has **no intrinsic size**: unlike an image there is nothing to
    /// measure, so a fragment with no `width` / `height` / `fill` is zero
    /// by zero and draws nothing. Size it.
    ///
    /// `params` is up to sixteen numbers, positional, zero-padded, read by
    /// the shader as four `vec4<f32>`; more than sixteen are dropped with
    /// a `fragment-params-truncated` warning. A handle that is not live in
    /// this session draws nothing, as every resource kind does — and so
    /// does one whose `image` (`FragmentId::with_image`) is not, which is
    /// the removal order: the image goes, the fragment reading it draws
    /// the fallback, and the handle it kept is a `foreign-resource` miss
    /// like any other.
    pub fn fragment_node(
        &mut self,
        frag: impl Into<crate::fragment::FragmentRef>,
        params: &[f32],
        spec: NodeSpec,
    ) -> Key {
        let key = self.open_fragment(frag, params, spec);
        self.close();
        key
    }

    /// Opens a fragment as a parent: its children paint over it, which is
    /// what a gradient card with a title and buttons in it is. Balance it
    /// with [`Self::close`], or use `Ui::fragment_with`.
    pub fn open_fragment(
        &mut self,
        frag: impl Into<crate::fragment::FragmentRef>,
        params: &[f32],
        spec: NodeSpec,
    ) -> Key {
        if self.tree.is_empty() {
            return Key::ROOT;
        }
        let key = self.auto_key();
        self.fragment_with_key(key, frag.into(), params, spec);
        key
    }

    /// [`Self::fragment_node`] under a label key, for a fragment that
    /// transitions or exits and needs a stable identity across frames.
    pub fn fragment_node_keyed(
        &mut self,
        label: &str,
        frag: impl Into<crate::fragment::FragmentRef>,
        params: &[f32],
        spec: NodeSpec,
    ) -> Key {
        let key = self.open_fragment_keyed(label, frag, params, spec);
        self.close();
        key
    }

    /// [`Self::open_fragment`] under a label key.
    pub fn open_fragment_keyed(
        &mut self,
        label: &str,
        frag: impl Into<crate::fragment::FragmentRef>,
        params: &[f32],
        spec: NodeSpec,
    ) -> Key {
        if self.tree.is_empty() {
            return Key::ROOT;
        }
        let key = self.child_key(label);
        self.fragment_with_key(key, frag.into(), params, spec);
        self.note_label(key, label);
        key
    }

    /// [`Self::open_fragment`] under a data index; see [`Self::open_indexed`].
    pub fn open_fragment_indexed(
        &mut self,
        i: u64,
        frag: impl Into<crate::fragment::FragmentRef>,
        params: &[f32],
        spec: NodeSpec,
    ) -> Key {
        if self.tree.is_empty() {
            return Key::ROOT;
        }
        let key = self.child_key_indexed(i);
        self.fragment_with_key(key, frag.into(), params, spec);
        key
    }

    pub(crate) fn fragment_with_key(
        &mut self,
        key: Key,
        frag: crate::fragment::FragmentRef,
        params: &[f32],
        spec: NodeSpec,
    ) {
        if self.keeping() {
            self.keep_op(replay::Op::Fragment {
                key,
                frag,
                params: params.to_vec(),
                spec: Box::new(replay::KeptSpec::new(&spec)),
            });
        }
        let (params, dropped) = crate::fragment::params_of(params);
        if dropped > 0 {
            self.diag.raise(Warning {
                code: crate::diag::FRAGMENT_PARAMS_TRUNCATED,
                key,
                message: format!(
                    "a fragment takes sixteen params and {} were declared, so the last {dropped}                      were dropped; pack what the shader needs into the sixteen it has",
                    params.len() + dropped
                ),
            });
        }
        let draw = self.fragments.push(crate::fragment::Draw {
            id: frag.id,
            image: frag.image,
            params,
        });
        self.open_content(key, spec, NodeContent::Fragment(draw));
    }

    /// A stroke through `points` in the parent's box space: one round-capped
    /// segment for two points, a polyline for more, a smooth curve through
    /// them with [`Stroke::curve`].
    ///
    /// Never in layout. The node is a float sized to the stroke's padded
    /// bounding box, so it takes no room in a row or column, and `spec`'s
    /// sizing, clamps, padding, gap and alignment are ignored. What `spec`
    /// carries that matters: `transition` (the colour eases — it rides in
    /// the `bg` slot — and `slide`, `enter` and `exit` offsets move the
    /// float), `opacity`, `on_layout` (reports the bounding box), a
    /// declared `float` whose *anchor* is kept (`FloatAnchor::Viewport`
    /// reads the points in viewport space), and `role` / `label`, which are
    /// honoured like any node's; without them a line has no access row —
    /// unless it takes input, when it derives one as a box would. Input
    /// is hit by *shape*: a press within half the stroke's
    /// width of any piece (at least `MIN_STROKE_GRAB` wide) hits it, and
    /// a press elsewhere in its box falls through to what is under it.
    /// Fewer than two points draw nothing.
    ///
    /// Consecutive segments overlap at their round caps, which is the
    /// join: exact for an opaque stroke, and a translucent one
    /// double-blends there, the way a faded subtree shows its seams.
    pub fn line_node(&mut self, points: &[Vec2], stroke: Stroke, spec: NodeSpec) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.auto_key();
        self.line_with_key(key, points, &stroke, spec);
    }

    /// [`Self::line_node`] under a label key, for a stroke that transitions
    /// or exits and needs a stable identity across frames.
    pub fn line_node_keyed(
        &mut self,
        label: &str,
        points: &[Vec2],
        stroke: Stroke,
        spec: NodeSpec,
    ) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.child_key(label);
        self.line_with_key(key, points, &stroke, spec);
        // Like every other keyed door: the label `key_of` resolves through.
        self.note_label(key, label);
    }

    /// [`Self::line_node`] under a data index; see [`Self::open_indexed`].
    pub fn line_node_indexed(&mut self, i: u64, points: &[Vec2], stroke: Stroke, spec: NodeSpec) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.child_key_indexed(i);
        self.line_with_key(key, points, &stroke, spec);
    }

    /// The stroke is lent from here down: at 44 bytes with its dash it
    /// is passed in memory, and a copy at each call of the chain was
    /// most of what a solid line cost over alpha.36's (backlog C52).
    pub(crate) fn line_with_key(
        &mut self,
        key: Key,
        points: &[Vec2],
        stroke: &Stroke,
        mut spec: NodeSpec,
    ) {
        let Some((id, rect)) = self.lines.push(points, stroke) else {
            return;
        };
        if self.keeping() {
            self.keep_op(replay::Op::Line {
                key,
                points: points.to_vec(),
                stroke: *stroke,
                spec: Box::new(replay::KeptSpec::new(&spec)),
            });
        }
        // The stroke colour rides in the slot backgrounds tween through, so
        // `transition`, `enter` and `exit` reach it with no slot of its own;
        // nothing else of the box vocabulary applies to a stroke.
        spec.style.bg = stroke.color;
        spec.style.border_w = 0.0;
        spec.style.border_color = Color::TRANSPARENT;
        spec.style.shadow = crate::spec::Shadow::default();
        // The same pipeline as a box's, so a stroke's `hover_bg` is the
        // colour it takes under the pointer and `accent` is honoured.
        self.prepare_spec(key, &mut spec, Some(rect));
        self.push_leaf(key, spec, NodeContent::Line(id));
    }

    /// A filled polygon through `points` in the parent's box space:
    /// up to
    /// eight vertices, the fill in `spec`'s `bg`, painted by the stock
    /// polygon fragment the core registers itself.
    ///
    /// Placed exactly as a line is: never in
    /// layout, a float sized to the points' bounding box inflated by a
    /// logical pixel for the edge ramp, so it takes no room in a row or
    /// column and `spec`'s sizing, clamps, padding, gap and alignment are
    /// ignored. `transition` eases the fill through the `bg` slot, and
    /// `slide`, `enter` and `exit` move the float; a declared `float`
    /// keeps its *anchor*; `role` and `label` are honoured, and without
    /// them a polygon has no access row unless it takes input, when it
    /// derives one as a box would (a clickable wedge is a button). Input
    /// is hit by *shape*: a press inside the outline hits it,
    /// one in its box but outside the outline falls through to what is
    /// under. Fewer than three points draw nothing; a ninth and later are
    /// dropped with `polygon-points-truncated`. The outline may be
    /// concave; a self-intersecting one fills even-odd, its overlaps
    /// unfilled.
    pub fn polygon_node(&mut self, points: &[Vec2], spec: NodeSpec) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.auto_key();
        self.polygon_with_key(key, points, spec);
    }

    /// [`Self::polygon_node`] under a label key.
    pub fn polygon_node_keyed(&mut self, label: &str, points: &[Vec2], spec: NodeSpec) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.child_key(label);
        self.polygon_with_key(key, points, spec);
        self.note_label(key, label);
    }

    /// [`Self::polygon_node`] under a data index; see [`Self::open_indexed`].
    pub fn polygon_node_indexed(&mut self, i: u64, points: &[Vec2], spec: NodeSpec) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.child_key_indexed(i);
        self.polygon_with_key(key, points, spec);
    }

    /// The stock polygon fragment's handle, registered on first use and
    /// again after `remove_fragment` forgot it.
    fn stock_polygon(&mut self) -> crate::resources::FragmentId {
        if let Some(id) = self.stock_polygon {
            return id;
        }
        let id = self
            .session
            .state()
            .resources
            .add_builtin_fragment(crate::fragment::Builtin::Polygon);
        self.stock_polygon = Some(id);
        id
    }

    pub(crate) fn polygon_with_key(&mut self, key: Key, points: &[Vec2], mut spec: NodeSpec) {
        if points.len() < 3 {
            return;
        }
        if self.keeping() {
            self.keep_op(replay::Op::Polygon {
                key,
                points: points.to_vec(),
                spec: Box::new(replay::KeptSpec::new(&spec)),
            });
        }
        if points.len() > crate::fragment::POLYGON_MAX_POINTS {
            self.diag.raise(Warning {
                code: crate::diag::POLYGON_POINTS_TRUNCATED,
                key,
                message: format!(
                    "a polygon takes {} points and {} were declared, so the last {} were \
                     dropped; split it in two",
                    crate::fragment::POLYGON_MAX_POINTS,
                    points.len(),
                    points.len() - crate::fragment::POLYGON_MAX_POINTS
                ),
            });
        }
        let points = &points[..points.len().min(crate::fragment::POLYGON_MAX_POINTS)];
        let id = self.stock_polygon();
        let (rect, params) = crate::fragment::polygon_geometry(points);
        let draw = self.fragments.push(crate::fragment::Draw {
            id,
            image: None,
            params,
        });
        // The fill rides in `bg`, which `transition`, `enter` and `exit`
        // already ease — and which `hover_bg` and `accent` swap, through
        // the same pipeline as a box's; nothing else of the box vocabulary
        // applies.
        spec.style.border_w = 0.0;
        spec.style.border_color = Color::TRANSPARENT;
        spec.style.shadow = crate::spec::Shadow::default();
        self.prepare_spec(key, &mut spec, Some(rect));
        self.push_leaf(key, spec, NodeContent::Polygon(draw));
    }

    /// A path — any outline, SVG's `d` — filled with `spec`'s `bg` by the
    /// path's rule and stroked by its stroke if it has one
    /// (`docs/adr/0040-a-path-is-a-mask-in-the-atlas.md`).
    ///
    /// Placed exactly as a line is: never in layout, a float sized to the
    /// outline's bounding box two logical pixels out (and half the stroke's
    /// width further), so it takes no room in a row or column and
    /// `spec`'s sizing, clamps, padding, gap and alignment are ignored.
    /// `transition` eases the fill through the `bg` slot, and `slide`,
    /// `enter` and `exit` move the float; a declared `float` keeps its
    /// *anchor*; `role` and `label` are honoured, and without them a path
    /// has no access row unless it takes input, when it derives one as a
    /// box would. Input is hit by *shape*: a press inside the outline by
    /// the fill rule hits it, one in its box past the outline falls
    /// through to what is under. A path with no outline draws nothing.
    ///
    /// The outline is rasterized once per shape, scale and quarter-pixel
    /// position into the glyph atlas and drawn as a glyph-mask quad; the
    /// fill bleeds half a pixel so two paths sharing an edge meet without
    /// the background showing through. A path whose ops change twice within
    /// a few frames, or whose mask is a quarter of the biggest atlas page or
    /// more, draws from a texture of its own instead.
    pub fn path_node(&mut self, path: &crate::path::Path, spec: NodeSpec) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.auto_key();
        self.path_with_key(
            key,
            path.ops(),
            path.rule(),
            path.stroke(),
            path.turn(),
            spec,
        );
    }

    /// [`Self::path_node`] under a label key.
    pub fn path_node_keyed(&mut self, label: &str, path: &crate::path::Path, spec: NodeSpec) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.child_key(label);
        self.path_with_key(
            key,
            path.ops(),
            path.rule(),
            path.stroke(),
            path.turn(),
            spec,
        );
        self.note_label(key, label);
    }

    /// [`Self::path_node`] under a data index; see [`Self::open_indexed`].
    pub fn path_node_indexed(&mut self, i: u64, path: &crate::path::Path, spec: NodeSpec) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.child_key_indexed(i);
        self.path_with_key(
            key,
            path.ops(),
            path.rule(),
            path.stroke(),
            path.turn(),
            spec,
        );
    }

    /// SVG path data to a [`crate::path::Path`], through the one parser
    /// every binding's `d` goes through (`Path::parse`, reached here as
    /// the door the C API's `kui_path_parse` is). `Err` names the byte.
    pub fn parse_path(&self, d: &str) -> Result<crate::path::Path, crate::path::PathError> {
        crate::path::Path::parse(d)
    }

    /// [`Self::path_node`] from SVG path data, parsed by the one parser
    /// every binding goes through; data that does not parse raises
    /// `path-malformed` under the node's key and draws nothing.
    pub fn path_d_node(
        &mut self,
        d: &str,
        rule: crate::path::FillRule,
        stroke: Option<Stroke>,
        turn: Option<crate::path::Turn>,
        spec: NodeSpec,
    ) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.auto_key();
        self.path_node_d(key, d, rule, stroke, turn, spec);
    }

    /// [`Self::path_d_node`] under a label key.
    pub fn path_d_node_keyed(
        &mut self,
        label: &str,
        d: &str,
        rule: crate::path::FillRule,
        stroke: Option<Stroke>,
        turn: Option<crate::path::Turn>,
        spec: NodeSpec,
    ) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.child_key(label);
        self.path_node_d(key, d, rule, stroke, turn, spec);
        self.note_label(key, label);
    }

    /// [`Self::path_d_node`] under a key the caller derived.
    pub fn path_node_d(
        &mut self,
        key: Key,
        d: &str,
        rule: crate::path::FillRule,
        stroke: Option<Stroke>,
        turn: Option<crate::path::Turn>,
        spec: NodeSpec,
    ) {
        // The string a key declared last frame is the string it declares
        // this frame, nearly always: its ops are kept, and the parse is
        // paid when the string changes.
        let hash = crate::key::hash_bulk(d.as_bytes());
        let kept = self
            .path_parsed
            .remove(&key)
            .filter(|p| p.hash == hash && p.len == d.len());
        let ops = match kept {
            Some(p) => p.ops,
            None => match crate::path::Path::parse(d) {
                Ok(path) => path.into_ops(),
                Err(e) => {
                    self.diag.raise(Warning {
                        code: crate::diag::PATH_MALFORMED,
                        key,
                        message: format!("the path's `d` did not parse: expected {e}"),
                    });
                    return;
                }
            },
        };
        self.path_with_key(key, &ops, rule, stroke, turn, spec);
        self.path_parsed.insert(
            key,
            crate::path::Parsed {
                hash,
                len: d.len(),
                seen: self.frame_no,
                ops,
            },
        );
    }

    /// [`Self::path_node`] from the flat op form — a code, then its
    /// operands, per op, as `Path::to_floats` writes it and a binding's
    /// wire carries it. Floats that are not the form (a code that is not
    /// one, an op cut short) raise `path-malformed` under the node's key
    /// and draw nothing: one answer in every binding, where it was an
    /// error in one and silence in two (RG112).
    pub fn path_flat_node(
        &mut self,
        floats: &[f32],
        rule: crate::path::FillRule,
        stroke: Option<Stroke>,
        turn: Option<crate::path::Turn>,
        spec: NodeSpec,
    ) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.auto_key();
        self.path_node_flat(key, floats, rule, stroke, turn, spec);
    }

    /// [`Self::path_flat_node`] under a label key.
    pub fn path_flat_node_keyed(
        &mut self,
        label: &str,
        floats: &[f32],
        rule: crate::path::FillRule,
        stroke: Option<Stroke>,
        turn: Option<crate::path::Turn>,
        spec: NodeSpec,
    ) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.child_key(label);
        self.path_node_flat(key, floats, rule, stroke, turn, spec);
        self.note_label(key, label);
    }

    /// [`Self::path_flat_node`] under a key the caller derived.
    pub fn path_node_flat(
        &mut self,
        key: Key,
        floats: &[f32],
        rule: crate::path::FillRule,
        stroke: Option<Stroke>,
        turn: Option<crate::path::Turn>,
        spec: NodeSpec,
    ) {
        match crate::path::Path::from_floats(floats) {
            Ok(path) => self.path_with_key(key, path.ops(), rule, stroke, turn, spec),
            Err(e) => self.diag.raise(Warning {
                code: crate::diag::PATH_MALFORMED,
                key,
                message: format!(
                    "the path's ops are not the flat form: expected {} at float {}",
                    e.what, e.at
                ),
            }),
        }
    }

    pub(crate) fn path_with_key(
        &mut self,
        key: Key,
        ops: &[crate::path::PathOp],
        rule: crate::path::FillRule,
        stroke: Option<Stroke>,
        turn: Option<crate::path::Turn>,
        mut spec: NodeSpec,
    ) {
        // A number that is not one - `1e99` in `d` is an infinity, a
        // chart's 0/0 a NaN - has no outline to draw: the bounds would
        // drop it and the rasterizer would not.
        // The same for its turn, which the box does not depend on and so
        // could not catch.
        let turn_ok = turn.is_none_or(|t| {
            t.turns.is_finite() && t.pivot.is_none_or(|p| p.x.is_finite() && p.y.is_finite())
        });
        if !turn_ok || !ops.iter().all(crate::path::PathOp::is_finite) {
            self.diag.raise(Warning {
                code: crate::diag::PATH_MALFORMED,
                key,
                message: "the path holds a number that is not finite (a NaN or an \
                          infinity), among its coordinates or in its turn"
                    .into(),
            });
            return;
        }
        let stroke_w = stroke.map_or(0.0, |s| s.width.max(0.0));
        let dash = stroke.and_then(|s| s.dash.cut(stroke_w));
        let Some((id, rect)) = self.paths.push(ops, rule, stroke_w, dash, turn) else {
            return;
        };
        if self.keeping() {
            self.keep_op(replay::Op::Path {
                key,
                ops: ops.to_vec(),
                rule,
                stroke,
                turn,
                spec: Box::new(replay::KeptSpec::new(&spec)),
            });
        }
        // The mask is the box at the frame's scale; past what a texture
        // can hold it draws nothing, and says so once per key. A box
        // that is not finite - a coordinate past what an f32 holds, a NaN
        // among the ops or in the turn - is past it too: `max` drops a
        // NaN, so the side alone would let one through.
        let side = (rect.w.max(rect.h) * self.scale).ceil();
        let finite = [rect.x, rect.y, rect.w, rect.h]
            .iter()
            .all(|v| v.is_finite());
        if !finite || side + 2.0 > crate::path::MAX_MASK_SIDE as f32 {
            self.diag.raise(Warning {
                code: crate::diag::PATH_TOO_LARGE,
                key,
                message: format!(
                    "the path's mask would be {side} px on a side at this scale, and a \
                     texture holds {} at most; draw it smaller, or as several paths",
                    crate::path::MAX_MASK_SIDE
                ),
            });
            return;
        }
        // A key whose ops changed twice within a few frames is animating:
        // its masks go to a texture of their own rather than churning the
        // atlas (ADR 0040, decision 8). One change is a new shape and a
        // new slot.
        // A pattern that moves - a marquee's marching ants - is a shape
        // that moves: each offset is a mask of its own.
        let hash = self.paths.run(id).0.hash ^ dash.map_or(0, |d| d.hash());
        let now = self.frame_no;
        let motion = match self.path_motion.get(&key) {
            Some(&m) if m.hash != hash => crate::path::Motion {
                hash,
                seen: now,
                changed: now,
                animating: m.animating
                    || (m.changed != 0 && now - m.changed <= crate::path::ANIMATING_WINDOW),
            },
            // Still for long enough, it is a shape again and goes back
            // to the atlas: the latch is for what moves, and a key from
            // the tree position whose siblings came and went would
            // otherwise hold a texture of its own for good (RG112).
            Some(&m) => crate::path::Motion {
                seen: now,
                animating: m.animating && now - m.changed <= crate::path::SETTLED_AFTER,
                ..m
            },
            None => crate::path::Motion {
                hash,
                seen: now,
                changed: 0,
                animating: false,
            },
        };
        if motion.animating {
            self.paths.set_animating(id);
        }
        self.path_motion.insert(key, motion);
        // The fill rides in `bg`, which `transition`, `enter` and `exit`
        // ease and `hover_bg` and `accent` swap; the stroke rides in the
        // border slots, which is what a border is to a box.
        spec.style.border_w = stroke_w;
        spec.style.border_color = stroke.map_or(Color::TRANSPARENT, |s| s.color);
        spec.style.shadow = crate::spec::Shadow::default();
        self.prepare_spec(key, &mut spec, Some(rect));
        self.push_leaf(key, spec, NodeContent::Path(id));
    }

    /// A paragraph of styled spans, shaped and wrapped as one flow.
    pub fn rich_text_node(&mut self, spans: &[Span<'_>], base: TextStyle) {
        if self.tree.is_empty() {
            return;
        }
        let key = self.auto_key();
        if self.keeping() {
            self.keep_rich(key, spans, base);
        }
        self.rich_text_with_key(key, spans, base);
    }

    /// [`Self::rich_text_node`] under a key the caller derived.
    pub(crate) fn rich_text_with_key(&mut self, key: Key, spans: &[Span<'_>], base: TextStyle) {
        if self.tree.is_empty() {
            return;
        }
        // The paragraph's own colour, which each span falls back to.
        let base = base.or_fg(self.inherited_text_color());
        let tid = {
            let sess = &mut *self.session.state();
            self.text
                .add_rich(spans, &base, &sess.resources, &mut sess.fonts)
        };
        let parent = self.current();
        self.rooms_before_push(parent, key);
        self.tree.push(
            parent,
            key,
            self.origin,
            NodeSpec::default(),
            NodeContent::Text(tid),
        );
    }
}
