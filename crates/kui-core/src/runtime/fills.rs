//! Slots on the core's side:
//! declaring one (`begin_slot`), and the bounded, namespaced fill an
//! extension draws into (`fill`). The loop over extensions is
//! `crate::slot`'s; what is here is what only the core can do, because
//! it owns the node stack and the keys.

use super::*;
use crate::slot::{Children, Instance};
use std::sync::{Arc, Weak};

/// A fill being drawn: the instance it draws, and what its host's
/// children are built against.
#[derive(Clone)]
pub(crate) struct FillFrame {
    pub(super) depth: usize,
    first: u32,
    key: Key,
    component: Option<Key>,
    input: DeferredInput,
    /// Whether the placement passed children, which the fill may ask for.
    instance: bool,
    /// The frame that placed this component. Forwarding children can
    /// restore that frame above another component on the stack.
    placer: Option<usize>,
    placer_origin: OriginId,
    /// The label scope the placer's nodes were named in: the host's
    /// children's.
    placer_label: Key,
    /// The groups whose children were built, hashed: each once.
    built: Vec<u64>,
}

/// Identity of a placement across builds. A reused key can name a
/// different component, which must not inherit timers or menu actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Placement {
    pub key: Key,
    component: Key,
}

impl Placement {
    /// A replacement can put the original component back at its old key
    /// before presentation. Its earlier callbacks belong to another mount.
    pub(crate) fn mounted(self, generation: u32) -> Self {
        Self {
            component: self.component.index(u64::from(generation)),
            ..self
        }
    }

    /// Keep the public key tied to position. The internal identity also
    /// includes the component and its ancestors, so replacing a parent
    /// retires its descendants even if they have the same names.
    pub(crate) fn new(key: Key, namespace: &str, name: &str, parent: Option<Self>) -> Self {
        let scope = parent.map_or(Key::ROOT, |p| p.component.index(p.key.0));
        Self {
            key,
            component: scope.str(namespace).str(name),
        }
    }
}

/// Delivery can lag a redraw, even after the driver drained the event.
/// The event keeps its callback alive while the window tracks permission
/// to deliver it to this particular mount.
#[derive(Clone, Debug)]
pub(crate) struct Delivery {
    owner: Weak<()>,
    _tag: Option<Arc<()>>,
}

impl Delivery {
    pub(crate) fn live(&self) -> bool {
        self.owner.strong_count() != 0
    }
}

impl PartialEq for Delivery {
    fn eq(&self, other: &Self) -> bool {
        self.owner.ptr_eq(&other.owner)
    }
}

/// Batches may be routed after another build. Keep one token per
/// placement with an outstanding event, and retire it on unmount.
#[derive(Default)]
pub(crate) struct Deliveries(Vec<(WindowId, Placement, Arc<()>)>);

impl Deliveries {
    pub(crate) fn bind(&mut self, event: &mut UiEvent, owner: Placement, tag: Option<Arc<()>>) {
        let window = event.window;
        let token = match self.0.iter().find(|(w, p, _)| *w == window && *p == owner) {
            Some((_, _, token)) => token,
            None => {
                self.0.push((window, owner, Arc::new(())));
                &self.0.last().unwrap().2
            }
        };
        event.delivery = Some(Delivery {
            owner: Arc::downgrade(token),
            _tag: tag,
        });
    }

    pub(crate) fn reconcile(&mut self, window: WindowId, placements: &[Placement]) {
        self.0.retain(|(w, owner, token)| {
            Arc::weak_count(token) > 0 && (*w != window || placements.contains(owner))
        });
    }
}

/// The tree is cleared before the next build can open a menu from a
/// node key delivered with the previous frame's input. Retain just the
/// keys and owner ranges for that lookup and for pointer captures.
#[derive(Default)]
pub(super) struct PreviousPlacements {
    keys: Vec<Key>,
    fills: Vec<(Key, u32, u32)>,
    placements: Vec<Placement>,
}

impl PreviousPlacements {
    // A modal's key sink can be a forwarded child. The wrapper,
    // placer and nested fills can all contribute to its dismissal.
    pub(super) fn overlaps(&self, owner: Placement, nodes: &std::ops::Range<usize>) -> bool {
        self.placements.contains(&owner)
            && self.fills.iter().any(|&(key, start, end)| {
                key == owner.key
                    && start < end
                    && (start as usize) < nodes.end
                    && (end as usize) > nodes.start
            })
    }

    pub(super) fn owner(&self, key: Key) -> Option<Placement> {
        if self.placements.is_empty() {
            return None;
        }
        let i = self.keys.iter().position(|&k| k == key)?;
        let slot = crate::tree::Tree::slot_in(&self.fills, i)?;
        self.placements.iter().find(|p| p.key == slot).copied()
    }
}

impl FillFrame {
    pub(super) fn placement(&self) -> Option<Placement> {
        self.component.map(|component| Placement {
            key: self.key,
            component,
        })
    }

    // Host children outside a component have a placeholder frame.
    fn owner(&self) -> Option<Key> {
        self.component.map(|_| self.key)
    }

    /// The instance this fill draws.
    pub(crate) fn key(&self) -> Key {
        self.key
    }
}

/// What `Core::begin_children` changed, for `end_children` to put back.
pub(crate) struct ChildrenState {
    origin: OriginId,
    ns: (usize, Key),
    counter: u64,
    first: u32,
    depth: usize,
    group_key: Key,
    hole: Key,
    label_ns: Key,
}

impl Core {
    /// The key the `root` of the extension `full` (`ns/root`) is drawn
    /// under after the host's view — `parent.str(full)`, recorded for
    /// `key_of` — or `None` outside a frame (ADR 0067: an extension
    /// providing nothing else is placed there unless the host placed it).
    /// The contribution slot of the placement about to be filled, taken:
    /// what its instance reads as `slot` (ADR 0067). Taken at the fill's
    /// start, so a component the fill places inside is a plain placement.
    pub(crate) fn take_placing_slot(&mut self) -> Option<Box<str>> {
        self.placing_slot.take()
    }

    pub(crate) fn set_placing_slot(&mut self, slot: Option<&str>) {
        self.placing_slot = slot.map(Into::into);
    }

    pub(crate) fn root_fill_key(&mut self, full: &str) -> Option<Key> {
        if self.tree.is_empty() {
            return None;
        }
        let key = self.parent_key().str(full);
        self.key_labels.push(key, full, self.origin, self.label_ns);
        Some(key)
    }

    /// Runs `f` as the fill of `slot` under `origin`: every node it opens
    /// is tagged `origin`, keyed as a child of `slot.key` (an extension's keys depend on the slot's
    /// full name, which the host's namespace makes its own, and on
    /// nothing the host built around them), counted from zero, and
    /// closed for it if it returns with any open (decision 5, with the
    /// `unbalanced-extension` warning). The host's origin, counter and
    /// namespace are what they were when `f` returns, so the host's next
    /// child is keyed as if the fill had not happened.
    pub fn fill(&mut self, slot: &Instance<'_>, origin: OriginId, f: impl FnOnce(&mut Ui<'_>)) {
        self.fill_within(slot, origin, None, f);
    }

    /// `fill`, with `filler` answering the slots the fill itself declares
    /// — what `Extensions::fill_one` hands in, so an extension can host
    /// extensions of its own (see `crate::slot`). `None` is plain `fill`:
    /// nothing answers, so a slot declared inside draws nothing.
    pub fn fill_within(
        &mut self,
        slot: &Instance<'_>,
        origin: OriginId,
        filler: Option<&mut dyn crate::slot::Fill>,
        f: impl FnOnce(&mut Ui<'_>),
    ) {
        self.fill_frame(slot, origin, filler, None, f);
    }

    /// `fill_within` for a component instance (ADR 0060): `children`
    /// builds the host's own children where the fill asks for them, with
    /// `Ui::children`.
    pub fn fill_instance(
        &mut self,
        slot: &Instance<'_>,
        origin: OriginId,
        filler: Option<&mut dyn crate::slot::Fill>,
        children: &mut dyn Children,
        f: impl FnOnce(&mut Ui<'_>),
    ) {
        self.fill_frame(slot, origin, filler, Some(children), f);
    }

    fn fill_frame(
        &mut self,
        slot: &Instance<'_>,
        origin: OriginId,
        mut filler: Option<&mut dyn crate::slot::Fill>,
        children: Option<&mut dyn Children>,
        f: impl FnOnce(&mut Ui<'_>),
    ) {
        if self.tree.is_empty() {
            return;
        }
        let depth = self.stack.len();
        let saved_counter = self.counters.last().copied().unwrap_or(0);
        if let Some(c) = self.counters.last_mut() {
            *c = 0;
        }
        let saved_origin = self.origin;
        let saved_ns = (self.ns_depth, self.ns_key);
        let saved_label = self.label_ns;
        self.origin = origin;
        self.ns_depth = depth;
        self.ns_key = slot.key;
        self.label_ns = slot.key;
        let first = self.tree.len() as u32;
        let placement = Placement::new(
            slot.key,
            slot.namespace,
            slot.name,
            self.current_placement(),
        );
        self.placements.push(placement);
        // A component may delegate a request to a child it mounts on
        // this draw. The child's own event, if any, wins in begin_fill.
        let input = self
            .fill_frames
            .last()
            .map(|f| f.input.clone())
            .unwrap_or_default();
        self.fill_frames.push(FillFrame {
            depth,
            first,
            key: slot.key,
            component: Some(placement.component),
            input,
            instance: children.is_some(),
            placer_origin: saved_origin,
            placer: self.fill_frames.len().checked_sub(1),
            placer_label: saved_label,
            built: Vec::new(),
        });
        if let Some(filler) = &mut filler {
            filler.begin_fill(slot.key, self);
        }
        if self.build_pass == super::BuildPass::Retry {
            self.resume_commands();
        }
        // The fill the host asked to keep begins here (ADR 0045).
        self.visit_timers();
        self.begin_keeping(slot, origin);
        let span = self.perf_fill_begin(origin, slot.namespace);

        f(&mut Ui::parts(
            self,
            filler.map(crate::ui::shorter_fill),
            children.map(crate::ui::shorter_children),
        ));
        if let Some(fill) = self.fill_frames.pop()
            && fill.input.source.frame != 0
            && let Some(owner) = fill.placement()
        {
            self.fill_inputs.push((owner, fill.input));
        }
        // After the fills inside it, so the innermost is found first.
        self.tree
            .fills
            .push((slot.key, first, self.tree.len() as u32));

        if self.stack.len() > depth {
            let open = self.stack.len() - depth;
            self.diag.raise(crate::diag::unbalanced_extension(
                &slot.full_name(),
                slot.key,
                open,
            ));
            self.discard_open_nodes(depth);
        }
        self.end_keeping(slot);
        self.span_end(span);
        if let Some(c) = self.counters.last_mut() {
            *c = saved_counter;
        }
        self.origin = saved_origin;
        (self.ns_depth, self.ns_key) = saved_ns;
        self.label_ns = saved_label;
    }

    /// Recovery bypasses `close`, so discard the abandoned nodes' pending
    /// tooltips too. Otherwise a stale depth hides the enclosing hint.
    pub(super) fn discard_open_nodes(&mut self, depth: usize) {
        self.stack.truncate(depth);
        self.counters.truncate(depth);
        while self.hints.last().is_some_and(|(at, _, _)| *at > depth) {
            self.hints.pop();
        }
    }

    /// The receiving instance owns its children's events even when a
    /// memo or a child group gives their nodes a different key namespace.
    pub(crate) fn current_fill_slot(&self) -> Option<Key> {
        self.fill_frames.last()?.owner()
    }

    /// A replacement can reuse a memo label for a different subtree.
    pub(crate) fn memo_key(&self, key: Key) -> Key {
        let key = key.str("kui:memo");
        match self.current_placement() {
            Some(owner) => key.index(owner.key.0).index(owner.component.0),
            None => key,
        }
    }

    pub(super) fn remember_placements(&mut self, keep_tree: bool) {
        let old = &mut self.previous_placements;
        std::mem::swap(&mut old.placements, &mut self.placements);
        self.placements.clear();
        if old.placements.is_empty() {
            return;
        }
        if keep_tree {
            old.keys.clone_from(&self.tree.keys);
            old.fills.clone_from(&self.tree.fills);
        } else {
            std::mem::swap(&mut old.keys, &mut self.tree.keys);
            std::mem::swap(&mut old.fills, &mut self.tree.fills);
        }
    }

    /// The extension registry identifies the mount before any timer,
    /// replay or nested component can inherit this frame's identity.
    pub(crate) fn bind_mount(&mut self, mount: Placement) {
        if let (Some(fill), Some(placement)) =
            (self.fill_frames.last_mut(), self.placements.last_mut())
        {
            debug_assert_eq!(fill.key, mount.key);
            fill.component = Some(mount.component);
            *placement = mount;
        }
    }

    /// Tie this fill's deferred requests to the event it accepted. This
    /// overrides the combined input of all events since the previous draw.
    /// Outside a fill this has no effect.
    pub fn set_fill_input(&mut self, input: DeferredInput) {
        if let Some(fill) = self.fill_frames.last_mut() {
            fill.input = input;
        }
    }

    /// Allow a newly mounted child to answer this placement from the
    /// current build. Keep the original input for any outer recipient.
    pub fn begin_input_scope(&mut self) {
        if let Some(fill) = self.fill_frames.last_mut() {
            fill.input.enter(fill.key, self.frame_no);
        }
    }

    // A child can start a delayed action in the draw after a release.
    // Preserve the gesture that caused the draw, including a key repeat.
    pub(super) fn fill_input(&self) -> DeferredInput {
        let mut input = self
            .fill_frames
            .last()
            .map(|f| f.input.clone())
            .unwrap_or_default();
        if input.source.frame == 0 {
            input.source.frame = self.frame_no;
        }
        input
    }

    pub(crate) fn remember_removed_input(&mut self, owner: Placement, input: &DeferredInput) {
        self.fill_inputs.push((owner, input.clone()));
    }

    pub(super) fn current_placement(&self) -> Option<Placement> {
        self.fill_frames.last()?.placement()
    }

    pub(super) fn placement_of(&self, key: Key) -> Option<Placement> {
        self.placement_at(self.tree.index_of(key)?)
    }

    pub(super) fn placement_at(&self, index: usize) -> Option<Placement> {
        if let Some(slot) = crate::tree::Tree::fill_in(&self.tree.fills, index) {
            if slot == crate::tree::NO_SLOT {
                return None;
            }
            return self.placements.iter().find(|p| p.key == slot).copied();
        }
        // Completed child ranges take precedence. A still-open parent's
        // editor can already be focused when its next child asks to paste.
        self.fill_frames
            .iter()
            .rev()
            .find(|f| f.first as usize <= index)?
            .placement()
    }

    /// A component's fill asks for its host's children of `group` here
    /// (ADR 0060): the host's origin, namespace and label scope come back,
    /// the children are keyed under `instance.str(group)` — so their keys
    /// do not depend on how the fill nests them — and their range is not
    /// the instance's, so their events are the host's. `None`, with
    /// `children-misplaced`, outside an instance's fill or for a group
    /// already built.
    pub(crate) fn begin_children(&mut self, group: &str) -> Option<ChildrenState> {
        if self.tree.is_empty() {
            return None;
        }
        let Some(frame) = self.fill_frames.last_mut() else {
            self.warn(crate::diag::children_misplaced(
                Key::ROOT,
                group,
                "in the host's own view",
            ));
            return None;
        };
        if !frame.instance {
            let key = frame.key;
            self.warn(crate::diag::children_misplaced(
                key,
                group,
                "by a fill placed with no children: an extension's root, or a devtools tab's",
            ));
            return None;
        }
        let h = crate::key::hash_bulk(group.as_bytes());
        if frame.built.contains(&h) {
            let key = frame.key;
            self.warn(crate::diag::children_misplaced(key, group, "twice"));
            return None;
        }
        frame.built.push(h);
        let (key, placer_origin, placer, placer_label) = (
            frame.key,
            frame.placer_origin,
            frame.placer,
            frame.placer_label,
        );
        if self.keeping() {
            self.keep_op(replay::Op::Children(group.into()));
        }
        // The host's nodes are not the fill's: a replay builds them again.
        self.pause_keeping();
        let state = ChildrenState {
            origin: self.origin,
            ns: (self.ns_depth, self.ns_key),
            counter: self.counters.last().copied().unwrap_or(0),
            first: self.tree.len() as u32,
            depth: self.stack.len(),
            group_key: key.str(group),
            hole: placer
                .and_then(|i| self.fill_frames[i].owner())
                .unwrap_or(crate::tree::NO_SLOT),
            label_ns: self.label_ns,
        };
        // Inside the children it is the placer's context again: a
        // `children()` there is the placer's own (its host's children,
        // forwarded), and a fill below it is the placer's frame's.
        let placer_frame = match placer {
            Some(i) => FillFrame {
                first: state.first,
                ..self.fill_frames[i].clone()
            },
            None => FillFrame {
                depth: 0,
                first: state.first,
                key: Key::ROOT,
                component: None,
                input: DeferredInput::default(),
                instance: false,
                placer_origin: OriginId::HOST,
                placer: None,
                placer_label: Key::ROOT,
                built: Vec::new(),
            },
        };
        self.fill_frames.push(placer_frame);
        self.origin = placer_origin;
        self.ns_depth = self.stack.len();
        self.ns_key = state.group_key;
        if self.build_pass == super::BuildPass::Retry {
            self.resume_commands();
        }
        self.label_ns = placer_label;
        if let Some(c) = self.counters.last_mut() {
            *c = 0;
        }
        Some(state)
    }

    /// The other half of [`Self::begin_children`]: what the host's
    /// children left open is closed, their range recorded as the
    /// placer's, and the fill's own context put back.
    pub(crate) fn end_children(&mut self, state: ChildrenState) {
        self.fill_frames.pop();
        if self.stack.len() > state.depth {
            let open = self.stack.len() - state.depth;
            self.diag.raise(crate::diag::unbalanced_extension(
                "the host's children",
                state.group_key,
                open,
            ));
            self.discard_open_nodes(state.depth);
        }
        self.tree
            .fills
            .push((state.hole, state.first, self.tree.len() as u32));
        if let Some(c) = self.counters.last_mut() {
            *c = state.counter;
        }
        self.origin = state.origin;
        (self.ns_depth, self.ns_key) = state.ns;
        self.label_ns = state.label_ns;
        self.resume_keeping();
    }
}
