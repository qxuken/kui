//! Keyboard focus and the Tab ring,
//! the modal scope that narrows both,
//! and the focus regions that split the ring into rings:
//! the one focus, who is in the ring,
//! what moving it does to the edit store and the held keys, the focus a
//! modal displaces and gives back, and the region a press or a call enters.

use super::*;

#[derive(Clone)]
pub(super) enum Command {
    Set(Option<Key>),
    Region(RegionTarget),
    Step(bool),
    Item(Key, u64),
}

pub(super) struct RetryFocus {
    pub(super) site: when::RetrySite,
    command: Command,
    input: DeferredInput,
    earlier: Vec<Key>,
}

#[derive(Clone)]
pub(super) struct ModalFocus {
    pub key: Key,
    pub displaced: Option<Key>,
    owner: Option<Placement>,
    opened: DeferredInput,
    nodes: std::ops::Range<usize>,
}

impl Core {
    /// Moves keyboard focus to the next / previous focusable node in tree
    /// order (from the last laid-out frame; see `access::focusable`),
    /// wrapping around; with no current focus, enters the first (or last,
    /// going backwards). What Tab does. The landing node scrolls into
    /// view, and the focus shows (ring or `focus_bg`), as keyboard focus
    /// should.
    pub fn focus_next(&mut self, forward: bool) {
        let ring = self.focus_ring();
        if ring.is_empty() {
            return;
        }
        let at = self
            .focus
            .and_then(|cur| ring.iter().position(|(_, k)| *k == cur));
        // Focus held off the ring — by a shell sink a press inside it
        // resolved to, or one a view focused — goes on from where it is:
        // the node the press landed on, else the sink itself, the next
        // stop after it in tree order (ADR 0011, amended 2026-10-26).
        let from = match at {
            None => self
                .focus
                .and_then(|f| self.ring_from.or(Some(f)))
                .and_then(|k| self.tree.index_of(k)),
            Some(_) => None,
        };
        let (i, _) = match (at, from) {
            (Some(p), _) if forward => ring[(p + 1) % ring.len()],
            (Some(p), _) => ring[(p + ring.len() - 1) % ring.len()],
            (None, Some(j)) if forward => *ring.iter().find(|(i, _)| *i > j).unwrap_or(&ring[0]),
            (None, Some(j)) => *ring
                .iter()
                .rev()
                .find(|(i, _)| *i < j)
                .unwrap_or(&ring[ring.len() - 1]),
            (None, None) if forward => ring[0],
            (None, None) => ring[ring.len() - 1],
        };
        // Into a windowed composite whose wanted row the frame did not
        // build: the entry landed on a built row, and the core reaches for
        // the wanted one from there (ADR 0070).
        let wanted = self.entry_wanted(i);
        self.land_focus(i);
        if let Some((c, index, column)) = wanted {
            self.reach_index(c, i, index, Some(column), self.active_input);
        }
    }

    /// The row Tab entering a windowed composite at item `i` wants, when
    /// `i` is not on it: the composite's `active_index`, else the row focus
    /// last held there (ADR 0070) — with the column a table keeps. None
    /// when `i` is on it already, or the composite is not windowed.
    fn entry_wanted(&self, i: usize) -> Option<(usize, u64, usize)> {
        if self.tree.indexed.is_empty() {
            return None;
        }
        let c = crate::composite::owner(&self.tree, i, &mut Vec::new())?;
        let (index, column) = self.wanted_row(c)?;
        let unit = self.composite_unit(c, i);
        let at = crate::composite::data_index(&self.tree, unit)?;
        crate::composite::row_count(&self.tree, unit, c)?;
        (at != index).then_some((c, index, column))
    }

    /// The unit item `i` is of in the composite at `c`: a table's row, a
    /// list's item itself.
    pub(crate) fn composite_unit(&self, c: usize, i: usize) -> usize {
        if crate::composite::role(&self.tree, c) == Some(crate::access::Role::Table) {
            crate::composite::row_of(&self.tree, c, i)
        } else {
            i
        }
    }

    /// The row a windowed composite at `c` is entered on: its declared
    /// `active_index`, else the remembered row (ADR 0070).
    fn wanted_row(&self, c: usize) -> Option<(u64, usize)> {
        let remembered = self.composite_rows.get(&self.tree.keys[c]).copied();
        match self.tree.specs[c].interact().active_index {
            Some(index) => Some((index, remembered.map_or(0, |r| r.1))),
            None => remembered,
        }
    }

    /// Remembers the data row (and column) focus now holds in a windowed
    /// composite, for Tab to enter it there again (ADR 0070). Free where
    /// the frame built no indexed row.
    fn remember_composite_row(&mut self) {
        if self.tree.indexed.is_empty() {
            return;
        }
        let Some(i) = self.focus_index() else {
            return;
        };
        let Some(c) = crate::composite::owner(&self.tree, i, &mut Vec::new()) else {
            return;
        };
        let unit = self.composite_unit(c, i);
        let Some(index) = crate::composite::data_index(&self.tree, unit) else {
            return;
        };
        let column = if unit == i { 0 } else { self.column_of(c, i) };
        self.composite_rows
            .insert(self.tree.keys[c], (index, column));
    }

    /// Puts keyboard focus on node `i` of the last frame the way a Tab
    /// step does: shown, and scrolled into view.
    pub(crate) fn land_focus(&mut self, i: usize) {
        self.land_focus_from(i, self.active_input);
    }

    pub(super) fn land_focus_from(&mut self, i: usize, input: InputStamp) {
        self.move_focus(Some(self.tree.keys[i]));
        self.focus_visible = true;
        let rect = Rect::from_pos_size(self.tree.pos[i], self.tree.size[i]);
        self.scroll_rect_into_view_from(i, rect, false, false, input);
    }

    /// Where a ring is entered with nothing remembered: its
    /// `initial_focus`, else its first stop — the rule a modal and a
    /// region both enter by.
    fn ring_entry(&self, ring: &[(usize, Key)]) -> Option<Key> {
        ring.iter()
            .find(|(i, _)| self.tree.specs[*i].initial_focus)
            .or_else(|| ring.first())
            .map(|(_, k)| *k)
    }

    /// The Tab ring: (tree index, key) of every focusable node of the
    /// last frame in tree order, `role="none"` subtrees skipped whole —
    /// and, when a modal is in effect, of its subtree only; otherwise of the region in
    /// effect, with every region nested in the range skipped whole.
    ///
    /// A composite contributes **one** stop instead of one per item:
    /// the walk enters
    /// the container as usual — a focusable node inside it but outside
    /// every item, a "+" at the end of a tab bar, keeps its own stop — and
    /// then takes the whole of each item's subtree in one step, emitting
    /// the stop only at the item [`Self::composite_entry`] picked. So the
    /// stop sits where that item sits in tree order, and Tab out and back
    /// lands on it again.
    ///
    /// A float anchored to a node by key (`FloatAnchor::Node`) is a stop
    /// of the ring its *anchor* is in, not the one its tree position
    /// says: skipped whole by the range walk, and walked after the range
    /// when its anchor's region is the ring's — so a devtools tab's
    /// content comes after the panel's own stops, and never into the
    /// app's ring.
    fn focus_ring(&self) -> Vec<(usize, Key)> {
        let mut out = Vec::new();
        let (start, end) = self.ring_range();
        self.ring_walk(start, end, &mut out);
        if self.tree.any_node_float && self.modal.is_none() {
            let mut i = 0;
            while i < self.tree.len() {
                if self.anchored_elsewhere(i) {
                    let sub_end = self.tree.subtree_end(i);
                    if self.region_of(i) == self.region {
                        self.ring_walk(i, sub_end, &mut out);
                    }
                    i = sub_end;
                } else {
                    i += 1;
                }
            }
        }
        out
    }

    /// Whether node `i` is a float anchored to a node by key — shown
    /// somewhere other than where it sits in the tree.
    fn anchored_elsewhere(&self, i: usize) -> bool {
        self.tree.any_node_float
            && matches!(
                self.tree.specs[i].layout.float,
                Some(crate::spec::FloatConfig {
                    anchor: crate::spec::FloatAnchor::Node(_),
                    ..
                })
            )
    }

    /// The stops of the tree range `start..end`, appended to `out`: what
    /// `focus_ring` walks once for the ring's range and once per float
    /// anchored into it.
    fn ring_walk(&self, start: usize, end: usize, out: &mut Vec<(usize, Key)>) {
        use crate::access::Role;
        let mut i = start;
        // The composites enclosing `i`, innermost last: how far each runs,
        // which role its items carry, and the one item that is its stop.
        let mut open: Vec<(usize, Role, Option<usize>)> = Vec::new();
        let mut items = Vec::new();
        // The shell sinks walked into and not yet out of: where each
        // ends, and how long the ring was where it would stand. A sink
        // that is a stop only for being a sink, with stops inside it, is
        // a keymap over them and not a thing the user acts on (ADR 0011,
        // amended 2026-10-26): it hears what they leave, and Tab walks
        // them. One with no stop inside is a stop, in its place.
        let mut shells: Vec<(usize, usize, usize)> = Vec::new();
        let close =
            |shells: &mut Vec<(usize, usize, usize)>, out: &mut Vec<(usize, Key)>, i: usize| {
                while let Some(&(e, at, s)) = shells.last() {
                    if i < e {
                        break;
                    }
                    shells.pop();
                    if out.len() == at {
                        out.push((s, self.tree.keys[s]));
                    }
                }
            };
        while i < end {
            close(&mut shells, out, i);
            while open.last().is_some_and(|(e, _, _)| i >= *e) {
                open.pop();
            }
            let role = self.tree.specs[i].access().role;
            if role == Some(Role::None) || self.tree.is_hidden(i) {
                i = self.tree.subtree_end(i);
                continue;
            }
            // A float anchored to a node is walked with its anchor's
            // ring (`focus_ring`), not where it sits — the range's own
            // root excepted, which is that walk.
            if i != start && self.anchored_elsewhere(i) {
                i = self.tree.subtree_end(i);
                continue;
            }
            // A region inside the range is a ring of its own, not a part
            // of this one — the range's own root excepted, which is the
            // region being walked.
            if self.tree.any_region && i != start && self.tree.specs[i].interact().focus_region {
                i = self.tree.subtree_end(i);
                continue;
            }
            if let Some(&(_, item, chosen)) = open.last()
                && crate::composite::role(&self.tree, i)
                    .is_some_and(|r| crate::composite::is_item(r, item))
            {
                if chosen == Some(i) {
                    out.push((i, self.tree.keys[i]));
                }
                i = self.tree.subtree_end(i);
                continue;
            }
            if let Some(item) =
                crate::composite::role(&self.tree, i).and_then(crate::composite::item_role)
            {
                crate::composite::items(&self.tree, i, item, &mut items);
                if crate::composite::is_composite(&self.tree, i, &items) {
                    let chosen = self.composite_entry(i, &items);
                    open.push((self.tree.subtree_end(i), item, chosen));
                }
            }
            // The root is never a stop. It encloses everything, so a sink
            // on it hears every key nothing below claims (ADR 0011) and a
            // view may focus it outright — but a Tab stop is a thing the
            // user acts on, and the whole window is not one. Without this
            // a root sink drew the ring around the window.
            if i != 0 && crate::access::focusable(&self.tree, i) {
                if crate::access::only_a_sink(&self.tree, i) {
                    shells.push((self.tree.subtree_end(i), out.len(), i));
                } else {
                    out.push((i, self.tree.keys[i]));
                }
            }
            i += 1;
        }
        close(&mut shells, out, usize::MAX);
    }

    /// The tree range the ring is made of: the modal's subtree when one is
    /// in effect (a modal wins), else the
    /// region in effect's, else the whole tree. A region the frame no
    /// longer has falls back to the whole tree; `resolve_regions` is what
    /// moves the region off it, and runs before any ring is asked for.
    fn ring_range(&self) -> (usize, usize) {
        if let Some((start, end, _)) = self.modal {
            return (start, end);
        }
        if let Some(i) = self.region_index() {
            return (i, self.tree.subtree_end(i));
        }
        (0, self.tree.len())
    }

    /// The region in effect's index in the last frame, if the frame
    /// declared it as one.
    fn region_index(&self) -> Option<usize> {
        if !self.tree.any_region {
            return None;
        }
        let key = self.region?;
        self.tree
            .keys
            .iter()
            .position(|k| *k == key)
            .filter(|&i| self.tree.specs[i].interact().focus_region)
    }

    /// The region enclosing node `i` — the nearest ancestor-or-self
    /// declaring `focus_region` — or `None` for the main ring. A float
    /// anchored to a node by key belongs where it is *shown*: the walk
    /// continues from its anchor, not its parent, so a devtools tab's
    /// content is the dock's to Tab through and never the app's.
    pub(crate) fn region_of(&self, i: usize) -> Option<Key> {
        if !self.tree.any_region {
            return None;
        }
        let mut n = i as u32;
        while n != crate::tree::NIL {
            let j = n as usize;
            if self.tree.specs[j].interact().focus_region {
                return Some(self.tree.keys[j]);
            }
            n = self.tree.region_parent(j);
        }
        None
    }

    /// The focus region in effect: the node whose subtree Tab walks, or
    /// `None` for the main ring.
    pub fn region(&self) -> Option<Key> {
        self.region
    }

    /// Asks to enter a focus region at the end of the frame being built
    /// (`None` is the main ring): focus lands on what that region last
    /// held if the node is still there, else its ring's `initial_focus`,
    /// else the ring's first stop, and shows. Deferred like
    /// `request_focus_step`, and for one more reason: the caller that
    /// toggles a dock on and enters it in one `update` names a node the
    /// last frame did not build. A key the frame does not declare as a
    /// region raises `focus-region-without-node` and moves nothing.
    #[track_caller]
    pub fn focus_region(&mut self, key: Option<Key>) {
        self.focus_command(Command::Region(
            key.map_or(RegionTarget::Main, RegionTarget::Key),
        ));
        self.owe_frame("focus_region");
    }

    /// `focus_region` by the label the region's node declares — the
    /// spelling a caller has for a node that does not exist yet.
    #[track_caller]
    pub fn focus_region_by_label(&mut self, label: &str) {
        self.focus_command(Command::Region(RegionTarget::Label(label.to_string())));
        self.owe_frame("focus_region_by_label");
    }

    /// Settles the region on the one enclosing `key`, for a press that
    /// focused nothing (dead space, a sink keeping the keyboard): Tab
    /// afterwards enters the ring under the pointer, not the one focus
    /// left. A press on nothing at all is a
    /// press on the main ring.
    pub(crate) fn settle_region(&mut self, key: Option<Key>) {
        if !self.tree.any_region {
            return;
        }
        self.region = key
            .and_then(|k| self.tree.index_of(k))
            .and_then(|i| self.region_of(i));
        // The press may have focused a sink outside this region (ADR 0011
        // gives dead space to the enclosing sink); the settle holds over
        // that focus until it moves.
        self.region_held = self
            .focus_index()
            .is_some_and(|i| self.region_of(i) != self.region);
    }

    /// Remembers the focus under the region holding it — the one enclosing
    /// the focused node when the frame has it, else the region in effect
    /// (a node the frame no longer has is the departed region's) — so
    /// entering that region again lands there. A blur remembers nothing:
    /// the last node the region held is still the best place to land.
    fn remember_region_focus(&mut self) {
        let Some(focus) = self.focus else { return };
        let region = match self.focus_index() {
            Some(i) => self.region_of(i),
            None => self.region,
        };
        match self.region_focus.iter_mut().find(|(r, _)| *r == region) {
            Some(slot) => slot.1 = Some(focus),
            None => self.region_focus.push((region, Some(focus))),
        }
    }

    /// The focus `region` last held, if that node is in this frame and
    /// still inside the region.
    fn remembered_region_focus(&self, region: Option<Key>) -> Option<Key> {
        let saved = self.region_focus.iter().find(|(r, _)| *r == region)?.1?;
        let i = self.tree.index_of(saved)?;
        (self.region_of(i) == region).then_some(saved)
    }

    /// Where entering `region` lands with nothing remembered: the ring's
    /// `initial_focus`, else its first stop — the rule a modal enters by.
    fn region_entry(&mut self, region: Option<Key>) -> Option<Key> {
        let before = self.region;
        self.region = region;
        let ring = self.focus_ring();
        self.region = before;
        self.ring_entry(&ring)
    }

    /// The regions' half of the frame's focus bookkeeping, run after the
    /// modal's and before a pending Tab step:
    ///
    /// - a `focus_region` asked for during the frame enters its target,
    ///   remembering what the region being left holds;
    /// - a region in effect that this frame stopped declaring hands focus
    ///   back to main's;
    /// - and the region follows a focus the build moved by declaration —
    ///   `set_focus` learns the region only when the key is in the tree,
    ///   which during a build it may not be yet.
    pub(crate) fn resolve_regions(&mut self) {
        let Some((target, input)) = self.pending_region.take() else {
            if self.tree.any_region || self.region.is_some() {
                self.follow_region();
            }
            return;
        };
        self.with_focus_input(input, |core| core.enter_region(target));
    }

    fn enter_region(&mut self, target: RegionTarget) {
        let region = match target {
            RegionTarget::Main => Some(None),
            RegionTarget::Key(k) => self
                .tree
                .keys
                .iter()
                .position(|x| *x == k)
                .filter(|&i| self.tree.any_region && self.tree.specs[i].interact().focus_region)
                .map(|_| Some(k)),
            RegionTarget::Label(ref label) => {
                // The first in tree order, as `key_of` resolves a label,
                // with the same warning when the name is not unique — the
                // one lookup (AR45), without the fall-back to last frame:
                // this runs at the frame's end, when its labels are whole.
                self.find_label(label, false)
                    .and_then(|k| self.tree.index_of(k))
                    .filter(|&i| self.tree.any_region && self.tree.specs[i].interact().focus_region)
                    .map(|i| Some(self.tree.keys[i]))
            }
        };
        let Some(region) = region else {
            self.diag
                .raise(crate::diag::focus_region_without_node(&target));
            self.follow_region();
            return;
        };
        // Under a modal the call still records where the user meant to be;
        // the ring stays the modal's until it closes, and the restore then
        // lands focus where the modal was opened from, which decision 3
        // follows. Nothing to enter now.
        // A call is a move on purpose, whatever a press settled before it.
        self.region_held = false;
        if self.modal.is_some() {
            self.remember_region_focus();
            self.region = region;
            return;
        }
        self.remember_region_focus();
        let landing = self
            .remembered_region_focus(region)
            .or_else(|| self.region_entry(region));
        self.region = region;
        match landing.and_then(|k| self.tree.index_of(k)) {
            Some(i) => self.land_focus(i),
            None => {
                self.move_focus(landing);
                self.focus_visible = true;
            }
        }
    }

    /// The region follows focus, and a region that went away hands focus
    /// back.
    fn follow_region(&mut self) {
        if let Some(i) = self.focus_index() {
            // Focus moved during the build to a node that was not in the
            // tree yet (a declaration), so `set_focus` could not place it;
            // the region it left keeps the memory it had — this focus was
            // never that region's to remember. A region a press settled
            // away from a focus that has not moved since stands.
            if !self.region_held {
                self.region = self.region_of(i);
            }
            self.remember_region_focus();
            return;
        }
        // Nothing focused, or a focus on a node the frame no longer has:
        // a region that is gone falls back to main's remembered focus. Its
        // own memory is kept — a dock toggled off and on again lands where
        // the user was, and a node that has not come back is checked for
        // on the way in.
        if self.region.is_some() && self.region_index().is_none() {
            // The focus it had on the way out, node or no node: what the
            // region is entered on if the node comes back with it.
            self.remember_region_focus();
            self.region = None;
            let back = self.remembered_region_focus(None);
            self.move_focus(back);
        }
    }

    /// Which item of a composite is its Tab stop, in precedence order:
    /// the item that currently holds focus,
    /// else one declaring `initial_focus`, else the one declaring
    /// `selected`, else the one `checked` (a radio), else the first. **No new retained state** — the roving
    /// tabindex a browser keeps per composite is, in every pattern kui has,
    /// the item the app already marks `selected`, and the same fact that
    /// tells a reader which one is current tells the keyboard where to
    /// enter. Only focusable items are candidates, so a disabled one is
    /// skipped here as it is everywhere else.
    fn composite_entry(&self, container: usize, items: &[usize]) -> Option<usize> {
        let live = |&&j: &&usize| crate::access::focusable(&self.tree, j);
        let pick = |f: &dyn Fn(usize) -> bool| items.iter().filter(live).copied().find(|&j| f(j));
        // A windowed composite's wanted row, when the frame built it: its
        // `active_index`, else where focus last was (ADR 0070) — in a
        // table, the cell in the column kept, else the row's first.
        let wanted = (!self.tree.indexed.is_empty())
            .then(|| self.wanted_row(container))
            .flatten()
            .and_then(|(index, column)| {
                let on = |j: usize| {
                    crate::composite::data_index(&self.tree, self.composite_unit(container, j))
                        == Some(index)
                };
                pick(&|j| on(j) && self.column_of_entry(container, j) == column)
                    .or_else(|| pick(&on))
            });
        pick(&|j| Some(self.tree.keys[j]) == self.focus)
            .or(wanted)
            .or_else(|| pick(&|j| self.tree.specs[j].initial_focus))
            .or_else(|| pick(&|j| self.tree.specs[j].access().selected))
            // A radio group's current one is the radio that is on: what a
            // platform's group enters on, and the state a radio reports
            // (a radio is `checked`, not `selected`). Tab into a segmented
            // control landed on its first segment, not the chosen one.
            .or_else(|| pick(&|j| self.tree.specs[j].access().checked))
            .or_else(|| items.iter().filter(live).copied().next())
    }

    /// The frame's modal scope: the tree range of the last node declaring
    /// `modal`, and its key. The last one wins, so a confirm declared
    /// inside (or after) a dialog is the one in effect and the dialog
    /// under it is as inert as the app under the dialog.
    pub(crate) fn modal_scope(&self) -> Option<(usize, usize, Key)> {
        let i = (0..self.tree.len())
            .rev()
            .find(|&i| self.tree.specs[i].events().modal().is_some())?;
        Some((i, self.tree.subtree_end(i), self.tree.keys[i]))
    }

    /// The key of the modal in effect this frame, if any.
    pub fn modal(&self) -> Option<Key> {
        self.modal.map(|(_, _, key)| key)
    }

    /// Whether node `i` takes input: everything does, until a modal is in
    /// effect — then its subtree does, and so does window chrome (the
    /// window's own controls belong to the platform, not to the dialog).
    pub(crate) fn interactive(&self, i: usize) -> bool {
        match self.modal {
            Some((start, end, _)) => {
                (start..end).contains(&i) || self.tree.specs[i].window.is_some()
            }
            None => true,
        }
    }

    /// Whether node `key` is inside the frame's modal scope (nothing is
    /// outside one when there is no modal).
    pub(crate) fn within_modal(&self, key: Key) -> bool {
        let Some((start, end, _)) = self.modal else {
            return true;
        };
        self.tree.keys[start..end].contains(&key)
    }

    fn owner_input(&self, owner: Option<Placement>) -> Option<&DeferredInput> {
        let owner = owner?;
        self.fill_inputs
            .iter()
            .find(|(p, _)| *p == owner)
            .map(|(_, input)| input)
    }

    /// Focus follows the modal: a modal that appears remembers the focus
    /// it displaces and takes focus into itself; one that stops being
    /// declared gives that focus back. Run once per frame, after the
    /// scope is known.
    pub(crate) fn resolve_modal_focus(&mut self) {
        // This frame's modals in tree order, each carrying the focus it
        // displaced when it first appeared.
        let mut now = Vec::new();
        if self.tree.any_modal {
            for i in 0..self.tree.len() {
                if self.tree.specs[i].events().modal().is_none() {
                    continue;
                }
                let key = self.tree.keys[i];
                let owner = self.placement_at(i);
                let saved = self
                    .modal_focus
                    .iter()
                    .find(|entry| entry.key == key && entry.owner == owner);
                now.push(ModalFocus {
                    key,
                    owner,
                    nodes: i..self.tree.subtree_end(i),
                    displaced: saved.map_or(self.focus, |s| s.displaced),
                    opened: saved
                        .map(|s| s.opened.clone())
                        .or_else(|| self.owner_input(owner).cloned())
                        .unwrap_or_else(|| {
                            DeferredInput::at(
                                self.menu_gesture(self.tree.origins[i])
                                    .unwrap_or(self.frame_no),
                            )
                        }),
                });
            }
        }
        // The outermost modal that went away hands its focus back, so a
        // dialog and the confirm inside it closing together land where
        // the dialog was opened from.
        let closed = self
            .modal_focus
            .iter()
            .find(|old| {
                !now.iter()
                    .any(|new| new.key == old.key && new.owner == old.owner)
            })
            .cloned();
        // A `keyFocus` *edge* on this same frame — a node declared focused
        // now and not last frame — is the app saying where focus lands on
        // the way out, and it wins over the restore (ADR 0003, decision
        // 4): a rename editor opened on a node created in the same frame
        // displaced the node the user was on *before*, and the restore
        // is the default for an app that says nothing, not a rule for one
        // that did. A sink redeclaring itself every frame is no edge, so
        // the restore still lands where it always has under one.
        // The same for an imperative move since the last frame — a
        // handler closing the dialog and naming where focus lands
        // (AR17): three doors, one precedence.
        let edge = self
            .declared_focus
            .iter()
            .any(|k| !self.declared_focus_last.contains(k))
            || self.focus_asked;
        if let Some(closed) = closed
            && !edge
        {
            let saved = closed.displaced.filter(|key| self.tree.keys.contains(key));
            // Exactly what it displaced, nothing included: leaving focus
            // on the dismissed modal's own button would be a focus on a
            // node that is not there any more.
            self.move_focus(saved);
            // A repeated dismissal cannot borrow the opening
            // gesture's allowance for a newly mounted interaction.
            self.focus_input = if self.fill_inputs.iter().any(|(p, input)| {
                input.source.key_repeat
                    && (Some(*p) == closed.owner
                        || self.previous_placements.overlaps(*p, &closed.nodes))
            }) {
                InputStamp {
                    frame: closed.opened.source.frame,
                    key_repeat: true,
                }
                .into()
            } else {
                closed.opened
            };
            // A launcher can be hidden while any dialog is open. Carry
            // its key across replacements and check presence only when
            // actually restoring focus.
            for new in &mut now {
                if !self
                    .modal_focus
                    .iter()
                    .any(|old| old.key == new.key && old.owner == new.owner)
                {
                    new.displaced = closed.displaced;
                }
            }
        }
        self.modal_focus = now;
        // Containment: focus outside the scope enters it, or is dropped
        // when it holds none. Not `focus_visible`: the app showed the
        // modal, nobody pressed a key. The entry is the first node in the
        // ring declaring `initial_focus` — a destructive confirm opening
        // on its Cancel — and the ring's first when none does. Only
        // *entry* reads it: focus already inside the scope never reaches
        // here, so a Tab press stands and a nested confirm closing leaves
        // focus where it handed it back.
        if let Some((index, _, _)) = self.modal
            && !self.focus.is_some_and(|k| self.within_modal(k))
        {
            let ring = self.focus_ring();
            let entry = self.ring_entry(&ring);
            let input = self
                .owner_input(self.placement_at(index))
                .cloned()
                .unwrap_or_default();
            self.with_focus_input(input, |core| core.move_focus(entry));
        }
        // Read: the stamp covers the moves since the last frame's end —
        // a handler's between frames and the view's during the build —
        // and a redraw of the same tree starts clean.
        self.focus_asked = false;
    }

    /// Whether a primary press on node `key` leaves the keyboard alone:
    /// `keepFocus` on the node or an ancestor. Such a press
    /// acts and touches nothing the keyboard has — not the focus, not the
    /// ring Tab walks next (a press settling the region is a press
    /// *taking* the keyboard), and not the selection, which is what a
    /// toolbar's Copy or Bold acts on. One walk per press.
    pub(crate) fn keeps_focus(&self, key: Key) -> bool {
        let Some(i) = self.tree.index_of(key) else {
            return false;
        };
        let mut n = i as u32;
        while n != crate::tree::NIL {
            if self.tree.specs[n as usize].events().keep_focus {
                return true;
            }
            n = self.tree.parent[n as usize];
        }
        false
    }

    /// A primary press focuses the Tab stop it hits (C135). The nearest
    /// key sink takes focus for a non-focusable child, or for any child
    /// when the sink requests `keepKeyboard` (F214). Selection and clicks
    /// still belong to the pressed node. The dispatcher handles editors
    /// and `keepFocus` toolbars before calling this.
    pub(crate) fn press_focus(&self, key: Key, focusable: bool) -> Option<Key> {
        let Some(i) = self.tree.index_of(key) else {
            return focusable.then_some(key);
        };
        // Window chrome belongs to the platform, not to the app (decision
        // 2, the same reason it is never a Tab stop): dragging a window by
        // its titlebar, or pressing minimize, is not the app being asked
        // to give up its keyboard.
        if self.tree.specs[i].window.is_some() {
            return self.focus;
        }
        if self.tree.specs[i].events().on_key().is_some() {
            return Some(key);
        }
        if let Some(sink) = self.enclosing_sink(i)
            && (!focusable || self.tree.specs[sink].events().keep_keyboard)
        {
            return Some(self.tree.keys[sink]);
        }
        focusable.then_some(key)
    }

    /// The nearest key sink strictly above node `i`: the walk
    /// [`Self::press_focus`] makes for a press, made for a key as well.
    ///
    /// A disabled node is not a sink at all,
    /// so it neither answers here nor hides a live sink further up. The
    /// walk stops at the modal boundary rather than climbing through it:
    /// the app around a dialog is inert, and a shell that
    /// kept hearing shortcuts while its own dialog was up would be running
    /// commands against a surface the user cannot see the state of.
    pub(crate) fn enclosing_sink(&self, i: usize) -> Option<usize> {
        let mut n = self.tree.parent[i];
        while n != crate::tree::NIL {
            let j = n as usize;
            if !self.interactive(j) {
                return None;
            }
            if self.tree.specs[j].events().on_key().is_some() && !self.tree.specs[j].disabled {
                return Some(j);
            }
            n = self.tree.parent[j];
        }
        None
    }

    /// The node whose context menu a secondary press on node `i` opens:
    /// `i` itself when it declares a live `on_context_menu`, else the
    /// nearest enclosing node that does — the same walk and the same
    /// modal boundary as `enclosing_sink`, because an unclaimed press is
    /// unclaimed the way an unclaimed key is. A disabled
    /// node's own menu is skipped like a disabled sink's, so the press
    /// reaches the container's.
    pub(crate) fn enclosing_menu(&self, i: usize) -> Option<usize> {
        let offers = |j: usize| {
            self.tree.specs[j].events().on_context_menu().is_some() && !self.tree.specs[j].disabled
        };
        if offers(i) {
            return Some(i);
        }
        let mut n = self.tree.parent[i];
        while n != crate::tree::NIL {
            let j = n as usize;
            if !self.interactive(j) {
                return None;
            }
            if offers(j) {
                return Some(j);
            }
            n = self.tree.parent[j];
        }
        None
    }

    /// The node a non-primary press of `button` on node `i` goes to:
    /// `i` itself when its live `on_button` claims the
    /// button, else the nearest enclosing node whose does — the walk
    /// `enclosing_menu` takes, stopping at the modal boundary and skipping
    /// a disabled node's own. For the secondary button a nearer live
    /// `on_context_menu` ends the walk with nothing, the nested
    /// declaration winning over its ancestor's either way; a node that
    /// declares both is the button's, which is what claiming it says.
    pub(crate) fn enclosing_button(&self, i: usize, button: MouseButton) -> Option<usize> {
        let mut n = i as u32;
        while n != crate::tree::NIL {
            let j = n as usize;
            if j != i && !self.interactive(j) {
                return None;
            }
            let spec = &self.tree.specs[j];
            if !spec.disabled {
                let ev = spec.events();
                if ev.on_button().is_some() && ev.buttons.contains(button) {
                    return Some(j);
                }
                if button == MouseButton::Secondary && ev.on_context_menu().is_some() {
                    return None;
                }
            }
            n = self.tree.parent[j];
        }
        None
    }

    /// The node a primary press on node `i` drags when `i` does nothing
    /// with a press (backlog F176): the nearest ancestor with a live
    /// `on_drag`. The walk passes nodes that do nothing with a press
    /// either and ends with nothing at the first that does — a clickable
    /// chip, a key sink, window chrome, a slider — so the nested
    /// declaration wins, as it does for menus and buttons. A disabled
    /// node is passed, its own drag with it, as a disabled menu is; the
    /// walk stops at the modal boundary, and it does not climb out of the
    /// selection scope `scope` the press is in: past that, the press is
    /// the scope's drag-select.
    pub(crate) fn enclosing_drag(&self, i: usize, scope: Option<Key>) -> Option<usize> {
        // A press on the scope's own region (its text has none) is
        // already in it.
        if scope == Some(self.tree.keys[i]) {
            return None;
        }
        let mut n = self.tree.parent[i];
        while n != crate::tree::NIL {
            let j = n as usize;
            if !self.interactive(j) {
                return None;
            }
            let spec = &self.tree.specs[j];
            if !spec.disabled {
                let ev = spec.events();
                if ev.on_drag().is_some() {
                    return Some(j);
                }
                let slider = ev.on_change().is_some()
                    && spec.access().role == Some(crate::access::Role::Slider);
                if ev.on_click().is_some()
                    || ev.on_key().is_some()
                    || spec.window.is_some()
                    || slider
                {
                    return None;
                }
            }
            if scope == Some(self.tree.keys[j]) {
                return None;
            }
            n = self.tree.parent[j];
        }
        None
    }

    /// Whether node `i` declares something a primary press does: a click,
    /// a drag, a key sink, window chrome, a slider that asked for its
    /// changes, or an editor. Declared, not live — a disabled node that
    /// declares one keeps a press it does nothing with, as a disabled
    /// control does, rather than handing it on (backlog C91).
    pub(crate) fn takes_press(&self, i: usize) -> bool {
        let spec = &self.tree.specs[i];
        let ev = spec.events();
        ev.on_click().is_some()
            || ev.on_drag().is_some()
            || ev.on_key().is_some()
            || spec.window.is_some()
            || (ev.on_change().is_some() && spec.access().role == Some(crate::access::Role::Slider))
            || matches!(self.tree.content[i], NodeContent::Edit(_))
    }

    /// The node a primary press on node `i` goes to when `i` does nothing
    /// with a press (backlog C91): the nearest ancestor that takes one —
    /// [`Self::takes_press`], or focusable — and nothing when that
    /// ancestor is disabled, which swallows it. Kit's slider handle,
    /// declaring only a hover, was the topmost region and took the press
    /// its track was waiting for; hover composes up the tree, and now a
    /// press does too. The walk stops at the modal boundary, and does not
    /// climb out of the selection scope the press is in: past that, the
    /// press is the scope's drag-select, as it is for `enclosing_drag`.
    pub(crate) fn enclosing_press(&self, i: usize) -> Option<usize> {
        let scope = self.scopes.get(i).copied().flatten();
        if scope == Some(self.tree.keys[i]) {
            return None;
        }
        let mut n = self.tree.parent[i];
        while n != crate::tree::NIL {
            let j = n as usize;
            if !self.interactive(j) {
                return None;
            }
            let spec = &self.tree.specs[j];
            if self.takes_press(j) || crate::access::focusable(&self.tree, j) {
                return (!spec.disabled).then_some(j);
            }
            if scope == Some(self.tree.keys[j]) {
                return None;
            }
            n = self.tree.parent[j];
        }
        None
    }

    /// The zone node `i` belongs to: itself when it declares `on_drop`,
    /// else the nearest enclosing declaration —
    /// the same walk as `enclosing_menu`, stopping at the modal boundary
    /// and skipping a disabled node's own.
    pub(crate) fn enclosing_drop(&self, i: usize) -> Option<usize> {
        let declares = |j: usize| {
            self.tree.specs[j].events().on_drop().is_some() && !self.tree.specs[j].disabled
        };
        if declares(i) {
            return Some(i);
        }
        let mut n = self.tree.parent[i];
        while n != crate::tree::NIL {
            let j = n as usize;
            if !self.interactive(j) {
                return None;
            }
            if declares(j) {
                return Some(j);
            }
            n = self.tree.parent[j];
        }
        None
    }

    /// The focused node's index in the last frame, if it is there.
    pub(crate) fn focus_index(&self) -> Option<usize> {
        self.tree.index_of(self.focus?)
    }

    /// Whether `key` holds keyboard focus — any node (see `focus`).
    pub fn is_focused(&self, key: Key) -> bool {
        let v = self.key_focus() == Some(key);
        self.note_condition(|| replay::Read::Focused(key, v, self.focus_output()));
        v
    }

    /// The node holding keyboard focus: an editor, an `on_key` sink, or
    /// a control Tab (or assistive technology, or `set_focus`) put it on.
    pub fn focus(&self) -> Option<Key> {
        let focus = self.key_focus();
        self.note_condition(|| replay::Read::Focus(focus, self.focus_output()));
        focus
    }

    /// Whether focus got where it is by keyboard or assistive technology
    /// rather than a click — when it shows (the default ring, or the
    /// node's `focus_bg`).
    pub fn focus_visible(&self) -> bool {
        self.note_condition(|| replay::Read::FocusVisible(self.focus_visible));
        self.focus_visible
    }

    /// Moves keyboard focus (None blurs) — the app's door: `Ui::focus`,
    /// Node's `focus`, `kui_focus`, Lua's `env.set_focus`. Any node can be
    /// focused this way; only focusable ones (see `access::focusable`)
    /// are reached by Tab. A move made here is the app saying where focus
    /// goes, and it stands at the frame's end against a closing modal's
    /// restore, the way a `keyFocus` edge does: the restore is the default for an app that said
    /// nothing, and this is an app that did. The core's own moves — a
    /// press, a Tab, an autofocus, the restore itself — go through
    /// `move_focus` and say nothing.
    pub fn set_focus(&mut self, key: Option<Key>) {
        self.focus_command(Command::Set(key));
    }

    fn focus_output(&self) -> Option<u64> {
        if self.build_pass != BuildPass::First {
            return None;
        }
        self.retry_focus
            .iter()
            .rev()
            .find_map(|r| match r.command {
                Command::Set(target) => Some(
                    (r.site
                        .memo
                        .is_some_and(|key| self.retry_memos.contains(key, self.ns_key))
                        && target == self.key_focus())
                    .then_some(self.frame_no),
                ),
                _ => None,
            })
            .flatten()
    }

    pub(super) fn focus_command(&mut self, command: Command) {
        let input = self.focus_request_input();
        if self.build_pass == BuildPass::First {
            // An imperative move after a declaration wins, even
            // when a one-shot command is consumed before the retry.
            let earlier = if matches!(command, Command::Set(_)) {
                self.declared_focus
                    .iter()
                    .chain(&self.autofocus)
                    .copied()
                    .collect()
            } else {
                Vec::new()
            };
            self.retry_focus.push(RetryFocus {
                site: self.retry_site(),
                command: command.clone(),
                input: input.clone(),
                earlier,
            });
        }
        self.apply_focus_command(command, input);
    }

    // Wait for the same mount and key namespace. A memo or forwarded
    // group can run after a sibling that reads focus while building.
    // Parent and child fills can resume in a different order from
    // their commands. A later surviving command supersedes earlier
    // commands of its kind, even before their owners are visited.
    pub(super) fn restore_focus_commands(&mut self, site: when::RetrySite) {
        while let Some(i) = self.retry_focus.iter().position(|r| site.resumes(r.site)) {
            let request = self.retry_focus.remove(i);
            let kind = std::mem::discriminant(&request.command);
            self.retry_focus
                .extract_if(..i, |prior| std::mem::discriminant(&prior.command) == kind)
                .for_each(drop);
            if matches!(request.command, Command::Set(_)) {
                self.overridden_focus = request.earlier;
            }
            self.apply_focus_command(request.command, request.input);
        }
    }

    fn apply_focus_command(&mut self, command: Command, input: DeferredInput) {
        match command {
            Command::Set(key) => {
                self.focus_asked |= self.key_focus() != key;
                self.request_view_focus(key, input);
            }
            Command::Region(target) => self.pending_region = Some((target, input)),
            Command::Step(forward) => self.pending_focus_step = Some((forward, input)),
            Command::Item(key, index) => self.pending_item_focus = Some((key, index, input)),
        }
    }

    fn focus_request_input(&self) -> DeferredInput {
        if self.current_placement().is_some() {
            self.fill_input()
        } else {
            self.active_input.into()
        }
    }

    // A focus move can also reveal a row or scroll the editor's caret.
    // Carry the requesting fill's input through all three effects.
    pub(super) fn with_focus_input(&mut self, input: DeferredInput, apply: impl FnOnce(&mut Self)) {
        let before = self.focus;
        let previous = std::mem::replace(&mut self.active_input, input.source);
        apply(self);
        self.active_input = previous;
        if self.focus != before && input.source.frame != 0 {
            if self.edit.caret_moved.is_some() && self.edit.caret_moved == self.focus {
                self.caret_input = input.source;
            }
            self.focus_input = input;
        }
    }

    fn request_view_focus(&mut self, key: Option<Key>, input: DeferredInput) {
        // Both passes expose focus reads right away and commit just
        // the final move. An intermediate move replayed before the
        // paste was requested must not cancel that paste on retry.
        if self.building && self.build_pass != BuildPass::Single {
            self.edit.pending_key_focus = Some((key, input));
        } else {
            self.with_focus_input(input, |core| core.move_focus(key));
        }
    }

    /// Emits `focus` events for the `on_focus` nodes the focus left and
    /// entered since the last report, `by` what moved it: the input being
    /// handled, or `"program"` at a frame's end. A node
    /// hears focus anywhere in its subtree; leaving is reported innermost
    /// first, entering outermost first, as the focus crosses them.
    pub(crate) fn report_focus(&mut self, by: &'static str, out: &mut Vec<UiEvent>) {
        let input = &self.focus_input;
        // The `on_focus` nodes on the focused node's path, outermost first,
        // by index. A handler can change even when focus stays put.
        let mut path = Vec::new();
        if let Some(mut i) = self.focus.and_then(|k| self.tree.index_of(k)) {
            loop {
                if self.tree.specs[i].events().on_focus().is_some() {
                    path.push(i);
                }
                let p = self.tree.parent[i];
                if p == crate::tree::NIL {
                    break;
                }
                i = p as usize;
            }
            path.reverse();
        }
        if path.len() == self.focus_reported.len()
            && path
                .iter()
                .zip(&self.focus_reported)
                .all(|(&i, r)| self.tree.keys[i] == r.0)
        {
            for (&i, (_, origin, old)) in path.iter().zip(&mut self.focus_reported) {
                *origin = self.tree.origins[i];
                if let Some(tag) = self.tree.specs[i].events().on_focus()
                    && old != tag
                {
                    old.clone_from(tag);
                }
            }
            return;
        }
        let now: Vec<_> = path
            .iter()
            .map(|&i| {
                let tag = self.tree.specs[i]
                    .events()
                    .on_focus()
                    .cloned()
                    .unwrap_or_default();
                (self.tree.keys[i], self.tree.origins[i], tag)
            })
            .collect();
        // A move the keyboard or the pointer made with a modifier held — a
        // Shift-arrow in a list, a ⌘-click — says which (backlog C101's
        // facts): what a list extending a range reads.
        let mods = self.input_mods;
        let held = mods.any() && (by == "keyboard" || by == "pointer");
        let event = |(key, origin, tag): &(Key, crate::tree::OriginId, Value), phase: &str| {
            let mut fields = vec![("phase", Value::str(phase)), ("by", Value::str(by))];
            if held {
                fields.push(("mods", mods.to_fields()));
            }
            let data = Value::map(fields);
            // A programmatic blur and a new handler can land in the
            // same build. Fall back to the cache only for a removed target.
            let tag = if phase == "out" {
                self.tree
                    .index_of(*key)
                    .and_then(|i| self.tree.specs[i].events().on_focus())
                    .unwrap_or(tag)
            } else {
                tag
            };
            let mut event = UiEvent::declared(EventKind::Focus, *origin, *key, Some(tag), data);
            input.stamp(&mut event);
            event
        };
        for r in self.focus_reported.iter().rev() {
            if !now.iter().any(|n| n.0 == r.0) {
                out.push(event(r, "out"));
            }
        }
        for n in &now {
            if !self.focus_reported.iter().any(|r| r.0 == n.0) {
                out.push(event(n, "in"));
            }
        }
        self.focus_reported = now;
    }

    /// The one writer of `focus`: the edit store mirrors it for editor
    /// keys, a landing editor scrolls its caret into view, the region
    /// follows.
    pub(crate) fn move_focus(&mut self, key: Option<Key>) {
        self.edit.pending_key_focus = None;
        // A paste requested after a declaration already targets that
        // key. Any other move cancels it, even if focus later returns.
        if let Some(paste) = &mut self.pending_paste {
            paste.cancelled |= paste.target.map(|target| target.key) != key;
        }
        let edit_key = key.filter(|k| self.edit.contains(*k));
        if self.focus != key {
            self.focus_input = self.active_input.into();
            if self.focus_input.source.frame == 0 {
                self.focus_input.source.frame = self.frame_no;
            }
            // The keys the leaving sink is holding come up first, while it
            // is still the focus that routing resolves against.
            self.release_held_keys();
            if let Some(k) = edit_key {
                self.edit.caret_moved = Some(k);
            }
        }
        // The region follows focus (`docs/adr/0022`, decision 3) — when
        // the key is in the tree; a build declaring focus on a node it has
        // not pushed yet is caught up by `resolve_regions`. The region
        // being left remembers what it held first, so entering it again
        // lands there.
        if key != self.focus {
            self.ring_from = None;
            self.region_held = false;
            // An Escape armed the editor it was pressed in, and only that
            // one (backlog C99).
            self.tab_armed = None;
            // A reach for an unbuilt row is the focus going there; it going
            // anywhere else first lets the reach go (ADR 0070).
            self.composite_reach = None;
        }
        if self.tree.any_region
            && let Some(k) = key
            && let Some(i) = self.tree.index_of(k)
        {
            let region = self.region_of(i);
            if region != self.region {
                self.remember_region_focus();
                self.region = region;
            }
        }
        let moved = self.focus != key;
        self.focus = key;
        self.edit.set_focus(edit_key);
        self.remember_composite_row();
        // A move between frames is placed against the frame it moved in
        // (backlog C125): Tab onto a row and Delete at once is the case a
        // place read only at the frame's end would miss. A build's tree
        // is half made, so a move during one is placed at its end.
        if moved && !self.building {
            self.note_focus_place();
        }
    }

    /// Whether the window's "Tab moves focus" toggle is on (backlog C99):
    /// a multiline editor whose Tab would type indentation walks the focus
    /// ring instead, as one declared `tab_moves_focus` does. Ctrl+M in
    /// such an editor flips it — Ctrl+Shift+M on macOS, where Monaco binds
    /// it, since Ctrl+M is Return in a Mac's text system — and an app reads
    /// it here to show a status label ("Tab moves focus"), as an editor
    /// does. Off when a window opens; it lasts as long as the window.
    pub fn tab_moves_focus(&self) -> bool {
        self.note_read(|| replay::Read::TabMovesFocus(self.tab_moves_focus));
        self.tab_moves_focus
    }

    /// Sets the window's "Tab moves focus" toggle, as the chord flips it —
    /// for an app that offers it as a menu item or a setting.
    pub fn set_tab_moves_focus(&mut self, on: bool) {
        if self.tab_moves_focus != on {
            self.tab_moves_focus = on;
            self.owe_frame("set_tab_moves_focus");
        }
    }

    /// Whether the press `kp` is the "Tab moves focus" chord where it
    /// means something: Ctrl+M (Ctrl+Shift+M on macOS) with a multiline
    /// editor focused whose Tab types. Anywhere else the chord is
    /// whoever's it always was — a terminal's Return, an app's shortcut.
    pub(crate) fn toggles_tab_focus(&self, kp: &crate::input::KeyPress) -> bool {
        let m = kp.mods;
        let shift = self.platform == crate::rules::Platform::MacOs;
        m.ctrl
            && !m.alt
            && !m.super_key
            && m.shift == shift
            && matches!(kp.code, crate::input::KeyCode::Char(c) if c.eq_ignore_ascii_case(&'m'))
            && self
                .edit
                .focused()
                .is_some_and(|k| self.edit.inserts_tab(k))
    }

    /// Asks for a Tab step (`forward`) / Shift-Tab step at the end of the
    /// frame being built. `focus_next` moves focus now, against the last
    /// finished tree — which is what a driver handling a key press between
    /// frames wants, and exactly what a *view* cannot use, since its own
    /// tree does not exist yet. A view asks with this instead and the step
    /// lands on the frame it is declaring.
    #[track_caller]
    pub fn request_focus_step(&mut self, forward: bool) {
        self.focus_command(Command::Step(forward));
        self.owe_frame("request_focus_step");
    }

    /// Declares a node focused this frame (None blurs at once). The
    /// declaration is edge-triggered: the node takes focus on the first
    /// frame it is declared and keeps being declared without effect
    /// afterwards, so a view that repeats it every frame (an app that
    /// owns its keyboard, a `keyFocus` prop) does not clobber the focus a
    /// Tab press or a click moved. Programmatic focus keeps the modality
    /// of the last input (it shows after keyboard use, not after a
    /// click). To move focus at any time, `set_focus`.
    pub fn set_key_focus(&mut self, key: Option<Key>) {
        let Some(k) = key else {
            self.set_focus(None);
            return;
        };
        if self.keeping() {
            self.keep_op(replay::Op::KeyFocus(k));
        }
        if !self.declared_focus.contains(&k) {
            self.declared_focus.push(k);
        }
        if !self.declared_focus_last.contains(&k) {
            self.focus_on_declaration(k);
        }
    }

    pub(super) fn focus_on_declaration(&mut self, k: Key) {
        if self.overridden_focus.contains(&k) {
            return;
        }
        self.request_view_focus(Some(k), self.focus_request_input());
    }

    /// The node holding keyboard focus (the same as `focus`; kept from
    /// when only key sinks and editors could).
    pub fn key_focus(&self) -> Option<Key> {
        // Reads in the view see a declaration immediately. Only its
        // side effects wait for the layout to settle.
        self.edit
            .pending_key_focus
            .as_ref()
            .map_or(self.focus, |(key, _)| *key)
    }

    /// The keys that declared key focus while the current frame was built
    /// (`set_key_focus`). The scene corpus's coverage derivation reads it:
    /// `keyFocus` leaves no mark on the tree, and the focus it takes is
    /// indistinguishable from the focus a click takes.
    #[cfg(feature = "conformance")]
    pub(crate) fn declared_focus(&self) -> &[Key] {
        &self.declared_focus
    }
}

/// Where the focused node last stood in a frame that had it (backlog
/// C136): what the frame that loses it falls back on.
#[derive(Clone, Debug)]
pub(crate) struct FocusHome {
    /// The node focused.
    key: Key,
    /// The live key sinks around it, nearest first.
    sinks: Vec<Key>,
    /// The composite it is an item of, or inside an item of: that
    /// composite recovers it (C125) or holds it on a row it did not build
    /// (ADR 0070), and the fallback leaves it alone while it is there.
    composite: Option<Key>,
}

impl Core {
    /// Reads where the focused node stands, for
    /// [`Self::recover_vanished_focus`]: run at the end of
    /// `note_focus_place`, when focus moves between frames and at each
    /// frame's end. A focus on a node the tree does not have keeps the
    /// home it had.
    pub(crate) fn note_focus_home(&mut self) {
        let Some(focus) = self.focus else {
            self.focus_home = None;
            return;
        };
        let Some(i) = self.focus_index() else {
            if self.focus_home.as_ref().is_some_and(|h| h.key != focus) {
                self.focus_home = None;
            }
            return;
        };
        let mut sinks = self
            .focus_home
            .take()
            .map(|home| home.sinks)
            .unwrap_or_default();
        sinks.clear();
        let mut n = self.tree.parent[i];
        while n != crate::tree::NIL {
            let j = n as usize;
            if self.tree.specs[j].events().on_key().is_some() && !self.tree.specs[j].disabled {
                sinks.push(self.tree.keys[j]);
            }
            n = self.tree.parent[j];
        }
        let composite = self.focus_place.as_ref().map(|p| p.container);
        self.focus_home = Some(FocusHome {
            key: focus,
            sinks,
            composite,
        });
    }

    /// At a frame's end, after every rule that moves focus on purpose (a
    /// composite's recovery, an item asked for, a modal's restore, a
    /// region's): a focus left on a node this frame no longer has — a
    /// page changed under the focused control — moves to the nearest key
    /// sink it had around it that the frame still has, and is dropped
    /// when none is, so a `keyFocus` shell takes it (backlog C136).
    /// Before, every key went nowhere until a click: there is no sink
    /// above a node that is not there. A focus the frame never had is left
    /// alone (a view focusing what the next frame builds), and so is one a
    /// composite still around it holds — on a row a windowed list scrolled
    /// out (ADR 0070), or reaching for one. The focus shows as it did: a
    /// removal is no new input.
    pub(crate) fn recover_vanished_focus(&mut self) {
        let Some(focus) = self.focus else { return };
        if self.focus_index().is_some() || self.composite_reach.is_some() {
            return;
        }
        let Some(home) = self.focus_home.take_if(|h| h.key == focus) else {
            return;
        };
        if home
            .composite
            .is_some_and(|c| self.tree.index_of(c).is_some())
        {
            self.focus_home = Some(home);
            return;
        }
        let sink = home.sinks.iter().copied().find(|&k| {
            self.tree.index_of(k).is_some_and(|j| {
                self.interactive(j)
                    && self.tree.specs[j].events().on_key().is_some()
                    && !self.tree.specs[j].disabled
            })
        });
        let visible = self.focus_visible;
        self.move_focus(sink);
        self.focus_visible = visible && sink.is_some();
    }
}
