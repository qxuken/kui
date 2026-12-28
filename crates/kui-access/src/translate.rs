//! The translation every bridge shares: the core's access tree as one
//! AccessKit `TreeUpdate`, AccessKit's action requests as the core's
//! `AccessRequest`, and the [`Feed`] that decides when a window's tree is
//! sent and carries its announcements.
//!
//! Nothing here touches a platform. The runner's bridge
//! (`kui-native/src/access_bridge.rs`) hands what it builds to
//! `accesskit_winit`; the host's ([`crate::HostBridge`]) to the platform
//! adapter on the host's own window.

use accesskit::{
    Action, ActionData, ActionRequest, Affine, Live as AkLive, Node, NodeId,
    Orientation as AkOrientation, Rect, Role as AkRole, TextDirection, TextPosition, TextSelection,
    Toggled, TreeId, TreeInfo, TreeUpdate,
};
use kui_core::{
    AccessAction, AccessNode, AccessRequest, AccessTree, Announcement, Assistive, Key, Live,
    Orientation, Role, TextPos,
};

/// What one window has told its platform adapter: whether a client is
/// listening, which tree went last, and the announcements standing in it.
/// The bridge owns the adapter; this owns when it is spoken to.
pub struct Feed {
    /// Assistive technology asked for the tree and has not gone away.
    active: bool,
    /// Tree hash, announcement generation and window scale last pushed.
    sent: Option<(u64, u64, u32)>,
    // Run fingerprints and semantic nodes in the last adapter update.
    // Forget removed IDs so reappearing children are sent in full.
    runs: Vec<(Key, u64)>,
    nodes: rustc_hash::FxHashMap<NodeId, Node>,
    next_runs: Vec<(Key, u64)>,
    /// The nodes standing in for the most recent announcing frame, and
    /// the generation counter that numbers them. AccessKit has no
    /// announcement API — its whole event surface is a tree update —
    /// so an announcement is delivered as a **live node the adapters
    /// see appear**, which is what every platform's live-region event
    /// is derived from.
    announced: Vec<(NodeId, String, Live)>,
    announce_gen: u64,
    /// The next synthetic node id, counting down from `u64::MAX`. A
    /// **fresh** id per announcement is the point: the adapters
    /// announce a live node on `node_added` unconditionally, but on
    /// `node_updated` only when its label changed — so reusing one id
    /// would swallow the same message said twice in a row. `Key` is a
    /// hash of a tree path and never issues from this end.
    next_id: u64,
}

impl Default for Feed {
    fn default() -> Self {
        Self::new()
    }
}

impl Feed {
    pub fn new() -> Self {
        Feed {
            active: false,
            sent: None,
            runs: Default::default(),
            nodes: Default::default(),
            next_runs: Default::default(),
            announced: Vec::new(),
            announce_gen: 0,
            next_id: u64::MAX,
        }
    }

    /// A client asked for the tree: the next [`Feed::publish`] sends all
    /// of it, whatever was sent before.
    pub fn activate(&mut self) {
        self.active = true;
        self.sent = None;
        self.runs.clear();
        self.nodes.clear();
    }

    /// The platform said the client left. Only `accesskit_unix` ever
    /// does; the macOS and Windows adapters take no deactivation handler
    /// (or never call it), so there the reading rises once and stays.
    pub fn deactivate(&mut self) {
        self.active = false;
        self.runs.clear();
        self.next_runs.clear();
        self.nodes.clear();
    }

    pub fn active(&self) -> bool {
        self.active
    }

    /// A client is listening and has not had a tree yet: the frame that
    /// sends one is owed, even if nothing on screen changed.
    pub fn owes_tree(&self) -> bool {
        self.active && self.sent.is_none()
    }

    /// The reading `env.system.assistive` carries: a client has asked
    /// for the tree, or none has.
    pub fn assistive(&self) -> Assistive {
        if self.active {
            Assistive::Listening
        } else {
            Assistive::None
        }
    }

    /// Hands `push` the tree when assistive technology is attached and
    /// the tree, or what was announced, differs from the last one sent.
    /// `said` is this frame's announcements, already taken from the core:
    /// a caller drains them every frame, listening or not.
    pub fn publish(
        &mut self,
        tree: &AccessTree,
        scale: f32,
        said: &[Announcement],
        push: impl FnOnce(TreeUpdate),
    ) {
        self.publish_tree(tree, None, scale, said, push);
    }

    /// Publish a core-built snapshot using its immutable run fingerprints.
    pub fn publish_snapshot(
        &mut self,
        snapshot: kui_core::access::AccessSnapshot<'_>,
        scale: f32,
        said: &[Announcement],
        push: impl FnOnce(TreeUpdate),
    ) {
        self.publish_tree(
            snapshot.tree(),
            Some(snapshot.run_hashes()),
            scale,
            said,
            push,
        );
    }

    fn publish_tree(
        &mut self,
        tree: &AccessTree,
        hashes: Option<&[u64]>,
        scale: f32,
        said: &[Announcement],
        push: impl FnOnce(TreeUpdate),
    ) {
        let mut hashes = hashes.map(|h| h.iter());
        if !self.active {
            return;
        }
        if !said.is_empty() {
            // The previous frame's announcement nodes go away as these
            // arrive, and not before: UIA's live-region event carries
            // no text, so the client reads the name back afterwards
            // and a node removed in the update it was announced in is
            // a race.
            self.announce_gen += 1;
            self.announced.clear();
            for a in said {
                self.next_id -= 1;
                self.announced
                    .push((NodeId(self.next_id), a.text.clone(), a.live));
            }
        }
        let stamp = (tree.hash, self.announce_gen, scale.to_bits());
        if self.sent == Some(stamp) {
            return;
        }
        self.next_runs.clear();
        // Stable text runs normally keep their position even when their bounds change.
        // Index the previous snapshot by key only if the run order actually changes.
        let mut by_key: Option<rustc_hash::FxHashMap<Key, u64>> = None;
        let mut update = translate_tree(tree, scale, &self.announced, |n, children, nodes| {
            for r in &n.runs {
                let id = NodeId(r.key.0);
                children.push(id);
                let hash = hashes.as_mut().map_or_else(
                    || r.platform_hash(),
                    |h| *h.next().expect("one fingerprint per run"),
                );
                let previous = match self.runs.get(self.next_runs.len()) {
                    Some(&(key, value)) if key == r.key => Some(value),
                    // A matching prefix exhausted the old snapshot. The rest is new.
                    None if by_key.is_none() => None,
                    _ => by_key
                        .get_or_insert_with(|| self.runs.iter().copied().collect())
                        .get(&r.key)
                        .copied(),
                };
                self.next_runs.push((r.key, hash));
                if previous != Some(hash) {
                    nodes.push((id, text_run(r)));
                }
            }
        });
        std::mem::swap(&mut self.runs, &mut self.next_runs);
        let mut previous = std::mem::take(&mut self.nodes);
        update.nodes.retain(|(id, node)| {
            if node.role() == AkRole::TextRun {
                return true;
            }
            if let Some(old) = previous.remove(id)
                && &old == node
            {
                self.nodes.insert(*id, old);
                return false;
            }
            self.nodes.insert(*id, node.clone());
            true
        });
        push(update);
        self.sent = Some(stamp);
    }
}

fn live_of(live: Live) -> AkLive {
    match live {
        Live::Off => AkLive::Off,
        Live::Polite => AkLive::Polite,
        Live::Assertive => AkLive::Assertive,
    }
}

fn pos_of(p: TextPosition) -> TextPos {
    TextPos {
        run: Key(p.node.0),
        character: p.character_index,
    }
}

fn ak_pos(p: TextPos) -> TextPosition {
    TextPosition {
        node: NodeId(p.run.0),
        character_index: p.character,
    }
}

/// The platform role of a node: the one table every bridge reads, so a
/// role added to the core gets its arm here once.
pub fn role_of(n: &AccessNode) -> AkRole {
    match n.role {
        // A live region with no role of its own is ARIA's `status`: an
        // AXGroup with the AXApplicationStatus subrole on macOS, rather
        // than a bare group.
        Role::Group if n.live != Live::Off => AkRole::Status,
        Role::None | Role::Line => AkRole::Unknown,
        Role::Button => AkRole::Button,
        Role::Checkbox => AkRole::CheckBox,
        Role::Radio => AkRole::RadioButton,
        Role::Switch => AkRole::Switch,
        Role::Slider => AkRole::Slider,
        Role::Tab => AkRole::Tab,
        Role::TabList => AkRole::TabList,
        Role::Link => AkRole::Link,
        Role::Heading => AkRole::Heading,
        Role::List => AkRole::List,
        Role::ListItem => AkRole::ListItem,
        Role::Image => AkRole::Image,
        Role::Dialog => AkRole::Dialog,
        Role::Group => AkRole::Group,
        // `accesskit_macos` 0.27 spells these three AXRadioGroup,
        // AXMenu and AXMenuItem (docs/adr/0007).
        Role::RadioGroup => AkRole::RadioGroup,
        Role::Menu => AkRole::Menu,
        Role::MenuItem => AkRole::MenuItem,
        Role::Terminal => AkRole::Terminal,
        Role::Window => AkRole::Window,
        Role::TitleBar => AkRole::TitleBar,
        Role::StaticText => AkRole::Label,
        Role::TextInput => AkRole::TextInput,
        Role::MultilineTextInput => AkRole::MultilineTextInput,
        Role::PasswordInput => AkRole::PasswordInput,
        Role::ScrollView => AkRole::ScrollView,
        // A table of cells (ADR 0070); one whose cells take focus is a
        // reader's grid.
        Role::Table if n.cells_focus => AkRole::Grid,
        Role::Table => AkRole::Table,
        Role::Row => AkRole::Row,
        Role::Cell if n.cells_focus => AkRole::GridCell,
        Role::Cell => AkRole::Cell,
        Role::ColumnHeader => AkRole::ColumnHeader,
        Role::RowHeader => AkRole::RowHeader,
        // Read-only bars (backlog F267): with no number a progress
        // indicator is busy (AT-SPI's indeterminate state).
        Role::Progress => AkRole::ProgressIndicator,
        Role::Meter => AkRole::Meter,
    }
}

fn action_of(action: AccessAction) -> Action {
    match action {
        AccessAction::Click => Action::Click,
        AccessAction::Focus => Action::Focus,
        AccessAction::Blur => Action::Blur,
        AccessAction::SetValue => Action::SetValue,
        AccessAction::Increment => Action::Increment,
        AccessAction::Decrement => Action::Decrement,
        AccessAction::ScrollIntoView => Action::ScrollIntoView,
        AccessAction::ScrollUp => Action::ScrollUp,
        AccessAction::ScrollDown => Action::ScrollDown,
        AccessAction::ScrollLeft => Action::ScrollLeft,
        AccessAction::ScrollRight => Action::ScrollRight,
        AccessAction::SetTextSelection => Action::SetTextSelection,
        AccessAction::ReplaceSelectedText => Action::ReplaceSelectedText,
    }
}

/// A platform's action request as the core's. Expand and Collapse are
/// a click: a node carries `expanded` because clicking it shows or
/// hides something (a disclosure, a select's list), and UIA's
/// ExpandCollapse pattern — the only one AccessKit gives such a node,
/// in place of Invoke — asks for the state it does not have yet, which
/// AccessKit checks before it sends. They were dropped, so a
/// disclosure could not be opened from Narrator.
pub fn request_of(req: ActionRequest) -> Option<AccessRequest> {
    let action = match req.action {
        Action::Click | Action::Expand | Action::Collapse => AccessAction::Click,
        Action::Focus => AccessAction::Focus,
        Action::Blur => AccessAction::Blur,
        Action::SetValue => AccessAction::SetValue,
        Action::Increment => AccessAction::Increment,
        Action::Decrement => AccessAction::Decrement,
        Action::ScrollIntoView => AccessAction::ScrollIntoView,
        Action::ScrollUp => AccessAction::ScrollUp,
        Action::ScrollDown => AccessAction::ScrollDown,
        Action::ScrollLeft => AccessAction::ScrollLeft,
        Action::ScrollRight => AccessAction::ScrollRight,
        Action::SetTextSelection => AccessAction::SetTextSelection,
        Action::ReplaceSelectedText => AccessAction::ReplaceSelectedText,
        _ => return None,
    };
    let mut out = AccessRequest::new(Key(req.target_node.0), action);
    match req.data {
        Some(ActionData::Value(s)) => out.value = Some(s.to_string()),
        Some(ActionData::NumericValue(n)) => out.value = Some(n.to_string()),
        Some(ActionData::SetTextSelection(sel)) => {
            out.anchor = Some(pos_of(sel.anchor));
            out.focus = Some(pos_of(sel.focus));
        }
        _ => {}
    }
    Some(out)
}

fn rect_of(r: kui_core::Rect) -> Rect {
    Rect {
        x0: r.x as f64,
        y0: r.y as f64,
        x1: (r.x + r.w) as f64,
        y1: (r.y + r.h) as f64,
    }
}

/// The whole tree as one update. Rects are logical px in viewport
/// coordinates; the root carries the scale so the platform sees
/// physical px. An editor's runs become `TextRun` children, ahead of
/// its semantic children. `said` are the standing announcement nodes
/// ([`Feed`] keeps them), hung off the root.
pub fn tree_update(tree: &AccessTree, scale: f32, said: &[(NodeId, String, Live)]) -> TreeUpdate {
    translate_tree(tree, scale, said, |n, children, nodes| {
        for r in &n.runs {
            let id = NodeId(r.key.0);
            children.push(id);
            nodes.push((id, text_run(r)));
        }
    })
}

fn text_run(r: &kui_core::AccessRun) -> Node {
    let mut run = Node::new(AkRole::TextRun);
    run.set_value(r.text.as_str());
    run.set_bounds(rect_of(r.rect));
    run.set_character_lengths(r.char_lengths.clone());
    // Kui stores left edges relative to the clipped bounds. AccessKit
    // measures from the leading edge in the run's direction.
    let mut positions = r.char_positions.clone();
    if r.rtl {
        for (x, width) in positions.iter_mut().zip(&r.char_widths) {
            *x = r.rect.w - (*x + width);
        }
    }
    run.set_character_positions(positions);
    run.set_character_widths(r.char_widths.clone());
    run.set_word_starts(r.word_starts.clone());
    run.set_text_direction(if r.rtl {
        TextDirection::RightToLeft
    } else {
        TextDirection::LeftToRight
    });
    run
}

fn translate_tree(
    tree: &AccessTree,
    scale: f32,
    said: &[(NodeId, String, Live)],
    mut runs: impl FnMut(&AccessNode, &mut Vec<NodeId>, &mut Vec<(NodeId, Node)>),
) -> TreeUpdate {
    let root_key = tree.root().map_or(Key::ROOT, |r| r.key);
    let root = NodeId(root_key.0);
    let mut nodes = Vec::with_capacity(tree.nodes.len().max(1));
    if tree.nodes.is_empty() {
        // No frame yet: a bare window, so the platform has a root.
        nodes.push((root, Node::new(AkRole::Window)));
    }
    // The tree is flat. Scanning it for every node's children makes even
    // a window of plain labels quadratic. Collect siblings in tree order
    // and move each list into its parent, after any editor runs.
    let mut by_parent = rustc_hash::FxHashMap::<Key, Vec<NodeId>>::default();
    for child in &tree.nodes {
        if let Some(parent) = child.parent {
            by_parent
                .entry(parent)
                .or_default()
                .push(NodeId(child.key.0));
        }
    }
    for n in &tree.nodes {
        let role = role_of(n);
        let mut node = Node::new(role);
        if let Some(name) = &n.name {
            node.set_label(name.as_str());
        }
        if let Some(d) = &n.description {
            node.set_description(d.as_str());
        }
        // Already cut to the node's clip in the core (F93): AccessKit's
        // hit test reads raw bounds, and `clips_children` cannot say it
        // (an escaping float is the clipper's semantic child, and a
        // plain clip box is not a node at all).
        node.set_bounds(rect_of(n.rect));
        if n.role == Role::Window {
            node.set_transform(Affine::scale(scale as f64));
        }
        let mut children: Vec<NodeId> = Vec::with_capacity(n.runs.len());
        runs(n, &mut children, &mut nodes);
        // A child index change is an update to that child in AccessKit.
        // Keep an early line rewrapping from moving thousands of later
        // siblings. Generic containers are transparent to text ranges.
        if n.runs.len() > 256 {
            let mut groups = Vec::new();
            let mut start = 0;
            while start < n.runs.len() {
                let bucket = n.runs[start].line / 32;
                let count = n.runs[start..]
                    .iter()
                    .take_while(|r| r.line / 32 <= bucket)
                    .count();
                let group = NodeId(n.key.str("\u{1}text-block").index(bucket as u64).0);
                let mut container = Node::new(AkRole::GenericContainer);
                container.set_children(children[start..start + count].to_vec());
                nodes.push((group, container));
                groups.push(group);
                start += count;
            }
            children = groups;
        }
        if let Some(semantic) = by_parent.remove(&n.key) {
            if children.is_empty() {
                children = semantic;
            } else {
                children.extend(semantic);
            }
        }
        if n.key == root_key {
            // The standing announcements hang off the root, after
            // everything the view declared: a reader walking to the end
            // of the window finds the last status message there, which
            // is what an ARIA `status` region is.
            children.extend(said.iter().map(|(id, _, _)| *id));
        }
        node.set_children(children);
        for a in n.action_list() {
            node.add_action(action_of(a));
        }
        if let Some(v) = &n.value {
            node.set_value(v.as_str());
        } else if role == AkRole::Label
            && let Some(name) = &n.name
        {
            // A `Label`'s name is its *value* to AccessKit
            // (`label_comes_from_value`): UIA's Name and AT-SPI's
            // name read the value alone, so a static text with only a
            // label was nameless on Windows and Linux — every line of
            // text, a list row's content, a drawn title. macOS reads
            // the label first and the value after, the same string.
            node.set_value(name.as_str());
        }
        if let (Some(anchor), Some(focus)) = (n.anchor, n.focus) {
            node.set_text_selection(TextSelection {
                anchor: ak_pos(anchor),
                focus: ak_pos(focus),
            });
        }
        if n.mixed {
            node.set_toggled(Toggled::Mixed);
        } else if let Some(c) = n.checked {
            node.set_toggled(if c { Toggled::True } else { Toggled::False });
        }
        // `toggled` and `selected` are different states to AccessKit:
        // a switch is on, a tab is the current one. Both are absent
        // rather than false where the concept does not apply.
        if let Some(c) = n.selected {
            node.set_selected(c);
        }
        if n.multiselectable {
            node.set_multiselectable();
        }
        if let Some(c) = n.expanded {
            node.set_expanded(c);
        }
        // How a composite arranges its items, so the platform can say
        // so (macOS AXOrientation). Derived from the container's `dir`
        // (docs/adr/0007-composite-keyboard-patterns.md).
        if let Some(o) = n.orientation {
            node.set_orientation(match o {
                Orientation::Horizontal => AkOrientation::Horizontal,
                Orientation::Vertical => AkOrientation::Vertical,
            });
        }
        // AccessKit puts the count on the container and the
        // zero-based ordinal on the item (see `AccessNode::set_size`).
        if let Some(p) = n.pos_in_set {
            node.set_position_in_set(p);
        }
        // A table's rows and columns, and a list's rows (ADR 0070):
        // what a reader announces moving through them, and how it
        // finds a cell's column header (by its column index).
        if let Some(v) = n.row_index {
            node.set_row_index(v);
        }
        if let Some(v) = n.column_index {
            node.set_column_index(v);
        }
        if let Some(v) = n.row_count {
            node.set_row_count(v);
        }
        if let Some(v) = n.column_count {
            node.set_column_count(v);
        }
        if let Some(sz) = n.set_size {
            node.set_size_of_set(sz);
        }
        if n.disabled {
            node.set_disabled();
        }
        if n.modal {
            // aria-modal: a reader confines its cursor to this node
            // (docs/adr/0003-modal-surfaces.md).
            node.set_modal();
        }
        if let Some(v) = n.number {
            node.set_numeric_value(v as f64);
        }
        if let Some(v) = n.min {
            node.set_min_numeric_value(v as f64);
        }
        if let Some(v) = n.max {
            node.set_max_numeric_value(v as f64);
        }
        if let Some(v) = n.step {
            node.set_numeric_value_step(v as f64);
        }
        if let Some(s) = n.scroll {
            node.set_scroll_x(s.x as f64);
            node.set_scroll_x_min(0.0);
            node.set_scroll_x_max(s.max_x as f64);
            node.set_scroll_y(s.y as f64);
            node.set_scroll_y_min(0.0);
            node.set_scroll_y_max(s.max_y as f64);
        }
        if n.live != Live::Off {
            // Liveness inherits down the subtree inside
            // `accesskit_consumer`, so the string a reader hears is
            // the changed descendant's name — kui sets it exactly
            // where the view declared it (ADR 0008, decision 3).
            node.set_live(live_of(n.live));
        }
        nodes.push((NodeId(n.key.0), node));
    }
    for (id, text, live) in said {
        // `Status`, not `Label`: on macOS a `Role::Label`'s announcement
        // is derived from its *value* rather than its label
        // (`label_comes_from_value`), so a live label never speaks.
        let mut node = Node::new(AkRole::Status);
        node.set_label(text.as_str());
        node.set_live(live_of(*live));
        nodes.push((*id, node));
    }
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo::new(root)),
        tree_id: TreeId::ROOT,
        focus: NodeId(tree.focus.unwrap_or(root_key).0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kui_core::{Core, NodeSpec, Size, TextStyle};

    #[test]
    fn multiselectable_lists_and_tables_keep_independent_checkmarks() {
        for (role, child, focus, container, item) in [
            (
                Role::List,
                Role::ListItem,
                false,
                AkRole::List,
                AkRole::ListItem,
            ),
            (Role::Table, Role::Cell, false, AkRole::Table, AkRole::Cell),
            (
                Role::Table,
                Role::Cell,
                true,
                AkRole::Grid,
                AkRole::GridCell,
            ),
        ] {
            let mut core = Core::new();
            for multiple in [false, true] {
                let mut ui = core.frame(Size::new(400., 200.), 1.);
                let spec = NodeSpec::column().role(role);
                let spec = if multiple {
                    spec.multiselectable()
                } else {
                    spec
                };
                ui.with(spec, |ui| {
                    let children = |ui: &mut kui_core::Ui<'_>| {
                        let spec = NodeSpec::row().role(child);
                        let spec = if focus { spec.focusable() } else { spec };
                        ui.leaf_keyed("plain", spec.clone());
                        ui.leaf_keyed("off", spec.clone().checked(false));
                        ui.leaf_keyed("on", spec.checked(true).selected(true));
                    };
                    if role == Role::Table {
                        ui.with(NodeSpec::row().role(Role::Row).selected(true), children);
                    } else {
                        children(ui);
                    }
                });
                ui.finish();

                let update = tree_update(core.access_tree(), 1., &[]);
                let mut nodes = update.nodes.iter().map(|(_, node)| node);
                let collection = nodes.clone().find(|n| n.role() == container).unwrap();
                assert_eq!(collection.is_multiselectable(), multiple, "{container:?}");
                let checks: Vec<_> = nodes
                    .clone()
                    .filter(|n| n.role() == item)
                    .map(|n| n.toggled())
                    .collect();
                assert_eq!(
                    checks,
                    [None, Some(Toggled::False), Some(Toggled::True)],
                    "{item:?}"
                );
                let picked = if role == Role::Table {
                    AkRole::Row
                } else {
                    AkRole::ListItem
                };
                assert!(nodes.any(|n| n.role() == picked && n.is_selected() == Some(true)));
            }
        }
    }

    #[test]
    fn dense_labels_keep_sibling_order_and_publish_every_change() {
        let mut core = Core::new();
        let mut feed = Feed::new();
        feed.activate();
        for frame in 0..2 {
            let mut ui = core.frame(Size::new(1280., 800.), 1.);
            for row in 0..40 {
                ui.with(NodeSpec::row().role(Role::Group).size(1280., 20.), |ui| {
                    for col in 0..32 {
                        ui.text(&format!("{frame}{row:02}{col:02}"), TextStyle::new(10.));
                    }
                });
            }
            ui.finish();
            let mut update = None;
            feed.publish_snapshot(core.access_snapshot(), 1., &[], |u| update = Some(u));
            let update = update.expect("changing all labels must update the adapter");
            let mut labels = update
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == AkRole::Label)
                .map(|(_, n)| n.label().unwrap());
            for row in 0..40 {
                for col in 0..32 {
                    assert_eq!(labels.next().unwrap(), format!("{frame}{row:02}{col:02}"));
                }
            }
            assert!(labels.next().is_none());
            if frame == 0 {
                let tree = core.access_tree();
                for (id, node) in &update.nodes {
                    if !node.children().is_empty() {
                        let expected = tree.children(Key(id.0)).map(|n| NodeId(n.key.0));
                        assert!(node.children().iter().copied().eq(expected));
                    }
                }
            }
        }
    }

    #[test]
    fn rtl_character_offsets_start_at_the_right_edge_and_end_at_the_newline() {
        let mut core = Core::new();
        let mut ui = core.frame(Size::new(400., 200.), 1.);
        ui.text_edit(
            "doc",
            "אבגדה\nsecond",
            &kui_core::EditOptions {
                multiline: true,
                ..Default::default()
            },
            NodeSpec::column().width(300.),
        );
        ui.finish();
        let update = tree_update(core.access_tree(), 1., &[]);
        let (_, run) = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == AkRole::TextRun)
            .unwrap();
        assert_eq!(run.text_direction(), Some(TextDirection::RightToLeft));
        let positions = run.character_positions().unwrap();
        assert_eq!(positions.len(), 6);
        assert!(positions[0].abs() < 0.001, "{positions:?}");
        assert!(positions.windows(2).all(|w| w[0] <= w[1]));
        assert!((positions[5] as f64 - run.bounds().unwrap().width()).abs() < 0.001);
    }

    /// A static text reaches every platform with its words: AccessKit
    /// names a `Label` by its value, which is what UIA's Name and
    /// AT-SPI's name read, so the text is the value as well as the
    /// label. A row's text was nameless under UI Automation, and so
    /// was every line of text in every window.
    #[test]
    fn a_static_text_is_named_by_its_value() {
        let mut core = Core::new();
        let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
        ui.text("Hello", TextStyle::new(14.0));
        ui.leaf_keyed("b", NodeSpec::row().on_click("b").label("Save"));
        ui.finish();
        let update = tree_update(core.access_tree(), 1.0, &[]);
        let label = update
            .nodes
            .iter()
            .map(|(_, n)| n)
            .find(|n| n.role() == AkRole::Label)
            .expect("a Label for the text");
        assert_eq!(label.value(), Some("Hello"));
        assert_eq!(label.label(), Some("Hello"));
        // A button keeps its name where its role reads it, and no value.
        let button = update
            .nodes
            .iter()
            .map(|(_, n)| n)
            .find(|n| n.role() == AkRole::Button)
            .expect("a Button");
        assert_eq!((button.label(), button.value()), (Some("Save"), None));
    }

    /// The read-only bars (backlog F267): a progress bar is AccessKit's
    /// progress indicator with its numbers, a busy one carries none —
    /// AT-SPI's indeterminate — and a meter is a meter.
    #[test]
    fn a_progress_bar_is_a_progress_indicator() {
        use kui_core::Role;
        let mut core = Core::new();
        let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
        let bar = |role, label| NodeSpec::row().role(role).label(label).size(50.0, 4.0);
        ui.leaf_keyed(
            "a",
            bar(Role::Progress, "Upload").value_now(3.0).value_max(8.0),
        );
        ui.leaf_keyed("b", bar(Role::Progress, "Connecting"));
        ui.leaf_keyed("c", bar(Role::Meter, "Battery").value_now(80.0));
        ui.finish();
        let update = tree_update(core.access_tree(), 1.0, &[]);
        let named = |name| {
            update
                .nodes
                .iter()
                .map(|(_, n)| n)
                .find(|n| n.label() == Some(name))
                .expect(name)
        };
        let up = named("Upload");
        assert_eq!(up.role(), AkRole::ProgressIndicator);
        assert_eq!(
            (up.numeric_value(), up.max_numeric_value()),
            (Some(3.0), Some(8.0))
        );
        let busy = named("Connecting");
        assert_eq!(
            (busy.role(), busy.numeric_value()),
            (AkRole::ProgressIndicator, None)
        );
        assert_eq!(named("Battery").role(), AkRole::Meter);
    }

    /// UIA's Expand and Collapse reach the node as the click that
    /// shows or hides what it discloses; an action kui has no answer
    /// for still reaches nothing.
    #[test]
    fn expand_and_collapse_are_a_click() {
        let req = |action| ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: NodeId(7),
            data: None,
        };
        for a in [Action::Click, Action::Expand, Action::Collapse] {
            let out = request_of(req(a)).expect("a request");
            assert_eq!(
                (out.key, out.action),
                (Key(7), AccessAction::Click),
                "{a:?}"
            );
        }
        assert!(request_of(req(Action::ShowContextMenu)).is_none());
    }

    #[test]
    fn a_virtual_editor_survives_sparse_updates_and_reactivation() {
        use accesskit_consumer::{NodeRef, Tree, TreeChangeHandler};
        use std::sync::Arc;

        struct Changes;
        impl TreeChangeHandler for Changes {
            fn node_added(&mut self, _: &NodeRef) {}
            fn node_updated(&mut self, _: &NodeRef, _: &NodeRef) {}
            fn focus_moved(&mut self, _: Option<&NodeRef>, _: Option<&NodeRef>) {}
            fn node_removed(&mut self, _: &NodeRef) {}
        }

        let mut core = Core::new();
        let mut feed = Feed::new();
        feed.activate();
        let tail: Arc<[Arc<str>]> = (0..320)
            .map(|i| Arc::from(format!("Строка {i} 🐈")))
            .collect();
        let mut platform: Option<Tree> = None;
        let expanded = "x".repeat(kui_core::access::RUN_CHARS + 1);
        for (index, (text, include_tail)) in [
            ("a", true),
            (expanded.as_str(), true),
            ("b", false),
            ("c", true),
            ("c", true),
        ]
        .into_iter()
        .enumerate()
        {
            if index == 4 {
                feed.activate();
                platform = None;
            }
            let mut ui = core.frame(Size::new(400.0, 240.0), 1.0);
            let key = ui.with_keyed(
                "editor",
                NodeSpec::column()
                    .role(Role::MultilineTextInput)
                    .on_key("edit"),
                |ui| {
                    ui.text_in(
                        NodeSpec::row().role(Role::Line).caret(1),
                        text,
                        TextStyle::new(14.0),
                    );
                    if include_tail {
                        ui.virtual_editor_lines(tail.clone());
                    }
                },
            );
            ui.finish();
            let snapshot = core.access_snapshot();
            let tree = snapshot.tree();
            let expected: Vec<_> = tree
                .nodes
                .iter()
                .flat_map(|n| n.runs.iter().map(|r| r.platform_hash()))
                .collect();
            assert_eq!(snapshot.run_hashes(), expected);
            let editor = tree.get(key).unwrap();
            let full_text = editor.value.as_ref().unwrap();
            let mut pushed = false;
            feed.publish_snapshot(snapshot, 1.0, &[], |update| {
                pushed = true;
                if index == 1 {
                    let first_line = editor.runs.iter().filter(|run| run.line == 0).count();
                    assert!(first_line > 1, "the edit shifts the unchanged tail runs");
                    assert_eq!(
                        update
                            .nodes
                            .iter()
                            .filter(|(_, n)| n.role() == AkRole::TextRun)
                            .count(),
                        first_line
                    );
                }
                if let Some(platform) = &mut platform {
                    platform.update_and_process_changes(update, &mut Changes);
                } else {
                    platform = Some(Tree::new(update, true));
                }
            });
            assert!(pushed);
            let node = platform
                .as_ref()
                .unwrap()
                .state()
                .node_by_tree_local_id(NodeId(key.0), TreeId::ROOT)
                .unwrap();
            assert_eq!(&node.document_range().text(), full_text);
            assert_eq!(
                node.text_selection().unwrap().to_text_selection().focus,
                ak_pos(editor.focus.unwrap())
            );
        }
    }

    /// The feed is silent until a client asks, sends the whole tree on
    /// the ask, and after that only a frame whose tree or announcements
    /// changed: a frame that changed nothing pushes nothing.
    #[test]
    fn the_feed_sends_on_the_ask_and_on_change_alone() {
        let mut core = Core::new();
        let frame = |core: &mut Core, label: &str| {
            let mut ui = core.frame(Size::new(200.0, 100.0), 2.0);
            ui.leaf_keyed("b", NodeSpec::row().on_click("b").label(label));
            ui.finish();
        };
        frame(&mut core, "Save");
        let mut feed = Feed::new();
        let mut pushed = 0;
        feed.publish(core.access_tree(), 2.0, &[], |_| pushed += 1);
        assert_eq!(
            (pushed, feed.assistive()),
            (0, Assistive::None),
            "nobody asked"
        );

        feed.activate();
        assert!(feed.owes_tree());
        feed.publish(core.access_tree(), 2.0, &[], |u| {
            pushed += 1;
            assert!(u.tree.is_some(), "the first update is a whole tree");
        });
        assert_eq!((pushed, feed.owes_tree()), (1, false));
        assert_eq!(feed.assistive(), Assistive::Listening);

        frame(&mut core, "Save");
        feed.publish(core.access_tree(), 2.0, &[], |_| pushed += 1);
        assert_eq!(pushed, 1, "the same tree again is silent");

        let said = [Announcement {
            text: "Saved".into(),
            live: Live::Polite,
        }];
        feed.publish(core.access_tree(), 2.0, &said, |u| {
            pushed += 1;
            let status = u.nodes.iter().find(|(_, n)| n.role() == AkRole::Status);
            assert_eq!(status.and_then(|(_, n)| n.label()), Some("Saved"));
        });
        assert_eq!(pushed, 2, "an announcement is a change");

        frame(&mut core, "Saved");
        feed.publish(core.access_tree(), 2.0, &[], |_| pushed += 1);
        assert_eq!(pushed, 3, "so is a new name");
    }
}
