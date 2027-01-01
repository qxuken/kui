//! Input dispatch: one event in, the UI events it resolved to out.
//!
//! `handle_input` routes pointer, wheel, key, text and access events
//! against the last finished frame — its hit regions, edit buffers and
//! focus — and stamps each result with this window. Focus motion itself
//! lives in `focus`, the arrow-key patterns in `composites`.

use super::*;
use crate::input::Target;
use crate::window::DismissReason;

pub(super) struct HeldKey {
    press: KeyPress,
    frame: u64,
    pub(super) sink: Key,
    pub(super) owner: Option<fills::Placement>,
}

impl Core {
    /// Abandon transient input when a driver loses its input stream.
    /// Cancel primary gestures without a click or drag end. Release paired
    /// keys and non-primary captures so retained handlers never stay held.
    /// Keep editor focus and changes the app has already accepted.
    pub fn cancel_input(&mut self) {
        self.release_held_keys();
        self.tab_armed = None;
        self.pressed_mods = None;
        self.press_opened = None;
        self.interaction.primary_press_frame = 0;
        self.edit.dragging = None;
        self.select_dragging = None;
        self.press_slop = None;
        self.drag_follow = None;
        self.interaction.scrollbar_drag = None;
        self.interaction.lent_drag = None;
        let mut discarded = Vec::new();
        self.interaction.release_primary(&mut discarded);
        let mut releases = Vec::new();
        let n = self.interaction.release_buttons(&mut releases);
        self.attach_pointer(&mut releases, n);
        self.pending.append(&mut releases);
        self.scroll_latch = Default::default();
        self.pinch_latch = Default::default();
        self.wheel_turns = [None; 2];
        if let Some(key) = self.edit.focused()
            && self.edit.preedit(key).is_some()
        {
            self.edit_with_fonts(|edit, fs| edit.set_preedit(key, "", None, fs));
        }
        // Retained handlers need the transition too. Replaying an already
        // empty cursor or modifiers on reconnect cannot produce it again.
        self.interaction
            .handle(InputEvent::Modifiers(Default::default()), &mut self.pending);
        self.interaction
            .handle(InputEvent::CursorLeft, &mut self.pending);
        self.request_frame();
    }

    /// Starts a primary press from a completed tap at the current cursor.
    /// A button can use what was typed into the focused editor, so it sees
    /// the marked text as a committed change before it gets the click.
    /// Tapping another editor uses the ordinary focus and cancellation path.
    pub fn handle_tap_press(&mut self) -> Vec<UiEvent> {
        let mut events = Vec::new();
        if let Some(note) = self.edit.focused()
            && let Some(text) = self.edit.preedit(note)
            && let Some(point) = self.interaction.cursor()
            && !matches!(self.interaction.target_at(point), Some(Target::Bar(_)))
            && let Some(hit) = self.interaction.press_hit_at(point)
            && hit.payload.is_some()
            && self.within_modal(hit.key)
            && let Some(i) = self.tree.index_of(hit.key)
            && crate::access::derived_role(&self.tree, i) == Some(crate::access::Role::Button)
        {
            events = self.handle_input(InputEvent::Commit(text.to_owned()));
        }
        events.extend(self.handle_input(InputEvent::mouse_down(1)));
        events
    }

    /// Feeds one input event; returns any UI events it resolved to,
    /// hit-tested against the previous frame's layout.
    pub fn handle_input(&mut self, ev: InputEvent) -> Vec<UiEvent> {
        if self.menu.is_none()
            && matches!(
                &ev,
                InputEvent::MouseDown { .. }
                    | InputEvent::KeyDown(_)
                    | InputEvent::Key(..)
                    | InputEvent::Commit(_)
                    | InputEvent::Scroll(_)
                    | InputEvent::ScrollGesture { .. }
                    | InputEvent::Wheel { .. }
            )
        {
            self.spelling_menu = None;
        }
        // The next frame's reason (backlog F111).
        self.trace_input(&ev);
        self.perf_input(&ev);
        // The modifiers this input was made under, for a focus move or a
        // click it makes to carry (backlog C101's facts): a key's own —
        // the raw press, or the press an editing key is the second channel
        // of — else the pointer's held ones.
        // Preserve OS repeat through both channels of the same press.
        let repeated = match &ev {
            InputEvent::KeyDown(kp) => kp.repeat,
            InputEvent::Key(..) | InputEvent::Text(_) => self.repeated_key.is_some(),
            InputEvent::Paste { .. } | InputEvent::Commit(_) => self
                .pending_paste
                .as_ref()
                .is_some_and(|request| request.input.source.key_repeat),
            _ => false,
        };
        self.repeated_key = match &ev {
            InputEvent::KeyDown(kp) if kp.repeat => Some(kp.code),
            _ => None,
        };
        self.input_mods = match &ev {
            InputEvent::KeyDown(kp) => kp.mods,
            InputEvent::Key(_, m) => self.pressed_mods.unwrap_or(crate::input::KeyMods {
                shift: m.shift,
                ctrl: m.ctrl,
                alt: false,
                super_key: m.doc && self.platform == crate::rules::Platform::MacOs,
            }),
            _ => self.interaction.modifiers(),
        };
        // What a focus move this input makes is reported as (DX18).
        let by = match &ev {
            InputEvent::CursorMoved(_)
            | InputEvent::CursorLeft
            | InputEvent::MouseDown { .. }
            | InputEvent::MouseUp { .. }
            | InputEvent::Scroll(_)
            | InputEvent::ScrollGesture { .. }
            | InputEvent::Wheel { .. }
            | InputEvent::Pinch { .. } => "pointer",
            InputEvent::Access(_) => "assistive",
            InputEvent::Key(..)
            | InputEvent::KeyDown(_)
            | InputEvent::KeyUp(_)
            | InputEvent::Text(_)
            | InputEvent::Commit(_)
            | InputEvent::Preedit(..) => "keyboard",
            _ => "program",
        };
        // A move the app made since the last report — `set_focus`,
        // `set_key_focus`, a handler's verb (ADR 0036) — with no frame
        // finished since to report it: the program's, and before this
        // input's own, which would otherwise carry this input's `by`
        // (DX18, the alpha.22 regression pass).
        let mut moved = Vec::new();
        self.report_focus("program", &mut moved);
        // The devtools' chords are acted on before anything is routed
        // (ADR 0024, decision 4): the press goes no further, and what
        // was pending still goes out.
        self.drain_timers();
        // A Force Touch event can deepen an existing press even when its
        // first stage was consumed by a menu or a modal dismissal.
        if matches!(
            ev,
            InputEvent::MouseDown {
                button: MouseButton::Primary,
                ..
            }
        ) {
            self.interaction.primary_retired = false;
            self.interaction.primary_press_frame = self.frame_no;
        }
        let primary_up = matches!(
            ev,
            InputEvent::MouseUp {
                button: MouseButton::Primary
            }
        );
        // Continuations keep the frame of the original interaction even
        // when their target changes. This includes resulting focus reports.
        let gesture_frame = |frame: &mut u64, begins: bool| {
            if begins || *frame == 0 {
                *frame = self.frame_no;
            }
            *frame
        };
        let continued = match &ev {
            InputEvent::ScrollGesture { begins, .. } | InputEvent::Wheel { begins, .. } => {
                gesture_frame(&mut self.scroll_frame, *begins)
            }
            InputEvent::Scroll(_) => gesture_frame(&mut self.scroll_frame, true),
            InputEvent::DragFiles { .. } => *self.file_drag_frame.get_or_insert(self.frame_no),
            InputEvent::DropFiles { .. } | InputEvent::DragCancel => {
                self.file_drag_frame.take().unwrap_or_default()
            }
            InputEvent::Pinch { begins, .. } => gesture_frame(&mut self.pinch_frame, *begins),
            InputEvent::ForceClick(_) => self.interaction.primary_press_frame,
            InputEvent::Paste { .. } | InputEvent::Commit(_) => self
                .pending_paste
                .as_ref()
                .map_or(0, |request| request.input.source.frame),
            _ => 0,
        };
        self.active_input = InputStamp {
            frame: if self.interaction.primary_press_frame != 0
                && (primary_up || matches!(ev, InputEvent::CursorMoved(_)))
            {
                self.interaction.primary_press_frame
            } else if continued == 0 {
                self.frame_no
            } else {
                continued
            },
            key_repeat: repeated,
        };
        let caret = (self.edit.caret_stamp(), self.edit.caret_moved);
        let paste_input = if matches!(ev, InputEvent::Paste { .. } | InputEvent::Commit(_)) {
            self.pending_paste.as_ref().map(|p| p.input.clone())
        } else {
            None
        };
        let stamp_input = |events: &mut [UiEvent]| {
            if let Some(input) = &paste_input {
                for event in events {
                    input.stamp(event);
                }
            } else if repeated || continued != 0 {
                for event in events {
                    event.key_repeat |= repeated;
                    if event.input_frame == 0 {
                        event.input_frame = continued;
                    }
                }
            }
        };
        let mut out = if self.devtools_intercept(&ev) {
            std::mem::take(&mut self.pending)
        } else {
            // route_input starts with previously queued events. Only
            // direct output of this press inherits its repeat flag.
            let queued = self.pending.len();
            let mut batch = self.route_input(ev);
            stamp_input(&mut batch[queued..]);
            batch
        };
        if primary_up {
            self.interaction.primary_press_frame = 0;
            self.press_opened = None;
        }
        if !moved.is_empty() {
            moved.append(&mut out);
            out = moved;
        }
        // Whatever the event itself made pending — the synthetic key
        // releases a focus move forces — belongs to this batch, not to the
        // next frame's drain.
        out.append(&mut self.pending);
        let before_focus = out.len();
        self.report_focus(by, &mut out);
        stamp_input(&mut out[before_focus..]);
        // A click on a select field opens its menu and is nobody's
        // (`widgets::select`); before the menu's own consumer, since the
        // menu it opens is that one's from here on.
        self.consume_select_events(&mut out);
        // A row of the core's own context menu is not the app's click, and
        // neither is that menu's dismissal: taken back here, acted on, and
        // reported as one `menu` event on the node the menu was about (ADR
        // 0017, decision 5). Here rather than inside `route_input` because
        // several of its arms return early — the modal press among them,
        // which is exactly the one that dismisses a menu.
        self.consume_menu_events(&mut out);
        // And the drawn menu bar's own nodes, on the same terms: its
        // titles and rows post ordinary clicks, and none of them is the
        // app's (`docs/adr/0018-a-menu-bar-the-app-declares.md`).
        self.consume_menu_bar_events(&mut out);
        if caret != (self.edit.caret_stamp(), self.edit.caret_moved) {
            self.caret_input = self.active_input;
        }
        self.active_input = InputStamp::default();
        self.outbound(&mut out);
        out
    }

    /// The way out for every batch of events the app is about to hear,
    /// whichever door made them — an input, or a host's own menu
    /// answering (`activate_menu_item`), which is not an input and used
    /// to skip this: a devtools select chosen from a native menu posted
    /// its action to the app instead of the panel. The devtools panel's
    /// own controls are taken back (nobody's but the core's); what is
    /// left is translated, stamped with its window and logged on its way
    /// out.
    pub(crate) fn outbound(&mut self, out: &mut Vec<UiEvent>) {
        self.resolve_window_facts(out);
        self.devtools_consume(out);
        self.perf_events(out);
        self.devtools_translate(out);
        self.stamp(out);
        self.note_taken_fields(out);
        self.devtools_log(out);
        // An event the app was handed is "the user did something": what
        // separates a message repeated on purpose from a view announcing
        // every frame (`announce`).
        if !out.is_empty() {
            self.events_answered += 1;
        }
    }

    /// A click or drag says where it landed, in the terms of the node it
    /// landed on — the one pass both shapes go through, run on
    /// the `n` events at the end of `out` that `Interaction::handle` just
    /// made from a press, and on nothing else: a click Enter, Space or a
    /// screen reader made has no point and no count, and the cursor is
    /// wherever the mouse happens to rest. Only a map payload can carry
    /// the fields.
    ///
    /// On a `cells` grid, `cell: {row, col}` — the same arithmetic a
    /// selection uses (`cell_row_col`), so the app never divides by a
    /// cell size it did not choose. Inside a key sink that
    /// draws `role="line"` rows, `line` — the ordinal among the sink's
    /// lines, the numbering its `select` events use — `byte` — where the
    /// point falls in that line's text, what `text_hit` would answer —
    /// and `clicks` — the press's count, so a double click is a word
    /// without a timer the app keeps; a point above the
    /// first line is the first, below the last the last, and one in a
    /// gutter is the line beside it — and `inside`, whether the point is
    /// within that line's own box at all, so a press in the margin beside
    /// a row is told from one on its text without the app comparing `x`
    /// against a rect (backlog F153). The point is the event's own for a
    /// drag and the cursor's for a click. Not opt-in, like `cell`: the
    /// fields appear wherever the shape they describe is drawn, and a
    /// handler that does not read them is not slower for their being
    /// there.
    /// A click a press made says what it was made with (backlog C101's
    /// facts, built for Kit's row selection): `mods` while a modifier is
    /// held — a ⌘-click, a Shift-click — and `clicks` from the second
    /// click of a double click on. A plain single click carries neither and
    /// arrives as declared, as it always did.
    fn attach_click_facts(&mut self, out: &mut [UiEvent], n: usize) {
        if n == 0 {
            return;
        }
        let mods = self.interaction.modifiers();
        let clicks = self.interaction.press_clicks();
        if !mods.any() && clicks < 2 {
            return;
        }
        let from = out.len() - n;
        for ev in &mut out[from..] {
            if !ev.is(EventKind::Click) || !Self::takes_click_facts(ev) {
                continue;
            }
            let fields = ev.data_fields_or_new();
            if mods.any() && !fields.iter().any(|(k, _)| k == "mods") {
                fields.push(("mods".to_string(), mods.to_fields()));
            }
            if clicks >= 2 && !fields.iter().any(|(k, _)| k == "clicks") {
                fields.push(("clicks".to_string(), Value::Int(i64::from(clicks))));
            }
        }
    }

    /// Whether a click's message takes these facts: a map, as a script's
    /// messages are, with no `click` field of the app's own. A bare
    /// message (`on_click("go")`) stays bare, and an app's `click` field is
    /// its own, so a message that arrived as declared still does.
    fn takes_click_facts(ev: &UiEvent) -> bool {
        match &ev.payload {
            // A bare message is kept under `tag`, alone.
            Value::Map(m) if m.len() == 1 && m[0].0 == "tag" && !ev.data => false,
            Value::Map(m) => ev.data || !m.iter().any(|(k, _)| k == "click"),
            _ => false,
        }
    }

    /// A click a key made says which (backlog C101's facts): `key: "enter"`
    /// or `"space"` in its `click` data, so a list that selects on Space
    /// and opens on Enter tells the two apart, as a native one does.
    fn key_click(out: &mut [UiEvent], key: &str) {
        for ev in out {
            if ev.is(EventKind::Click) && Self::takes_click_facts(ev) {
                ev.data_fields_or_new()
                    .push(("key".to_string(), Value::str(key)));
            }
        }
    }

    fn attach_pointer(&mut self, out: &mut [UiEvent], n: usize) {
        // Each captured non-primary button already carries its own press
        // frame. The remaining pointer events come from the primary hold.
        for event in out.iter_mut().rev().take(n) {
            if !event.is(EventKind::Button) {
                event.input_frame = self.interaction.primary_press_frame;
            }
        }
        if n == 0 || self.tree.is_empty() || !(self.tree.any_text || self.tree.any_line) {
            return;
        }
        let clicks = self.interaction.press_clicks();
        let from = out.len() - n;
        for ev in &mut out[from..] {
            let Some(point) = self.pointer_point(ev) else {
                continue;
            };
            let Some(i) = self.tree.index_of(ev.key) else {
                continue;
            };
            if let Some((row, col)) = self.cell_row_col(ev.key, point) {
                ev.data_fields_or_new().push((
                    "cell".to_string(),
                    Value::map([
                        ("row", Value::Int(row as i64)),
                        ("col", Value::Int(col as i64)),
                    ]),
                ));
            }
            if !self.tree.any_line {
                continue;
            }
            // The sink: this node, or the nearest above it.
            let mut sink = i;
            while self.tree.specs[sink].events().on_key().is_none() {
                let p = self.tree.parent[sink];
                if p == crate::tree::NIL {
                    break;
                }
                sink = p as usize;
            }
            if self.tree.specs[sink].events().on_key().is_none() {
                continue;
            }
            let lines = crate::access::lines_under(&self.tree, sink);
            // Each line is read on its own upright layout: the point is
            // pulled back through the turns that line is drawn under (ADR
            // 0043) — the sink's, or a column's between it and its lines;
            // `x` / `y` stay as drawn.
            let at = |l: usize| self.unturned_at(l, point);
            // Nearest vertically — inside one is a gap of zero — ties to
            // the earlier line.
            let gap = |l: usize| {
                let (top, h) = (self.tree.pos[l].y, self.tree.size[l].h);
                let y = at(l).y;
                (top - y).max(y - (top + h)).max(0.0)
            };
            let mut next_line = 0;
            let Some((line, l)) = lines
                .filter_map(|l| {
                    let ordinal = next_line;
                    if let Some(lines) = &self.tree.specs[l].access().virtual_lines {
                        next_line += lines.len();
                        return None;
                    }
                    next_line += 1;
                    Some((ordinal, l))
                })
                .min_by(|a, b| {
                    gap(a.1)
                        .partial_cmp(&gap(b.1))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
            else {
                continue;
            };
            let byte = self
                .text
                .hit_at(self.tree.keys[l], at(l), self.building)
                .map_or(0, |h| h.byte);
            // Within the line's box, both ways: on its band, between its
            // left and right edges.
            let inside = {
                let (p, x, w) = (at(l), self.tree.pos[l].x, self.tree.size[l].w);
                gap(l) == 0.0 && p.x >= x && p.x <= x + w
            };
            // A `button` event's press carries its own count and its move
            // and release none (backlog F105): `clicks` here is the last
            // primary press's.
            let own_count = ev.is(EventKind::Button);
            let entries = ev.data_fields_or_new();
            entries.push(("line".to_string(), Value::Int(line as i64)));
            entries.push(("byte".to_string(), Value::Int(byte as i64)));
            entries.push(("inside".to_string(), Value::Bool(inside)));
            if !own_count {
                entries.push(("clicks".to_string(), Value::Int(clicks as i64)));
            }
        }
    }

    /// Where a pointer-made event happened: the `x` / `y` its data
    /// carries (a drag's), else the cursor (a click's).
    fn pointer_point(&self, ev: &UiEvent) -> Option<Vec2> {
        let data = ev.data();
        let field = |name: &str| {
            data.and_then(|d| d.get(name)).and_then(|v| match v {
                Value::Float(f) => Some(*f as f32),
                Value::Int(n) => Some(*n as f32),
                _ => None,
            })
        };
        match (field("x"), field("y")) {
            (Some(x), Some(y)) => Some(Vec2::new(x, y)),
            _ => self.interaction.cursor(),
        }
    }

    /// One whole key going down: both channels, in the order a window
    /// drives them. The press reaches whatever holds key
    /// focus, and then [`KeyPress::edit_event`] asks the core for what
    /// that key *means* — Escape dismisses a modal, Tab walks the ring,
    /// an arrow nudges a focused slider, a printable character reaches
    /// the focused editor.
    ///
    /// This is what a driver with a real keyboard does, so it is what a
    /// headless test should do too. [`Core::handle_input`] with a bare
    /// `KeyDown` is still the way to drive one channel on purpose.
    pub fn press(&mut self, key: KeyPress) -> Vec<UiEvent> {
        // Read before the move, and before the press: the key's meaning is
        // a property of the key, not of what the first channel did with it.
        let edit = key.edit_event_on(self.platform);
        let mut out = self.handle_input(InputEvent::KeyDown(key));
        if let Some(ev) = edit {
            out.extend(self.handle_input(ev));
        }
        out
    }

    /// The same key coming up. One channel, because only one has a second
    /// half: the editing keys act on the way down. Paired with
    /// [`Core::press`] so a held key is a press and a release, and a sink
    /// that asked for `key_up` hears both.
    pub fn release(&mut self, key: KeyPress) -> Vec<UiEvent> {
        self.handle_input(InputEvent::KeyUp(key.released()))
    }

    /// Whether this core delivered `key`'s press and has not delivered
    /// its release — the one core a `KeyUp` for it resolves in. What a
    /// driver with more than one core asks before routing a release: a
    /// key pressed in a window and let go while a popup borrowed its
    /// keyboard was released in the popup, which never saw the press, and
    /// the owner held it until it lost focus.
    pub fn holds_key(&self, key: &KeyPress) -> bool {
        self.keys_held.iter().any(|h| h.press.same_key(key))
    }

    pub(super) fn control_exits(
        &self,
    ) -> impl Iterator<Item = (Option<Placement>, Key, EventKind, &Value)> {
        self.focus_reported
            .iter()
            .map(|(k, _, tag)| (*k, EventKind::Focus, tag))
            .chain(
                self.interaction
                    .hover_exit()
                    .map(|(k, tag)| (k, EventKind::Hover, tag)),
            )
            .map(|(k, kind, tag)| (self.previous_placements.owner(k), k, kind, tag))
    }

    /// Messages this placement can still receive across a redraw,
    /// including final exits from controls about to be removed. A
    /// binding can keep their original answers until delivery.
    pub fn pending_component_reports(&self) -> impl Iterator<Item = (Key, EventKind, &Value)> {
        let owner = self.current_placement();
        self.control_exits()
            .filter_map(move |(p, k, kind, tag)| {
                (owner.is_some() && p == owner).then_some((k, kind, tag))
            })
            .chain(
                self.pending
                    .iter()
                    .filter(move |ev| {
                        // Include synthetic releases and driver callbacks.
                        // Only messages still held by this window are pending.
                        ev.window == self.env.window.id
                            && ev.deliverable()
                            && owner.is_some_and(|p| ev.instance == Some(p.key))
                    })
                    .map(|ev| (ev.key, ev.event, &ev.payload)),
            )
    }

    /// Says which window every event on its way out came from.
    ///
    /// Most producers cannot: hit-testing and the edit buffer are below
    /// the level at which a window exists. A `Core` is one window, though,
    /// and the driver already told it which one (`env.window.id`, beside
    /// `maximized` and the rest of the window facts) — so one assignment
    /// at each of the two exits covers every event every binding will
    /// ever see, and a multi-window driver has only to hand each core its id.
    ///
    /// The audio store already recorded the declaring window and component.
    /// Keep both even when a different window drains the notification and
    /// has a node at the same key.
    pub(crate) fn stamp(&mut self, out: &mut Vec<UiEvent>) {
        out.retain(UiEvent::deliverable);
        let id = self.env.window.id;
        // The instance a node was drawn in, from the last frame's fill
        // ranges (`Tree::fills`). A placement can also return no nodes.
        if !self.tree.fills.is_empty() || !self.placements.is_empty() {
            for ev in out.iter_mut() {
                if ev.queued_frame == 0 && !ev.is(EventKind::Sound) && ev.instance.is_none() {
                    ev.instance = match self.tree.index_of(ev.key) {
                        Some(i) => self.tree.slot_of(i),
                        // The final leave or blur outlives its row.
                        None if ev.is(EventKind::Hover) || ev.is(EventKind::Focus) => {
                            self.previous_placements.owner(ev.key).map(|p| p.key)
                        }
                        None => None,
                    };
                    if ev.instance.is_some() && ev.input_frame == 0 {
                        ev.input_frame = self.frame_no;
                    }
                }
            }
        }
        for ev in out {
            if ev.is(EventKind::Sound) {
                continue;
            }
            if ev.window == WindowId::MAIN {
                ev.window = id;
            }
            if ev.delivery.is_none()
                && let Some(instance) = ev.instance
                && let Some(owner) = self.placements.iter().find(|p| p.key == instance)
            {
                self.deliveries.bind(ev, *owner, None);
            }
        }
    }

    /// Gives each window fact in `out` the message the root declared for
    /// it in `windowEvents` (ADR 0048), from the last finished frame, and
    /// drops the ones it declared none for: no handler, no event. `open`
    /// is the main window's alone, since the OS opens documents to the
    /// app. Before any frame has finished nothing has been declared yet,
    /// so a fact is held, pending, for the first drain after one has: the
    /// documents a launcher hands over at launch reach a root that
    /// declares `onOpen` on its first frame. The facts are rare, so a
    /// batch with none pays one scan.
    pub(crate) fn resolve_window_facts(&mut self, out: &mut Vec<UiEvent>) {
        if !out.iter().any(|ev| ev.fact) {
            return;
        }
        if !self.finished_any {
            let (held, rest): (Vec<_>, Vec<_>) =
                std::mem::take(out).into_iter().partition(|ev| ev.fact);
            *out = rest;
            self.pending.extend(held);
            return;
        }
        let events = self.window_events_seen.as_deref();
        let origin = self.window_events_seen_origin;
        let main = self.env.window.id == WindowId::MAIN;
        out.retain_mut(|ev| {
            if !ev.fact {
                return true;
            }
            let message = events
                .filter(|_| main || ev.event != EventKind::Open)
                .and_then(|w| w.get(ev.event));
            let Some(message) = message else {
                return false;
            };
            let data = std::mem::take(&mut ev.payload);
            let mut declared = UiEvent::declared(ev.event, origin, ev.key, Some(message), data);
            declared.window = ev.window;
            declared.instance = ev.instance;
            declared.input_frame = ev.input_frame;
            declared.key_repeat = ev.key_repeat;
            *ev = declared;
            true
        });
    }

    /// Raises `message-field-taken` for each event whose data replaced a
    /// field its message already had (ADR 0047, decision 4): the app's
    /// own value under that name never reaches it.
    pub(crate) fn note_taken_fields(&mut self, out: &mut [UiEvent]) {
        for ev in out.iter_mut().filter(|ev| ev.taken) {
            ev.taken = false;
            self.warn(crate::diag::message_field_taken(ev.key, ev.event.name()));
        }
    }

    pub(super) fn route_input(&mut self, ev: InputEvent) -> Vec<UiEvent> {
        let mut out = std::mem::take(&mut self.pending);
        // Chrome commands say which window they are about, and a hit
        // region does not know: the interaction store reads it from here.
        self.interaction.window = self.env.window.id;
        // The press this event is the second channel of, if it is one:
        // a `KeyDown` leaves its modifiers for the `Key` or `Text` that
        // follows it, and anything else is not that (AR10).
        let pressed = self.pressed_mods.take();
        // Whether a modifier other than Shift was down on that press — the
        // question `route_key` asked, asked again here so the two channels
        // agree about a chord (`docs/adr/0011`, decision 3). Without a
        // press, the editing `Mods` are what there is.
        let chord = |mods: Option<crate::input::Mods>| match pressed {
            Some(m) => m.ctrl || m.alt || m.super_key,
            None => mods.is_some_and(|m| m.word || m.doc || m.ctrl),
        };
        // A paste's answer is a commit with the pasteboard's markers beside
        // it (backlog F84), and a bare commit is one whose pasteboard marked
        // nothing — the answer an older driver sends — so the two are one
        // arm below.
        let (ev, marks, paste) = match ev {
            InputEvent::Paste { text, marks } => (InputEvent::Commit(text), marks, true),
            ev => (ev, crate::input::ClipboardMarks::default(), false),
        };
        match ev {
            // Wheel up (positive y) reveals earlier content: offset
            // decreases. An `on_scroll` node takes it instead — the whole
            // lines it covers on a grid, the fraction carried to the next
            // notch on the same node (ADR 0029, decision 4). A scroller
            // takes the axes it scrolls on and passes the rest to the
            // region under it (backlog DX13), and a gesture keeps the
            // targets it started with (backlog F107, `mod gesture`): a
            // bare `Scroll` is a gesture of its own.
            InputEvent::Scroll(delta) => self.route_scroll(delta, true, None, &mut out),
            InputEvent::ScrollGesture { delta, begins } => {
                self.route_scroll(delta, begins, None, &mut out)
            }
            // Notches (ADR 0050): whole when a moving axis is at least a
            // line, which is what may glide; as far as the feel's line.
            InputEvent::Wheel { lines, begins } => {
                let whole = lines.x.abs() >= 1.0 || lines.y.abs() >= 1.0;
                let px = self.wheel_feel().line_px;
                let delta = Vec2::new(lines.x * px, lines.y * px);
                self.route_scroll(delta, begins, Some(whole), &mut out)
            }
            // A pinch zooms what heard the wheel, and scrolls nothing
            // (backlog F256, `mod gesture`).
            InputEvent::Pinch { delta, begins } => self.route_pinch(delta, begins, &mut out),
            InputEvent::Text(s) => {
                // Typing is another key: an Escape's arming is spent.
                self.tab_armed = None;
                if let Some(key) = self.edit.focused() {
                    if self.edit_with_fonts(|edit, fs| edit.apply_text(key, &s, false, fs)) {
                        self.push_edit_event(key, EventKind::Change, &mut out);
                    }
                } else if let Some(i) = self.focused_control() {
                    // Inside a composite, printable characters search the
                    // items by name; Space extends a search already under
                    // way rather than pressing (`docs/adr/0007`, decision
                    // 9). Otherwise Space presses the focused control (a
                    // sink would have taken the press as data; an editor
                    // took the text).
                    //
                    // Unless the control claims neither and a sink above it
                    // does: the raw press already bubbled there, and the
                    // two channels have to agree about who owns the key
                    // (`docs/adr/0011`, decision 3).
                    let code = match s.chars().next() {
                        Some(c) => KeyCode::Char(c),
                        None => KeyCode::Unknown,
                    };
                    if !self.bubbles(i, code, chord(None))
                        && !self.type_ahead(i, &s, &mut out)
                        && s == " "
                    {
                        // The press shows the focus, as Enter's does
                        // (`docs/adr/0002`, decision 4a). A table's cell
                        // holding one control presses that control
                        // instead, without entering the cell (ADR 0070).
                        self.focus_visible = true;
                        let target = self.sole_control(i).unwrap_or(i);
                        let from = out.len();
                        self.click_node(self.tree.keys[target], &mut out);
                        Self::key_click(&mut out[from..], "space");
                    }
                }
            }
            InputEvent::Files(paths) => {
                if let Some(mut ev) = self.file_ask.answer(&paths)
                    && let Some(picker) = self.file_input.take()
                {
                    picker.input.stamp(&mut ev);
                    if let Some(owner) = picker.requester {
                        ev.window = self.env.window.id;
                        self.deliveries.bind(&mut ev, owner, picker.tag_lifetime);
                    }
                    out.push(ev);
                }
            }
            // Documents the OS handed the app (backlog F124): nobody's ask,
            // so the host's, on the root, as `system` and `fonts` are.
            InputEvent::Open(paths) => {
                if !paths.is_empty() {
                    out.push(UiEvent::fact(
                        EventKind::Open,
                        Value::map([(
                            "paths",
                            Value::List(paths.into_iter().map(Value::Str).collect()),
                        )]),
                    ));
                }
            }
            InputEvent::Commit(s) => {
                // The paste's answer, when one was asked — a driver answers
                // every ask, with an empty commit for an empty clipboard,
                // which is what lets the next ask through (AR34). The same
                // rule says whether this *is* the answer: a `Paste`, or any
                // commit while an ask is out (backlog DX14).
                let request = self.pending_paste.take();
                // The original editor may have been replaced while the
                // host was reading the clipboard. End the request without
                // inserting its text into the newly focused control.
                if request.as_ref().is_some_and(|req| req.cancelled) {
                    return out;
                }
                let pasted = request.is_some() || paste;
                self.tab_armed = None;
                if let Some(key) = self.edit.focused() {
                    if self.edit_with_fonts(|edit, fs| edit.apply_text(key, &s, !pasted, fs)) {
                        self.push_edit_event(key, EventKind::Change, &mut out);
                    }
                } else {
                    // A custom editor: the composition's result as data,
                    // on the sink the focused node reports to (backlog
                    // C17). Never reaches the `Text` arm above, so a
                    // sink hears a commit once and a keystroke once. A
                    // marker rides along only when it is set, so a sink
                    // that never heard of them sees the payload it always
                    // did.
                    let mut fields = vec![("text", Value::Str(s))];
                    if pasted {
                        fields.push(("pasted", Value::Bool(true)));
                    }
                    if marks.concealed {
                        fields.push(("concealed", Value::Bool(true)));
                    }
                    if marks.transient {
                        fields.push(("transient", Value::Bool(true)));
                    }
                    self.sink_event(EventKind::Text, Value::map(fields), &mut out);
                }
            }
            InputEvent::Preedit(s, cursor) => {
                if let Some(key) = self.edit.focused() {
                    // A composition begun over a selection deleted it: the
                    // app hears that edit now, not only at the commit,
                    // which a blur may never send (backlog FZ17).
                    if self.edit_with_fonts(|edit, fs| edit.set_preedit(key, &s, cursor, fs)) {
                        self.push_edit_event(key, EventKind::Change, &mut out);
                    }
                } else {
                    let cursor = match cursor {
                        Some((a, b)) => {
                            Value::List(vec![Value::Int(a as i64), Value::Int(b as i64)])
                        }
                        None => Value::Null,
                    };
                    self.sink_event(
                        EventKind::Preedit,
                        Value::map([("text", Value::Str(s)), ("cursor", cursor)]),
                        &mut out,
                    );
                }
            }
            InputEvent::Key(ek, mods) => {
                // An Escape arms the next Tab only (backlog C99): whatever
                // this key is, the arming is spent on it — the Tab it was
                // for, or any other key, which disarms it.
                let armed = self.tab_armed.take();
                // Inside one of the core's menus a submenu comes first: the
                // arrows open and close one, and Escape closes the innermost
                // before it would close the menu (backlog F128).
                if self.submenu_key(ek) {
                    return out;
                }
                // A modal owns Escape: it asks to go away, and nothing
                // else happens (see `docs/adr/0003-modal-surfaces.md`).
                // The core closes nothing — the app stops declaring it.
                if ek == EditKey::Escape
                    && let Some(key) = self.modal()
                {
                    self.dismiss(key, "escape", &mut out);
                    return out;
                }
                // Tab walks the focus ring (Shift-Tab backwards) unless a
                // key sink holds focus: a sink is an app that owns its
                // keyboard, Tab included (it hands focus on with
                // `focus_next`). With nothing focused Tab enters the ring.
                // A single-line editor walks it too, and so does a
                // multiline one declared `tab_moves_focus`, as a browser's
                // textarea does. Any other multiline editor takes Tab as
                // indentation — the editors' model (backlog C99) — and the
                // keyboard still has its ways out: an Escape just before
                // (CodeMirror's), the window's "Tab moves focus" toggle
                // (Monaco's), or a modifier held. One declared `keep_tab`
                // hands Tab to the sink above it as a press (backlog F146).
                let sink = self.focused_sink();
                let traverse = ek == EditKey::Tab
                    && match self.edit.focused() {
                        Some(k) if self.edit.keeps_tab(k) => false,
                        Some(k) if self.edit.inserts_tab(k) => {
                            mods.word
                                || mods.doc
                                || mods.ctrl
                                || self.tab_moves_focus
                                || armed == Some(k)
                        }
                        Some(_) => true,
                        None => !sink,
                    };
                if traverse {
                    // Inside a table's cell (actionable mode, ADR 0070) Tab
                    // cycles among the cell's own controls; elsewhere it
                    // walks the ring.
                    if !self.cycle_in_cell(!mods.shift) {
                        self.focus_next(!mods.shift);
                    }
                } else if let Some(key) = self.edit.focused() {
                    let platform = self.platform;
                    let done = self
                        .edit_with_fonts(|edit, fs| edit.apply_key(key, ek, mods, platform, fs));
                    self.editor_took_selection(key);
                    if done.changed {
                        self.push_edit_event(key, EventKind::Change, &mut out);
                    }
                    if done.submit {
                        self.push_edit_event(key, EventKind::Submit, &mut out);
                    }
                    // The key met the edge of the text and did nothing:
                    // the app's to act on — join a block, move to the
                    // next field (backlog F145).
                    if let Some(edge) = done.boundary {
                        let data = Value::map([
                            ("key", Value::Str(boundary_code(ek).name())),
                            ("edge", Value::str(edge.name())),
                            ("word", Value::Bool(mods.word)),
                            ("doc", Value::Bool(mods.doc)),
                            ("ctrl", Value::Bool(mods.ctrl)),
                        ]);
                        self.push_editor_event(key, EventKind::Boundary, data, &mut out);
                    }
                    if ek == EditKey::Escape {
                        self.push_edit_event(key, EventKind::Cancel, &mut out);
                        // An editor whose Tab types keeps the keyboard on
                        // Escape, and the Escape arms its next Tab to move
                        // focus on from here — CodeMirror's way out, which
                        // a blur would lose the place for (Tab from nothing
                        // enters the ring at its start). A second Escape
                        // lets go, as Escape does in every other editor.
                        if self.edit.inserts_tab(key) && !self.tab_moves_focus && armed != Some(key)
                        {
                            self.tab_armed = Some(key);
                        } else if !self.leave_cell() {
                            self.move_focus(None);
                        }
                    }
                } else if let Some(i) = self.focused_control()
                    // A key this control does not claim has already gone to
                    // the sink above it as a raw press, so it must not act
                    // here as well (`docs/adr/0011`, decision 3). With no
                    // sink above, nothing bubbled and every arm below runs
                    // as it always did — including Escape, which is how a
                    // control with no shortcut layer over it is let go of.
                    && !edit_key_code(ek).is_some_and(|c| self.bubbles(i, c, chord(Some(mods))))
                {
                    // A control that is neither an editor nor a sink:
                    // Enter presses it, the arrows nudge a slider (the
                    // same events assistive technology produces), Escape
                    // lets go.
                    use crate::slider::SliderMove;
                    let slider =
                        self.tree.specs[i].access().role == Some(crate::access::Role::Slider);
                    let changes = slider && self.tree.specs[i].events().on_change().is_some();
                    // Each key the core acts with shows the focus first
                    // (`docs/adr/0002`, decision 4a): pointer focus is
                    // unshown, but the moment the keyboard uses it the
                    // user is owed the answer to "which node did that?" —
                    // a button pressed with Space after a click otherwise
                    // emits its event with nothing on screen naming it.
                    // Escape acts by letting go, and a ring around nothing
                    // is not a ring; a key the control does not claim went
                    // to the sink above and never arrives here at all.
                    // Shift with a horizontal motion on a node inside a
                    // `selectable` scope moves the scope's selection
                    // (backlog AR28) — the keyboard's half of what a
                    // drag does, and the one way a keyboard user selects
                    // a label. Under a sink the press already bubbled and
                    // never arrives here, like every other motion.
                    let scope = self.scopes.get(i).copied().flatten();
                    match ek {
                        EditKey::Left | EditKey::Right | EditKey::Home | EditKey::End
                            if mods.shift && scope.is_some() =>
                        {
                            self.focus_visible = true;
                            self.keyboard_select(scope.unwrap_or(Key::ROOT), ek, mods);
                        }
                        // A table's cell with controls in it (ADR 0070):
                        // Enter presses its one control, or enters it — its
                        // first control takes focus — when it has more, or
                        // an editor.
                        EditKey::Enter if self.enter_cell(i, false, &mut out) => {}
                        EditKey::Enter => {
                            self.focus_visible = true;
                            let from = out.len();
                            self.click_node(self.tree.keys[i], &mut out);
                            Self::key_click(&mut out[from..], "enter");
                        }
                        // Escape from a control inside a cell goes back to
                        // the cell, where the arrows walk the table again.
                        EditKey::Escape => {
                            if !self.leave_cell() {
                                self.move_focus(None);
                            }
                        }
                        EditKey::Right | EditKey::Up if slider => {
                            self.focus_visible = true;
                            self.nudge(i, SliderMove::Step(1), &mut out);
                        }
                        EditKey::Left | EditKey::Down if slider => {
                            self.focus_visible = true;
                            self.nudge(i, SliderMove::Step(-1), &mut out);
                        }
                        // A slider that asked for its changes takes the
                        // rest of the keys a range has (ADR 0034,
                        // decision 4); one that did not leaves them be.
                        EditKey::PageUp | EditKey::PageDown | EditKey::Home | EditKey::End
                            if changes =>
                        {
                            self.focus_visible = true;
                            let mv = match ek {
                                EditKey::PageUp => SliderMove::Page(1),
                                EditKey::PageDown => SliderMove::Page(-1),
                                EditKey::Home => SliderMove::Home,
                                _ => SliderMove::End,
                            };
                            self.nudge(i, mv, &mut out);
                        }
                        // Inside a composite the arrows, Home and End move
                        // focus among the items instead (see
                        // `docs/adr/0007-composite-keyboard-patterns.md`),
                        // showing the focus where they land; on anything
                        // else they do nothing, as before.
                        EditKey::Left
                        | EditKey::Right
                        | EditKey::Up
                        | EditKey::Down
                        | EditKey::Home
                        | EditKey::End
                        | EditKey::PageUp
                        | EditKey::PageDown => self.composite_step(i, ek, mods, &mut out),
                        _ => {}
                    }
                }
            }
            InputEvent::KeyDown(kp) => {
                self.pressed_mods = Some(kp.mods);
                // Any key but the Tab it is for (and the Escape that arms
                // it) disarms an Escape (backlog C99); a modifier is not a
                // key here, so Shift-Tab after Escape goes back.
                if !kp.code.is_modifier() && !matches!(kp.code, KeyCode::Escape | KeyCode::Tab) {
                    self.tab_armed = None;
                }
                // The toggle is the editor's chord, and nobody else hears it
                // — not the sink above, which would hear it as a shortcut.
                if self.toggles_tab_focus(&kp) {
                    self.tab_moves_focus = !self.tab_moves_focus;
                    self.owe_frame("tab_moves_focus");
                    return out;
                }
                // An open menu's row whose accelerator this is takes it,
                // as a native menu's key equivalent does (backlog C98).
                if self.menu_accel(&kp, &mut out) {
                    return out;
                }
                // An accelerator while the app's own menu float is open
                // closes it and is then the window's, as a native menu
                // lets a key equivalent that is not its own through
                // (backlog C109): the press goes on below, routed as the
                // frame without the float will see it.
                if self.is_accelerator(&kp) {
                    self.leave_menu_float(DismissReason::Accelerator, &mut out);
                }
                // F2 enters a focused table cell's controls (ADR 0070),
                // as a spreadsheet's edit key does, whatever they are.
                if kp.code == KeyCode::F(2)
                    && let Some(i) = self.focused_control()
                    && self.enter_cell(i, true, &mut out)
                {
                    return out;
                }
                // A key the focused item of a composite leaves goes to the
                // composite's `on_item_key` (backlog C120), ahead of a sink
                // further up. Not held: the composite hears presses only,
                // so its release has nothing to find.
                if self.item_key(&kp, &mut out) {
                    return out;
                }
                if let Some(sink) = self.route_key(&kp, KeyPhase::Down, &mut out) {
                    // Held from here until its release, focus moving, or
                    // the window losing the keyboard. A repeat of a key
                    // already down is the same key, not a second one —
                    // matched by position, since Shift moving mid-hold
                    // changes the repeat's `code` (`KeyPress::same_key`).
                    if !self.holds_key(&kp) {
                        self.keys_held.push(HeldKey {
                            press: kp,
                            frame: self.frame_no,
                            sink,
                            owner: self.placement_of(sink),
                        });
                    }
                }
            }
            InputEvent::KeyUp(kp) => {
                // Only a key whose press was delivered has a release to
                // deliver: one pressed while an editor held focus, or
                // already let go of synthetically, resolves nothing.
                if let Some(i) = self.keys_held.iter().position(|h| h.press.same_key(&kp)) {
                    let held = self.keys_held.remove(i);
                    self.route_release(&kp, &held, &mut out);
                }
            }
            InputEvent::MouseDown { button, clicks } => {
                // Only the primary button moves anything: a secondary
                // press asks for a context menu where it landed and leaves
                // focus, the caret and the scrollbars exactly as they were
                // (a right-click on a selection has to keep it). Any
                // non-primary press an `on_button` node claims is that
                // node's instead, and captured by it (backlog F105).
                let primary = button == MouseButton::Primary;
                let mut owner = None;
                let mut lent = None;
                let mut opens = None;
                self.press_opened = None;
                // A scrollbar wins what it was painted over — its own
                // scroller's content, not a float over it (ADR 0023): a
                // thumb press starts a drag, a track press jumps there
                // first. Neither blurs the focused edit.
                if primary
                    && let Some(p) = self.interaction.cursor()
                    && let Some(Target::Bar(bar)) = self.interaction.target_at(p)
                {
                    let (pos, thumb_start) = match bar.axis {
                        ScrollAxis::X => (p.x, bar.thumb.x),
                        ScrollAxis::Y => (p.y, bar.thumb.y),
                    };
                    let grab = if pos >= thumb_start && pos <= thumb_start + bar.bar_len {
                        pos - thumb_start
                    } else {
                        let center = bar.bar_len / 2.0;
                        let off = bar.offset_for(p, center);
                        self.set_scroll_axis(bar.key, bar.axis, off);
                        center
                    };
                    self.interaction.scrollbar_drag = Some((bar.key, bar.axis, grab));
                    return out;
                }
                // Click-to-focus / caret placement / start drag-selection,
                // against the previous frame's layout. On the region the
                // press lands on: the one under the pointer, or the
                // ancestor a hover-only one hands its press to (backlog
                // C91), which focuses, clicks and drags as if pressed.
                if let Some(p) = self.interaction.cursor() {
                    // The region Tab enters afterwards is the one under
                    // the pointer, though the press went on above it.
                    let landed = self.interaction.hit_at(p).map(|h| h.key);
                    let pressed = self.interaction.press_hit_at(p).map(|h| {
                        // A region that does something with a press
                        // claims it: a button inside a selectable
                        // card is a button first (ADR 0017).
                        let claimed = h.payload.is_some()
                            || h.drag.is_some()
                            || h.key_sink.is_some()
                            || h.window.is_some();
                        // One that does nothing with it at all — a thumb
                        // that only lights up under the pointer — is the
                        // enclosing `on_drag` node's to drag (backlog
                        // F176).
                        let lends = !claimed && h.slider.is_none() && h.edit_origin.is_none();
                        let pressed = (h.key, h.edit_origin, h.focusable, h.select_scope, h.origin);
                        (pressed, claimed, lends)
                    });
                    if primary && let Some(((key, _, _, scope, _), _, true)) = pressed {
                        lent = self.drag_owner(key, scope);
                    }
                    // A drag it starts is not also a drag-select.
                    let hit = pressed.map(|((key, edit, focusable, scope, origin), claimed, _)| {
                        let scope = scope.filter(|_| !claimed && lent.is_none());
                        (key, edit, focusable, scope, origin)
                    });
                    // While a modal is up, a press outside it never
                    // touches focus: one that finds no region asks the
                    // modal to go away (a modal is hit-tracked, so its own
                    // background is not "outside"), and one that finds the
                    // only live thing out there — window chrome — is the
                    // platform's business, not the app's.
                    if let Some(key) = self.modal()
                        && !hit.as_ref().is_some_and(|(k, ..)| self.within_modal(*k))
                    {
                        if hit.is_none() {
                            self.dismiss(key, "outside", &mut out);
                        }
                        let n = self
                            .interaction
                            .handle(InputEvent::MouseDown { button, clicks }, &mut out);
                        self.attach_pointer(&mut out, n);
                        return out;
                    }
                    // A node that opens on the press clicks now, after the
                    // press has done what any press does (backlog C108).
                    if primary
                        && let Some((key, ..)) = hit
                        && self.opens_on_press(key)
                    {
                        opens = Some((key, p));
                    }
                    // A press moves focus (to a focusable node, or to the
                    // key sink the press landed inside) or drops it; either
                    // way it is pointer focus, not shown.
                    if primary {
                        // A press anywhere ends the last selection; the
                        // arms below start whichever new one it begins.
                        // One selection per window (ADR 0017) — except a
                        // press inside the core's own context menu, which
                        // is *about* that selection: a Copy row that
                        // cleared what it was going to copy would be a
                        // menu that never works.
                        // The menu bar's Edit menu is about the selection
                        // for the same reason, so a press in it is spared
                        // the same way.
                        let origin = hit.as_ref().map(|(.., o)| *o);
                        let in_bar = origin == Some(OriginId::MENU_BAR);
                        // A Shift-press inside the scope the selection is
                        // in keeps its anchor and moves the live end: it
                        // extends, so it clears nothing (ADR 0029,
                        // decision 3). Anywhere else Shift is a press.
                        let shift = self.interaction.modifiers().shift;
                        let extends = shift
                            && hit.as_ref().is_some_and(|(_, _, _, scope, _)| {
                                scope.is_some()
                                    && (self.selection.map(|s| s.scope) == *scope
                                        || self.cell_selection.map(|c| c.node) == *scope)
                            });
                        // A press on a `keepFocus` node — a toolbar's Copy
                        // or Bold, acting on what the sink or editor has —
                        // is spared on the same terms as the menus (backlog
                        // DX10): it leaves the selection, the focus and the
                        // ring as they are. An editor inside one is its own
                        // keyboard owner and takes its caret as ever.
                        let keep = match hit {
                            Some((_, Some(_), true, _, _)) | None => false,
                            Some((key, ..)) => self.keeps_focus(key),
                        };
                        if origin != Some(OriginId::MENU) && !in_bar && !extends && !keep {
                            self.clear_selection();
                        }
                        // And the field a menu-bar menu will be about: this
                        // press is about to move focus onto the title, so
                        // the answer has to be taken before it does. Only
                        // on the way *in* — a press with a menu already
                        // open is a row or a second title, and focus is
                        // inside the bar by then, so asking again would
                        // record "no field" over the real answer.
                        if in_bar && self.menu_bar_open().is_none() {
                            self.remember_menu_focus();
                        }
                        match hit {
                            Some((key, Some(origin), true, _, _)) => {
                                // A Shift-press in the focused editor
                                // extends from its caret: cosmic-text's
                                // `Drag` is the action that moves the
                                // cursor and keeps (or seeds) the
                                // selection, which is the whole gesture.
                                let extend = shift && self.edit.focused() == Some(key);
                                self.move_focus(Some(key));
                                // The caret lands where the pointer is on
                                // the editor's upright layout, through any
                                // turn it is drawn under (ADR 0043).
                                let q = self.unturned(key, p);
                                let local = Vec2::new(q.x - origin.x, q.y - origin.y);
                                self.edit_with_fonts(|edit, fs| {
                                    edit.click(key, local, clicks, extend, fs)
                                });
                                self.edit.dragging = Some((key, origin));
                                self.press_slop = Some(p);
                                self.arm_follow(key, p);
                            }
                            // The press acts (its click is resolved on the
                            // release, as any) and moves nothing: not the
                            // focus, not the region Tab walks next — the
                            // keyboard's ring is still the one it is in —
                            // and no drag-select of its own.
                            Some(_) if keep => {}
                            // Inside a selection scope, with nothing else
                            // claiming the press: start a drag-select.
                            // One click places both ends together, two
                            // take the word, three the whole run.
                            Some((key, _, focusable, Some(scope), _)) => {
                                let target = self.press_focus(key, focusable);
                                self.move_focus(target);
                                self.ring_from = (target != Some(key)).then_some(key);
                                self.settle_region(landed.or(Some(key)));
                                // The press arms the drag with what the
                                // click count says it moves by: a second
                                // click held and dragged selects word by
                                // word, a third run by run — in bytes or,
                                // for a grid, in cells; the arming knows.
                                // A Shift-press keeps the anchor instead
                                // and goes on by characters.
                                if self.arm_select_drag(scope, p, clicks, extends) {
                                    self.press_slop = Some(p);
                                    // Followed from the innermost scroller
                                    // under the press inside the scope — a
                                    // code block that scrolls sideways in a
                                    // page — which hands the page what it
                                    // cannot move (backlog F204).
                                    let from = self.scroller_under_in(scope).unwrap_or(scope);
                                    self.arm_follow(from, p);
                                }
                            }
                            // Everything else: a plain node, and a
                            // disabled editor (no caret to place).
                            Some((key, _, focusable, None, _)) => {
                                let target = self.press_focus(key, focusable);
                                self.move_focus(target);
                                // A press a shell sink took the focus for:
                                // Tab goes on from the node pressed.
                                self.ring_from = (target != Some(key)).then_some(key);
                                // Whatever the press did to focus, Tab
                                // afterwards enters the ring under the
                                // pointer (`docs/adr/0022`, decision 3).
                                self.settle_region(landed.or(Some(key)));
                            }
                            None => {
                                self.move_focus(None);
                                self.settle_region(None);
                            }
                        }
                        self.focus_visible = false;
                    } else if let Some((key, ..)) = hit {
                        owner = self.button_owner(key, button);
                    }
                }
                let claimed_button = owner.is_some();
                self.interaction.lent_drag = lent;
                let n = match owner {
                    Some(owner) => self.interaction.press_button(
                        button,
                        clicks,
                        owner,
                        self.frame_no,
                        &mut out,
                    ),
                    None => self
                        .interaction
                        .handle(InputEvent::MouseDown { button, clicks }, &mut out),
                };
                self.attach_pointer(&mut out, n);
                // The click an `opens_on_press` node makes on the way down,
                // its release then no click, and the press remembered for
                // the release to carry into what the click opens.
                if let Some((key, at)) = opens {
                    self.click_node(key, &mut out);
                    self.interaction.clicked_on_press = true;
                    self.press_opened = Some((key, at));
                }
                // A right-click the app did not claim with `onContextMenu`
                // or `onButton` gets the stock menu, where there is
                // anything standard to put in one (ADR 0017, decision 5).
                if button == MouseButton::Secondary
                    && let Some(p) = self.interaction.cursor()
                {
                    let claimed =
                        claimed_button || out.iter().any(|e| e.is(EventKind::ContextMenu));
                    self.auto_menu(p, claimed);
                }
            }
            InputEvent::CursorMoved(p) => {
                if self.interaction.cursor() != Some(p) {
                    self.interaction.cursor_frame = self.frame_no.max(1);
                }
                if let Some((key, axis, grab)) = self.interaction.scrollbar_drag
                    && let Some(bar) = self
                        .interaction
                        .scrollbars
                        .iter()
                        .rev()
                        .find(|b| b.key == key && b.axis == axis)
                        .copied()
                {
                    // Thumb drag: geometry is last frame's, which is fine —
                    // track length only changes with the container.
                    let off = bar.offset_for(p, grab);
                    self.set_scroll_axis(key, axis, off);
                }
                self.rehit(p);
                self.follow_point(p);
                let n = self
                    .interaction
                    .handle(InputEvent::CursorMoved(p), &mut out);
                self.attach_pointer(&mut out, n);
            }
            InputEvent::MouseUp { button } => {
                if button == MouseButton::Primary {
                    self.end_follow();
                    self.edit.dragging = None;
                    self.select_dragging = None;
                    self.press_slop = None;
                    self.interaction.scrollbar_drag = None;
                }
                let n = self
                    .interaction
                    .handle(InputEvent::MouseUp { button }, &mut out);
                self.attach_pointer(&mut out, n);
                self.attach_click_facts(&mut out, n);
                if button == MouseButton::Primary
                    && let Some((trigger, at)) = self.press_opened.take()
                {
                    // Drag-to-select synthesizes a click or dismissal at
                    // release. It still belongs to the original press.
                    let before = out.len();
                    self.release_opened(trigger, at, &mut out);
                    for event in &mut out[before..] {
                        event.input_frame = self.interaction.primary_press_frame;
                    }
                }
            }
            InputEvent::ForceClick(p) => self.force_click(p, &mut out),
            InputEvent::Access(req) => self.handle_access(req, &mut out),
            other => {
                self.interaction.handle(other, &mut out);
            }
        }
        self.flush_sound_requests();
        // Input moves focus, carets and scroll offsets: an access tree
        // derived earlier this frame no longer describes it.
        self.access_built = 0;
        out
    }

    /// The node a non-primary press on region `key` goes to, with the
    /// message its event arrives as: see `enclosing_button`. Read off
    /// the tree at the press, as a force click's message is.
    fn button_owner(&self, key: Key, button: MouseButton) -> Option<crate::input::ButtonOwner> {
        let i = self.tree.index_of(key)?;
        let j = self.enclosing_button(i, button)?;
        Some(crate::input::ButtonOwner {
            key: self.tree.keys[j],
            origin: self.tree.origins[j],
            tag: self.tree.specs[j].events().on_button().cloned()?,
        })
    }

    /// The drag a primary press on node `key` starts when the node does
    /// nothing with a press itself: the nearest enclosing `on_drag`
    /// node's, with that node's parent rect, as its own region would
    /// have carried it.
    fn drag_owner(&self, key: Key, scope: Option<Key>) -> Option<crate::input::DragOwner> {
        let i = self.tree.index_of(key)?;
        let j = self.enclosing_drag(i, scope)?;
        let parent = self.tree.parent[j];
        let parent_rect = if parent == crate::tree::NIL {
            Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h)
        } else {
            let p = parent as usize;
            Rect::from_pos_size(self.tree.pos[p], self.tree.size[p])
        };
        Some(crate::input::DragOwner {
            key: self.tree.keys[j],
            origin: self.tree.origins[j],
            tag: self.tree.specs[j].events().on_drag().cloned()?,
            parent_rect,
        })
    }

    /// A force click. Over text — an editor or a
    /// `selectable` scope — it selects the word under it and asks the host
    /// for its definition panel, which is what the gesture means on the
    /// one platform that has it. Anywhere else it reaches a node
    /// declaring `on_force_click`, and over anything else it does
    /// nothing at all.
    ///
    /// It moves no focus and places no caret: it happens *during* a press
    /// that is still running, and stealing the caret out from under a
    /// drag would be a gesture fighting itself.
    fn force_click(&mut self, p: Vec2, out: &mut Vec<UiEvent>) {
        if self.interaction.primary_press_frame != 0 && self.interaction.primary_retired {
            return;
        }
        let Some(region) = self.interaction.hit_at(p) else {
            return;
        };
        let (key, origin) = (region.key, region.origin);
        // Read off the tree rather than carried on the region: a force
        // click is one event in a session, and a tag on `HitRegion` is a
        // clone on every region of every frame (C15's rule — a node pays
        // for props it does not declare).
        let tag = self
            .tree
            .keys
            .iter()
            .position(|k| *k == key)
            .and_then(|i| self.tree.specs[i].events().on_force_click().cloned());
        let editor = region.edit_origin.map(|origin| (key, origin));
        let scope = region.select_scope;
        // Text first: the word under the pointer, selected, and looked up.
        // The press that deepened into this force click is still running,
        // and its drag would overwrite the word the moment the finger
        // moved a pixel — which is what "the panel says one word and the
        // highlight is one character" looks like. The gesture takes the
        // press over: no caret drag, no selection drag.
        self.select_dragging = None;
        self.edit.dragging = None;
        self.press_slop = None;
        self.drag_follow = None;
        if let Some((key, content_origin)) = editor {
            let q = self.unturned(key, p);
            let local = Vec2::new(q.x - content_origin.x, q.y - content_origin.y);
            self.move_focus(Some(key));
            self.edit_with_fonts(|edit, fs| edit.click(key, local, 2, false, fs));
            self.menu_editor = Some(self.control_target(key));
            if let Some(action) = self.lookup_action() {
                self.menu_actions.push(action);
            }
            return;
        }
        if let Some(scope) = scope {
            // A force click is a double click that also asks for a
            // definition, so it takes the same word the second click
            // would have.
            if !self.select_word_under(scope, p) {
                return;
            }
            // A force click between words is a force click on nothing:
            // looking up a space would put a dictionary panel over the
            // page for no reason, which is not what the gesture does
            // anywhere else on the platform.
            if self.copy_selection().is_none_or(|t| t.trim().is_empty()) {
                self.clear_selection();
                return;
            }
            if let Some(action) = self.lookup_action() {
                self.menu_actions.push(action);
            }
            return;
        }
        // Not text: the node's own event, if it asked for one.
        let Some(tag) = tag else { return };
        let data = Value::map([
            ("x", Value::Float(p.x as f64)),
            ("y", Value::Float(p.y as f64)),
        ]);
        out.push(UiEvent::declared(
            EventKind::ForceClick,
            origin,
            key,
            Some(&tag),
            data,
        ));
    }

    /// Resolves a request from assistive technology against the last
    /// frame the way the pointer or keyboard equivalent would be (see
    /// [`crate::access::AccessAction`]).
    fn handle_access(&mut self, req: crate::access::AccessRequest, out: &mut Vec<UiEvent>) {
        use crate::access::AccessAction;
        let key = req.key;
        let idx = self.tree.index_of(key);
        // The gates every other channel obeys (AR18): a node outside the
        // modal is inert (ADR 0003 decision 5) and a disabled one takes no
        // action. Only `Click` resolved against the hit list before; a
        // reader edited, nudged and scrolled the page behind a dialog,
        // and `Focus` on an editor there routed typing to it until the
        // next frame's containment.
        if let Some(i) = idx
            && !self.interactive(i)
        {
            // The access tree is not pruned (ADR 0003 decision 7), so a
            // reader can name a node behind the modal, and its click is
            // the press outside: the modal is asked to go away, and the
            // node hears nothing (decision 6). Dropped on the floor, a
            // select's field clicked a second time left its own menu
            // open where the pointer closes it (backlog RG13). Every
            // other request behind a modal does nothing — nothing a
            // pointer does to the page behind a dialog moves its text.
            if req.action == AccessAction::Click
                && let Some(modal) = self.modal()
            {
                self.dismiss(modal, "outside", out);
            }
            return;
        }
        // Disabled: what the access tree refuses to advertise, so a
        // request naming one is a reader working from a stale tree, or a
        // headless test.
        if let Some(i) = idx
            && self.tree.specs[i].disabled
        {
            return;
        }
        match req.action {
            AccessAction::Click => self.activate_node(key, idx, out),
            AccessAction::Focus => {
                // The reader's cursor lands where Tab would — on a node it
                // can see (decoration is not in its tree); show it.
                let exposed = self.access_tree().get(key).is_some();
                if exposed && idx.is_some_and(|i| crate::access::focusable(&self.tree, i)) {
                    self.move_focus(Some(key));
                    self.focus_visible = true;
                }
            }
            AccessAction::Blur => {
                if self.focus == Some(key) {
                    self.move_focus(None);
                }
            }
            AccessAction::SetValue => {
                if self.edit.contains(key) {
                    // A reader's edit is the user's, recorded as typing is
                    // (`replace_all`): it undoes in one step, and an app's
                    // correction to it joins that step.
                    let value = req.value.unwrap_or_default();
                    if self.edit_with_fonts(|edit, fs| edit.replace_all(key, &value, fs)) {
                        self.push_edit_event(key, EventKind::Change, out);
                    }
                } else if let Some(i) = idx
                    && crate::access::is_custom_editor(&self.tree, i)
                {
                    // The app owns the text: the value arrives as the
                    // change a user typing it would make, in the editor's
                    // `on_change` message (ADR 0047, decision 5).
                    if let Some(message) = self.tree.specs[i].events().on_change() {
                        let text = req.value.unwrap_or_default();
                        out.push(UiEvent::declared(
                            EventKind::Change,
                            self.tree.origins[i],
                            key,
                            Some(message),
                            Value::map([("text", Value::Str(text))]),
                        ));
                    }
                } else if let Some(i) = idx {
                    self.set_slider(i, req.value.as_deref().unwrap_or_default(), out);
                }
            }
            AccessAction::Increment | AccessAction::Decrement => {
                let Some(i) = idx else { return };
                let n = if req.action == AccessAction::Increment {
                    1
                } else {
                    -1
                };
                self.nudge(i, crate::slider::SliderMove::Step(n), out);
            }
            AccessAction::SetTextSelection | AccessAction::ReplaceSelectedText => {
                let Some(i) = idx else { return };
                if self.edit.contains(key) {
                    match req.action {
                        AccessAction::SetTextSelection => {
                            let (Some(anchor), Some(focus)) = (req.anchor, req.focus) else {
                                return;
                            };
                            // Run positions resolve against the tree of
                            // the last frame, which is what the request
                            // was made from.
                            let tree = self.access_tree();
                            let Some(node) = tree.get(key) else { return };
                            let (Some(a), Some(f)) =
                                (node.line_offset(anchor), node.line_offset(focus))
                            else {
                                return;
                            };
                            self.edit.set_selection(key, a, f);
                            self.editor_took_selection(key);
                        }
                        _ => {
                            let text = req.value.unwrap_or_default();
                            if self
                                .edit_with_fonts(|edit, fs| edit.replace_selection(key, &text, fs))
                            {
                                self.push_edit_event(key, EventKind::Change, out);
                            }
                        }
                    }
                } else if crate::access::is_custom_editor(&self.tree, i) {
                    // The app owns the text: each request reaches the sink
                    // the editor types into as what a user doing the same
                    // would send there (ADR 0047, decision 5). Replacing
                    // the selection is inserting text over it, as a paste
                    // is; setting it is a `select`.
                    let sink = if self.tree.specs[i].events().on_key().is_some() {
                        Some(i)
                    } else {
                        self.enclosing_sink(i)
                    };
                    let Some(sink) = sink else { return };
                    let sink = self.tree.keys[sink];
                    if req.action == AccessAction::ReplaceSelectedText {
                        let text = req.value.unwrap_or_default();
                        let data = Value::map([("text", Value::Str(text))]);
                        self.deliver_to_sink(sink, EventKind::Text, data, out);
                        return;
                    }
                    let (Some(anchor), Some(focus)) = (req.anchor, req.focus) else {
                        return;
                    };
                    let tree = self.access_tree();
                    let Some(node) = tree.get(key) else { return };
                    let (Some(a), Some(f)) = (node.line_offset(anchor), node.line_offset(focus))
                    else {
                        return;
                    };
                    let pos = |(line, offset): (usize, usize)| {
                        Value::map([
                            ("line", Value::Int(line as i64)),
                            ("offset", Value::Int(offset as i64)),
                        ])
                    };
                    let data = Value::map([("anchor", pos(a)), ("focus", pos(f))]);
                    self.deliver_to_sink(sink, EventKind::Select, data, out);
                }
            }
            AccessAction::ScrollIntoView => {
                let Some(i) = idx else { return };
                let rect = Rect::from_pos_size(self.tree.pos[i], self.tree.size[i]);
                self.scroll_rect_into_view(i, rect, false);
            }
            AccessAction::ScrollUp
            | AccessAction::ScrollDown
            | AccessAction::ScrollLeft
            | AccessAction::ScrollRight => {
                let Some(i) = idx else { return };
                let size = self.tree.size[i];
                let delta = match req.action {
                    AccessAction::ScrollUp => Vec2::new(0.0, -size.h * 0.8),
                    AccessAction::ScrollDown => Vec2::new(0.0, size.h * 0.8),
                    AccessAction::ScrollLeft => Vec2::new(-size.w * 0.8, 0.0),
                    _ => Vec2::new(size.w * 0.8, 0.0),
                };
                self.scroll.scroll_by(key, delta);
            }
        }
    }

    /// The key of the first node in tree order, in the last finished
    /// frame, whose accessible name is `name` — what a screen reader reads
    /// it as: its `label` row, else its own text, else a control's derived
    /// name (a button's text inside it). Not the key label `key_of` reads,
    /// which is the name the view opened the node under and a reader never
    /// hears. The window itself is not matched. More than one node with
    /// the name raises `ambiguous-name`; None when none has it. From
    /// inside a view, the tree is the last one derived ([`Self::access_tree`]).
    pub fn key_named(&mut self, name: &str) -> Option<Key> {
        use crate::access::Role;
        let (first, count, caption) = {
            let mut hits = self
                .access_tree()
                .nodes
                .iter()
                .skip(1)
                .filter(|n| n.name.as_deref() == Some(name));
            let head = hits.next()?;
            // A caption beside the control it repeats is text and a
            // control under one name (backlog F140).
            let (mut count, mut text, mut other) = (0, false, false);
            for n in std::iter::once(head).chain(hits) {
                count += 1;
                if n.role == Role::StaticText {
                    text = true;
                } else {
                    other = true;
                }
            }
            (head.key, count, text && other)
        };
        if count > 1 {
            self.diag.raise(if caption {
                crate::diag::ambiguous_caption(name, first, count)
            } else {
                crate::diag::ambiguous_name(name, first, count)
            });
        }
        Some(first)
    }

    /// The access tree of the last finished frame (see [`crate::access`]):
    /// derived on the first call after a frame, then reused. A driver that
    /// never asks pays nothing. Asked while a frame is being built, it is
    /// the last tree derived, unchanged: the frame in progress is half a
    /// tree, and caching it would serve that half for the whole frame.
    pub fn access_tree(&mut self) -> &crate::access::AccessTree {
        if self.access_built != self.output_no && !self.building {
            let src = crate::access::Sources {
                text: &self.text,
                cells: &self.cells,
                edit: &self.edit,
                scroll: &self.scroll,
                title: self.window_title.as_deref(),
                focus: self.focus,
                modal: self.modal(),
                viewport: self.viewport,
                scale: self.scale,
                clips: &self.clips,
            };
            // Deriving the tree is about 480 µs on a 10,000-node frame and
            // is paid on every frame a screen reader is attached; hashing
            // what it reads is about 105 µs, because three quarters of the
            // work is making the nodes rather than walking to them. So a
            // frame that changed nothing this tree can see — a pointer
            // moving across hover backgrounds, a colour transition — keeps
            // the one it had. See `access::inputs_hash` for the invariant
            // that makes it safe, and ADR 0016 decision 3 for why this is
            // the one thing in the frame that gets cached.
            let hash = crate::access::inputs_hash(&self.tree, &src);
            if hash.is_none() || self.access_inputs != hash {
                self.access = crate::access::build(
                    &self.tree,
                    &src,
                    &mut self.access,
                    &mut self.access_groups,
                    &mut self.access_run_hashes,
                );
                self.access_rebuilds += 1;
            }
            self.access_inputs = hash;
            self.access_built = self.output_no;
        }
        &self.access
    }

    /// The finished accessibility tree with the text-run fingerprints used by native adapters.
    pub fn access_snapshot(&mut self) -> crate::access::AccessSnapshot<'_> {
        self.access_tree();
        crate::access::AccessSnapshot {
            tree: &self.access,
            hashes: &self.access_run_hashes.current,
        }
    }

    /// Delivers one key event to the sink it resolves to, as that sink's
    /// `on_key` message with the event's data in it; returns the key
    /// of the sink that took it. *Which*
    /// sink is [`Self::key_target`]'s answer: the focused one, or — when a
    /// control holds focus and does not claim this key — the nearest one
    /// above it.
    ///
    /// A focused editor keeps every press it acts on — the editing keys,
    /// what it types, the clipboard chords — and a press it does not
    /// (⌘N, Ctrl+K, a field's Tab under `keep_tab`) goes to the nearest
    /// sink above it, as a chord bubbles from a control (`docs/adr/0011`,
    /// amended for backlog F144). A release goes where its press went:
    /// it only arrives here for a press a sink took.
    fn route_key(&mut self, kp: &KeyPress, phase: KeyPhase, out: &mut Vec<UiEvent>) -> Option<Key> {
        let target = match self.edit.focused() {
            Some(editor) => {
                if phase == KeyPhase::Down && self.editor_claims(editor, kp) {
                    return None;
                }
                let j = self
                    .tree
                    .index_of(editor)
                    .and_then(|i| self.enclosing_sink(i))?;
                self.tree.keys[j]
            }
            None => self.key_target(kp.code, kp.mods.ctrl || kp.mods.alt || kp.mods.super_key)?,
        };
        // A sink hears releases only by asking (`key_up`): press-only is
        // the keymap case, and a keymap handed both halves runs every
        // binding twice. The key is still tracked as held either way, so
        // a sink that opts in mid-hold hears the release it is owed.
        if phase == KeyPhase::Up
            && !self
                .sink_node(target)
                .is_some_and(|i| self.tree.specs[i].events().key_up)
        {
            return None;
        }
        // A modifier or lock key reaches only a sink that asked for them
        // (`modifier_keys`, backlog F108): to any other it is held, not
        // pressed, and never held as a key either — so its release has
        // nothing to find.
        if kp.code.is_modifier()
            && !self
                .sink_node(target)
                .is_some_and(|i| self.tree.specs[i].events().modifier_keys)
        {
            return None;
        }
        let delivered = self.deliver_to_sink(target, EventKind::Key, kp.to_value(phase), out);
        // A key the sink took is the keyboard in use, and the focus shows
        // from here, as a browser's :focus-visible does after a key
        // (backlog C93): a list clicked and then walked with the arrows
        // showed no ring, its focus still the click's. A modifier alone
        // is not a key in use.
        if delivered && phase == KeyPhase::Down && !kp.code.is_modifier() {
            self.focus_visible = true;
        }
        delivered.then_some(target)
    }

    /// The node the sink `key` names, in the last frame's tree: one that
    /// declares `on_key`, is not disabled, and is not shut out by a
    /// modal.
    ///
    /// Asked of the tree and not of the hit list, because a key is not
    /// pointer input. The hit list is where a *point* finds a node, and
    /// a node outside its scroller's clip is not under any point, so it
    /// has no region there (`emit_node` is never reached for it) — while
    /// the keyboard reaches a node by having focus, which a node keeps
    /// wherever it is drawn. Before F79 the delivery read the hit list
    /// like a click, so a focused sink scrolled out of view, or drawn
    /// part-way to its place by `slide` or an `enter` offset, dropped
    /// every key typed at it until it came back.
    fn sink_node(&self, key: Key) -> Option<usize> {
        let i = (0..self.tree.len())
            .rev()
            .find(|&i| self.tree.keys[i] == key)?;
        let spec = &self.tree.specs[i];
        (spec.events().on_key().is_some() && !spec.disabled && self.interactive(i)).then_some(i)
    }

    /// Hands `event` with `data` to the sink `target` names, as its
    /// `on_key` message — the one delivery both key channels end in, and
    /// a custom editor's text, composition and reader's selection too
    /// (ADR 0047). False when the last frame declared no such sink.
    fn deliver_to_sink(
        &self,
        target: Key,
        event: EventKind,
        data: Value,
        out: &mut Vec<UiEvent>,
    ) -> bool {
        let Some(i) = self.sink_node(target) else {
            return false;
        };
        out.push(UiEvent::declared(
            event,
            self.tree.origins[i],
            self.tree.keys[i],
            self.tree.specs[i].events().on_key(),
            data,
        ));
        true
    }

    /// Delivers `event` with `data` to the sink the focused node reports
    /// to — the focused sink itself, or the nearest one above a focused
    /// control — as its `on_key` message, the way a `key` event is. A
    /// composition is never a control's to claim, so unlike `route_key`
    /// nothing is asked about the key. False with no sink to hear it.
    fn sink_event(&mut self, event: EventKind, data: Value, out: &mut Vec<UiEvent>) -> bool {
        let Some(i) = self.focus_index() else {
            // With nothing focused, the root sink that hears every
            // unclaimed key (`key_target`) hears this too — a paste a
            // shell asked for with nothing focused would otherwise
            // vanish (backlog C33). Not under a modal.
            if self.tree.is_empty() || self.modal.is_some() {
                return false;
            }
            let root = &self.tree.specs[0];
            if root.events().on_key().is_none() || root.disabled {
                return false;
            }
            return self.deliver_to_sink(self.tree.keys[0], event, data, out);
        };
        let target = if self.tree.specs[i].events().on_key().is_some() {
            self.tree.keys[i]
        } else {
            match self.enclosing_sink(i) {
                Some(j) => self.tree.keys[j],
                None => return false,
            }
        };
        self.deliver_to_sink(target, event, data, out)
    }

    // Both real and synthesized releases belong to the delivered down.
    // A new sink may have first seen a held key as an OS repeat.
    fn route_release(&mut self, kp: &KeyPress, held: &HeldKey, out: &mut Vec<UiEvent>) {
        if self.placement_of(held.sink) != held.owner {
            return;
        }
        let before = out.len();
        if self.route_key(&kp.clone().released(), KeyPhase::Up, out) != Some(held.sink) {
            out.truncate(before);
            return;
        }
        for event in &mut out[before..] {
            event.input_frame = held.frame;
            event.key_repeat = held.press.repeat;
        }
    }

    /// Lets go of every key the focused sink is holding, as if the user
    /// had released them: each becomes a `key: {phase="up"}` in the
    /// message of the sink that took the press. Called when focus moves — a keymap that
    /// armed a mode on the way down has to hear the way up, and the node
    /// it moved to never saw the press — and by drivers when the window
    /// loses the keyboard (Cmd-Tab while a key is down otherwise leaves it
    /// stuck down forever).
    pub fn release_held_keys(&mut self) {
        if self.keys_held.is_empty() {
            return;
        }
        let mut out = Vec::new();
        let mut held = std::mem::take(&mut self.keys_held);
        while !held.is_empty() {
            let mut down = held.remove(0);
            let kp = &mut down.press;
            // A modifier key's release reports the state after it, as a
            // real one does (ADR 0002, decision 15): its own bit off
            // unless its twin is still down to be let go of next. The
            // press stored it on (backlog RG85).
            let on = held.iter().any(|h| h.press.code == kp.code);
            match kp.code {
                KeyCode::Shift => kp.mods.shift = on,
                KeyCode::Ctrl => kp.mods.ctrl = on,
                KeyCode::Alt => kp.mods.alt = on,
                KeyCode::Super => kp.mods.super_key = on,
                _ => {}
            }
            self.route_release(&down.press, &down, &mut out);
        }
        // Pending rather than returned: the writers are `set_focus` and the
        // driver's window-focus report, neither of which is answering an
        // input event. `handle_input` appends it before returning, so a
        // click that moved focus and the release it forced arrive together.
        self.pending.append(&mut out);
    }

    /// The driver's report that this window gained or lost the keyboard:
    /// `env.focused`, plus the one rule that rides on it — a window that
    /// lost the keyboard lets go of every key its sink was holding, since
    /// the OS stops delivering key events to it and the release would
    /// never arrive. The rule lives here rather than in each driver so a
    /// Node test's `setEnv({focused: false})` and a C host's `kui_env_set`
    /// do what the windowed runner does, instead of each remembering to.
    /// The synthetic `up`s are pending, like `release_held_keys`'s, and so
    /// are the `release`s of the buttons `onButton` nodes held.
    pub fn set_focused(&mut self, focused: bool) {
        if self.env.focused == focused {
            return;
        }
        self.env.focused = focused;
        // The app hears it as a window event rather than diffing
        // `env.focused` every frame (backlog DX18).
        let phase = if focused { "focused" } else { "blurred" };
        self.pending.push(UiEvent::fact(
            EventKind::Window,
            Value::map([("phase", Value::str(phase))]),
        ));
        if !focused {
            self.release_held_keys();
            // The modifiers go with the keys: a Shift released in another
            // window never reaches this one, and a host that does not
            // resend the state on the way back (winit does; a C loop may
            // not) would otherwise leave every later press an extending
            // one. The app hears it as the `modifiers` event it is.
            let mut out = Vec::new();
            self.interaction.handle(
                InputEvent::Modifiers(crate::input::KeyMods::default()),
                &mut out,
            );
            // And the buttons an `onButton` node holds captured (backlog
            // F105): each owner hears its release now, with the cell it
            // lands in, rather than every later move as a drag.
            let n = self.interaction.release_buttons(&mut out);
            self.attach_pointer(&mut out, n);
            // And the primary button's hold (backlog RG75): a drag or a
            // slide ends where the pointer was, a caret drag, a
            // selection drag and a scrollbar drag stop, and the press
            // clicks nothing — the release, like the buttons', is not
            // coming here, and every move after the window came back
            // went on dragging with no button down.
            self.edit.dragging = None;
            self.select_dragging = None;
            self.press_slop = None;
            self.interaction.scrollbar_drag = None;
            self.press_opened = None;
            let n = self.interaction.release_primary(&mut out);
            self.attach_pointer(&mut out, n);
            self.interaction.primary_press_frame = 0;
            self.pending.append(&mut out);
            // And a held drag's follow: the release will not come here,
            // and a scroller stepping toward a pointer nobody holds any
            // more is a window asking for frames until one does.
            self.drag_follow = None;
        }
    }

    /// The sink a chord pressed now would reach, if any: the focused sink,
    /// the nearest one above the focused control, or the root's with
    /// nothing focused. What a
    /// driver asks before greying a menu row that spells a chord — a sink
    /// that would hear ⌘C may do anything with it, so the row stays lit.
    pub fn chord_sink(&self) -> Option<Key> {
        if self.edit.focused().is_some() {
            return None;
        }
        self.key_target(KeyCode::Char('c'), true)
    }

    /// Which node hears a raw press: the focused sink, the nearest sink
    /// above a focused control that does not claim the key, or nothing.
    ///
    /// `chord` is whether a modifier other than Shift is down. A chord is
    /// never a control's key — it is what a shortcut layer is made of — so
    /// it bubbles whatever the focused control would have done with the
    /// bare key.
    fn key_target(&self, code: KeyCode, chord: bool) -> Option<Key> {
        // With nothing focused there is nothing to claim, and the sink
        // that hears every unclaimed key in the tree — one on the root —
        // hears this one too (`docs/adr/0022`, decision 8). Not under a
        // modal, where the root is inert like everything outside it. A
        // shell used to take focus on the root to get this.
        let Some(i) = self.focus_index() else {
            // Tab is still the ring's: it enters, and the sink does not
            // hear it — a chord on it bubbles as any chord does.
            if self.tree.is_empty() || self.modal.is_some() || (!chord && code == KeyCode::Tab) {
                return None;
            }
            let root = &self.tree.specs[0];
            return (root.events().on_key().is_some() && !root.disabled)
                .then_some(self.tree.keys[0]);
        };
        // A sink that holds focus keeps everything, as it always has
        // (`docs/adr/0002`, decision 3).
        if self.tree.specs[i].events().on_key().is_some() {
            return Some(self.tree.keys[i]);
        }
        if !chord && self.claims(i, code) {
            return None;
        }
        self.enclosing_sink(i).map(|j| self.tree.keys[j])
    }

    /// Whether the key `code` pressed on the focused node `i` reaches a
    /// sink above it instead of the node itself — the question the
    /// `EditKey` and `Text` channels ask, so that both agree with the raw
    /// press channel about who owns the key. False with no sink above, so
    /// a key nothing claims does exactly what it did before.
    fn bubbles(&self, i: usize, code: KeyCode, chord: bool) -> bool {
        if !(chord || !self.claims(i, code)) {
            return false;
        }
        self.enclosing_sink(i).is_some()
            || (!chord && self.item_key_hears(i, code))
            || (chord && code == KeyCode::Char('a') && self.item_key_owner(i).is_some())
    }

    /// Whether `kp` is the select-all chord — the platform's primary
    /// modifier and A, Shift allowed — which a composite's `on_item_key`
    /// hears though it is a chord: in a list or a table, select all is the
    /// rows', as it is in every native one (Kit's multiple selection).
    fn select_all_chord(&self, kp: &KeyPress) -> bool {
        kp.code == KeyCode::Char('a')
            && kp.mods.primary_on(self.platform)
            && !kp.mods.alt
            && !(kp.mods.ctrl && kp.mods.super_key)
    }

    /// Whether the composite around the focused node `i` hears `code` as
    /// an `itemkey` (backlog C120): a key `i` does not claim, pressed
    /// without a chord, that is not Tab (the ring's), Escape (which lets
    /// go) or a modifier on its own. The question `bubbles` asks so the
    /// editing and text channels leave alone a key the raw press already
    /// handed the composite.
    fn item_key_hears(&self, i: usize, code: KeyCode) -> bool {
        !code.is_modifier()
            && !matches!(code, KeyCode::Tab | KeyCode::Escape)
            && !self.claims(i, code)
            && self.item_key_owner(i).is_some()
    }

    /// Hands the press `kp` to the composite whose focused item leaves it
    /// (backlog C120), as its `on_item_key` message with `itemkey: {the
    /// press, item, index, column?}` in it; whether it did. Asked before
    /// the sinks: the composite is nearer than any sink `item_key_owner`
    /// let it past. A key the composite takes is the keyboard in use, so
    /// the focus shows, as a sink's does.
    fn item_key(&mut self, kp: &KeyPress, out: &mut Vec<UiEvent>) -> bool {
        let chord = kp.mods.ctrl || kp.mods.alt || kp.mods.super_key;
        if self.edit.focused().is_some() || (chord && !self.select_all_chord(kp)) {
            return false;
        }
        let Some(i) = self.focused_control() else {
            return false;
        };
        // Select all is a chord, never type-ahead: what the item claims of
        // `a` alone is not asked.
        let hears = if chord {
            self.item_key_owner(i).is_some()
        } else {
            self.item_key_hears(i, kp.code)
        };
        if !hears {
            return false;
        }
        let Some((c, item)) = self.item_key_owner(i) else {
            return false;
        };
        let (index, column) = self.item_place(c, item);
        let mut data = kp.to_value(KeyPhase::Down);
        if let Value::Map(fields) = &mut data {
            fields.push(("item".into(), Value::Int(self.tree.keys[item].0 as i64)));
            fields.push(("index".into(), Value::Int(index as i64)));
            if let Some(column) = column {
                fields.push(("column".into(), Value::Int(column as i64)));
            }
        }
        out.push(UiEvent::declared(
            EventKind::ItemKey,
            self.tree.origins[c],
            self.tree.keys[c],
            self.tree.specs[c].events().on_item_key(),
            data,
        ));
        self.focus_visible = true;
        true
    }

    /// Whether the focused node `i` takes `code` for itself: the keys the
    /// core acts on *for that node*, which are exactly the keys that never
    /// bubble. Static — a press is resolved
    /// on its way down, before the channel that would act on it arrives,
    /// so the question has to be answerable from the node and the key
    /// alone rather than from what a handler did.
    fn claims(&self, i: usize, code: KeyCode) -> bool {
        use crate::access::Role;
        // A space bar reported as a character is still the space bar.
        let code = match code {
            KeyCode::Char(' ') => KeyCode::Space,
            c => c,
        };
        // Tab belongs to the ring wherever focus is: a shell sink that
        // heard every Tab would be this ADR's own bug in reverse.
        if code == KeyCode::Tab {
            return true;
        }
        // Only a control the core presses itself claims anything else; a
        // plain box someone focused by hand claims nothing.
        if self.focused_control() != Some(i) {
            return false;
        }
        let key = self.tree.keys[i];
        // Enter and Space activate what there is to activate: a node with
        // no click payload has nothing, so its Space is free to bubble.
        let activates = self
            .interaction
            .hits
            .iter()
            .rev()
            .find(|h| h.key == key)
            .is_some_and(|h| h.payload.is_some() || h.window.is_some());
        let item = crate::composite::owner(&self.tree, i, &mut Vec::new()).is_some();
        let slider = self.tree.specs[i].access().role == Some(Role::Slider);
        let changes = slider && self.tree.specs[i].events().on_change().is_some();
        match code {
            KeyCode::Enter => activates,
            // Inside a composite, Space either extends a type-ahead search
            // or presses the item (`docs/adr/0007`, decision 9).
            KeyCode::Space => activates || item,
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down => slider || item,
            KeyCode::Home | KeyCode::End => item || changes,
            // A list and a table page (ADR 0070).
            KeyCode::PageUp | KeyCode::PageDown => changes || item,
            // Type-ahead inside a composite; nothing anywhere else. A
            // search starts at a letter or a digit — a name's first
            // character — and goes on through anything: punctuation
            // nobody is typing a name with bubbles to a sink above, where
            // an app's `?` or `[` is a key of its own (backlog F259).
            KeyCode::Char(c) => item && (c.is_alphanumeric() || self.type_ahead_live()),
            _ => false,
        }
    }

    /// Whether the focused editor `key` takes the press `kp` for itself:
    /// every key its editing channel acts on (`KeyPress::edit_event` — the
    /// arrows, Home and End, the pages, Backspace, Delete, Enter, Tab,
    /// Escape, and whatever types), the clipboard and undo chords a driver
    /// performs for it (⌘C/X/V/A, ⌘Z, ⇧⌘Z, ⌘Y — the primary modifier, as
    /// the runner's `edit_chord` reads it), and anything pressed without
    /// Control or Command, which is typing: a Mac's Option composes ø,
    /// and a key with no text yet may be the first half of one — but not
    /// a function key, which is never either. Static,
    /// like `claims`: the press is resolved before the channel that acts
    /// on it arrives.
    fn editor_claims(&self, key: Key, kp: &KeyPress) -> bool {
        if kp.code == KeyCode::Tab && self.edit.keeps_tab(key) {
            return false;
        }
        if kp.edit_event_on(self.platform).is_some() {
            return true;
        }
        // A function key types nothing and begins no composition, so it is
        // not typing: F5 or F12 pressed in a field is the app's shortcut,
        // as it is from anywhere else in the window.
        if matches!(kp.code, KeyCode::F(_)) {
            return false;
        }
        let clipboard = kp.mods.primary_on(self.platform)
            && matches!(kp.code, KeyCode::Char(c) if "cxvazy".contains(c.to_ascii_lowercase()));
        clipboard || !(kp.mods.ctrl || kp.mods.super_key)
    }

    /// Whether the focused node is a key sink (it owns its keys).
    fn focused_sink(&self) -> bool {
        self.focus_index()
            .is_some_and(|i| self.tree.specs[i].events().on_key().is_some())
    }

    /// The focused node when it is a control the core presses itself:
    /// not an editor, not a key sink, and still focusable.
    fn focused_control(&self) -> Option<usize> {
        let i = self.focus_index()?;
        let spec = &self.tree.specs[i];
        let editor = matches!(self.tree.content[i], NodeContent::Edit(_));
        (!editor && spec.events().on_key().is_none() && crate::access::focusable(&self.tree, i))
            .then_some(i)
    }

    /// Activates node `key` the way a pointer click would — against the
    /// last frame's hit regions, so a disabled node emits nothing — for
    /// Enter, Space and an assistive-technology `click`. Focus follows
    /// into an editor or a sink, as a click's would.
    pub(crate) fn click_node(&mut self, key: Key, out: &mut Vec<UiEvent>) {
        self.activate_node(key, None, out);
    }

    fn activate_node(&mut self, key: Key, access_target: Option<usize>, out: &mut Vec<UiEvent>) {
        let (origin, payload, window, sound, takes_focus) =
            if let Some(h) = self.interaction.hits.iter().rev().find(|h| h.key == key) {
                (
                    h.origin,
                    h.payload.clone(),
                    h.window,
                    h.click_sound,
                    h.focusable && (h.edit_origin.is_some() || h.key_sink.is_some()),
                )
            } else if let Some(i) = access_target
                && self
                    .access_tree()
                    .get(key)
                    .is_some_and(|n| n.supports(crate::AccessAction::Click))
            {
                // Clipped controls keep their accessible actions, although painting
                // omitted their pointer hits. Activate the same declaration by key.
                let spec = &self.tree.specs[i];
                let origin = self.tree.origins[i];
                if matches!(self.tree.content[i], NodeContent::Edit(_)) {
                    (origin, None, None, None, true)
                } else {
                    (
                        origin,
                        spec.events().on_click().cloned(),
                        spec.window,
                        spec.interact().click_sound,
                        crate::access::focusable(&self.tree, i) && spec.events().on_key().is_some(),
                    )
                }
            } else {
                return;
            };
        // Not a press: the payload gains no `cell` and no `line` /
        // `byte` / `clicks` from wherever the pointer rests — only what
        // `Interaction::handle` made from a press does (`attach_pointer`)
        // — and the count the last press carried describes nothing now.
        self.interaction.note_synthetic_click();
        if let Some(sound) = sound {
            self.interaction.sound_requests.push(sound);
        }
        match (window, payload) {
            (Some(crate::window::WindowRole::Button(b)), _) => self
                .interaction
                .window_commands
                .push(b.command(self.env.window.id)),
            (None, Some(payload)) => out.push(UiEvent::declared(
                EventKind::Click,
                origin,
                key,
                Some(&payload),
                Value::Null,
            )),
            _ => {}
        }
        if takes_focus {
            self.move_focus(Some(key));
        }
    }

    /// Whether node `key` clicks on the press (`opens_on_press`, backlog
    /// C108), read off the last frame's tree, which the press was made
    /// against.
    fn opens_on_press(&self, key: Key) -> bool {
        self.tree.index_of(key).is_some_and(|i| {
            self.tree.specs[i]
                .interact
                .as_deref()
                .is_some_and(|s| s.opens_on_press)
        })
    }

    /// The release of a press that opened something on the way down
    /// (backlog C108), the press having landed on `trigger` at `at`:
    /// before the pointer moved, nothing — a quick click leaves the menu
    /// open for a second one, even when the menu put its current row under
    /// the pointer (C115). After moving, over a `menuItem` the frames since
    /// have drawn — the row of the menu the press put up — the item is
    /// clicked, as a native pop-up button's press, drag and release picks
    /// an option; over the trigger, nothing; anywhere else, the modal the
    /// press opened is dismissed, as a press outside it would be.
    fn release_opened(&mut self, trigger: Key, at: Vec2, out: &mut Vec<UiEvent>) {
        let Some(p) = self.interaction.cursor() else {
            return;
        };
        let moved = (p.x - at.x).abs() + (p.y - at.y).abs() > crate::input::DRAG_SLOP;
        if !moved {
            return;
        }
        let over = self.interaction.hit_at(p).map(|h| h.key);
        let item = over.filter(|&k| {
            k != trigger
                && self.tree.index_of(k).is_some_and(|i| {
                    crate::composite::role(&self.tree, i) == Some(crate::access::Role::MenuItem)
                })
        });
        if let Some(k) = item {
            self.click_node(k, out);
            return;
        }
        if over == Some(trigger) {
            return;
        }
        if let Some(modal) = self.modal()
            && !over.is_some_and(|k| self.within_modal(k))
        {
            self.dismiss(modal, "outside", out);
        }
    }

    /// Whether a key press is an accelerator (backlog C109): a key under
    /// the platform's primary modifier — ⌘ on a Mac, Ctrl elsewhere — and
    /// not the modifier on its own.
    pub(crate) fn is_accelerator(&self, kp: &crate::input::KeyPress) -> bool {
        kp.mods.primary_on(self.platform) && !kp.code.is_modifier()
    }

    /// Closes the app's own menu float, if one is the modal scope (backlog
    /// C109): a modal node whose role is `menu`, drawn by the view rather
    /// than one of the core's surfaces — Kit's select, a popover of rows.
    /// The float is asked to go (`dismiss: {reason}`), and until the frame
    /// that drops it the window is what that frame will see: the scope is
    /// the app's modal under it, if any, and focus is back where the float
    /// took it from, so a press routed next — ⌘C to the editor under a
    /// dropdown, a menu bar's Copy — lands there. Nothing happens while an
    /// editor inside the float has the keyboard: a filter field takes its
    /// own chords. True when a float was closed.
    pub(crate) fn leave_menu_float(
        &mut self,
        reason: DismissReason,
        out: &mut Vec<UiEvent>,
    ) -> bool {
        let Some((i, _, key)) = self.modal else {
            return false;
        };
        if self.tree.origins[i].is_core_surface()
            || crate::composite::role(&self.tree, i) != Some(crate::access::Role::Menu)
        {
            return false;
        }
        if self.edit.focused().is_some_and(|e| self.within_modal(e)) {
            return false;
        }
        self.dismiss(key, reason.as_str(), out);
        self.modal = (0..i)
            .rev()
            .find(|&j| {
                self.tree.specs[j].events().modal().is_some()
                    && !self.tree.origins[j].is_core_surface()
                    && self.tree.subtree_end(j) > i
            })
            .map(|j| (j, self.tree.subtree_end(j), self.tree.keys[j]));
        let back = self
            .modal_focus
            .iter()
            .find(|entry| entry.key == key)
            .and_then(|entry| entry.displaced)
            .filter(|k| self.tree.index_of(*k).is_some());
        self.move_focus(back);
        true
    }

    /// The modal `key` was asked to go away — Escape, or a press outside
    /// it. Reaches the app as the `modal` message with `dismiss: {reason}`
    /// in it; what happens next is the app's, since only it can stop
    /// declaring the node.
    fn dismiss(&mut self, key: Key, reason: &str, out: &mut Vec<UiEvent>) {
        let Some(i) = self.tree.index_of(key) else {
            return;
        };
        let data = Value::map([("reason", Value::str(reason))]);
        out.push(UiEvent::declared(
            EventKind::Dismiss,
            self.tree.origins[i],
            key,
            self.tree.specs[i].events().modal(),
            data,
        ));
    }

    /// The editor `key`'s `change`, `submit` or `cancel`, as the message
    /// its `on_change`, `on_submit` or `on_cancel` row declares — nothing
    /// when the editor declares no such row (ADR 0047, decision 7). A
    /// change carries the whole text after it, `change: {text}`; the
    /// other two carry no data. The text is copied only for an editor
    /// that declared `on_change`: a 100 000-line document's keystroke
    /// copied its 5.6 MB for nobody, and cost three times what it had
    /// (the alpha.60 pre-tag pass, `benches/editing.rs`).
    pub(crate) fn push_edit_event(&self, key: Key, event: EventKind, out: &mut Vec<UiEvent>) {
        self.push_editor_event_with(key, event, out, || match event {
            EventKind::Change => {
                Value::map([("text", Value::Str(self.edit.text(key).unwrap_or_default()))])
            }
            _ => Value::Null,
        });
    }

    /// An event on the editor `key` with `data`, as the message the row
    /// for `event` declares on it; nothing without the row.
    fn push_editor_event(&self, key: Key, event: EventKind, data: Value, out: &mut Vec<UiEvent>) {
        self.push_editor_event_with(key, event, out, || data);
    }

    /// [`Self::push_editor_event`] with the data made only once the row is
    /// known to be there.
    fn push_editor_event_with(
        &self,
        key: Key,
        event: EventKind,
        out: &mut Vec<UiEvent>,
        data: impl FnOnce() -> Value,
    ) {
        let Some(i) = self.tree.index_of(key) else {
            return;
        };
        let ev = self.tree.specs[i].events();
        let message = match event {
            EventKind::Change => ev.on_change(),
            EventKind::Submit => ev.on_submit(),
            EventKind::Cancel => ev.on_cancel(),
            EventKind::Boundary => ev.on_boundary(),
            _ => None,
        };
        let Some(message) = message else {
            return;
        };
        let data = data();
        out.push(UiEvent::declared(
            event,
            self.edit.origin_of(key).unwrap_or(OriginId::HOST),
            key,
            Some(message),
            data,
        ));
    }

    /// The window's selected text, for clipboard integration: the
    /// selection in a `selectable` scope when there is one, else the
    /// focused editor's. Only one of the two exists at a time — starting
    /// either clears the other
    /// — so this asks in that order rather than merging them.
    pub fn copy_selection(&self) -> Option<String> {
        self.note_read(|| replay::Read::Opaque);
        if self.selection.is_some() {
            return self.selection_text();
        }
        if self.cell_selection.is_some() {
            return self.cell_selection_text();
        }
        self.edit.copy_selection(self.edit.focused()?)
    }

    /// One selection per window, in the direction
    /// `set_selection` does not cover: an editor's selection started by
    /// the keyboard — Select All, Shift+arrows, a reader's
    /// `setTextSelection` — takes the window's one selection with it, so
    /// a scope's or a grid's highlight goes and Cmd-A / Cmd-C read the
    /// editor and not the label dragged over before Tab.
    fn editor_took_selection(&mut self, key: Key) {
        if self.edit.has_selection(key) {
            self.selection = None;
            self.cell_selection = None;
        }
    }

    /// Cuts the focused editor's selection, returning the removed text.
    /// A cut is an edit like any other, so the editor's `change` is
    /// pending for the caller to route — like a `resize`, since the
    /// caller is not answering an input event.
    pub fn cut_selection(&mut self) -> Option<String> {
        let input = self.clipboard_input('x');
        let key = self.edit.focused()?;
        let text = self.cut_editor(key)?;
        self.caret_input = input.source;
        let mut out = Vec::new();
        self.push_edit_event(key, EventKind::Change, &mut out);
        for event in &mut out {
            input.stamp(event);
        }
        self.pending.append(&mut out);
        Some(text)
    }

    /// Deletes editor `key`'s selection, returning what was there — the
    /// one mutation both cuts share; the `change` is the caller's to
    /// post where its batch goes.
    pub(crate) fn cut_editor(&mut self, key: Key) -> Option<String> {
        let text = self.edit.copy_selection(key)?;
        self.edit_with_fonts(|edit, fs| edit.delete_selection(key, fs));
        Some(text)
    }

    /// Where editor `key`'s caret is, in logical viewport px — zero wide,
    /// one line tall, where the last frame drew the editor — or `None`
    /// for a key with no editor in that frame. With
    /// [`Self::edit_caret_to`] it carries a column between an editor and
    /// whatever the app moves the keyboard to: a block editor's ↓ from a
    /// title into its first line lands under the title's caret (backlog
    /// F154). The rect [`Self::caret_rect`] answers for a text node, for
    /// an editor.
    pub fn edit_caret_rect(&mut self, key: Key) -> Option<Rect> {
        self.note_read(|| replay::Read::Opaque);
        let origin = self.interaction.edit_origin_of(key)?;
        let local = self.edit_with_fonts(|edit, fs| edit.caret_local(key, fs))?;
        Some(self.turned_rect(
            key,
            Rect::new(origin.x + local.x, origin.y + local.y, 0.0, local.h),
        ))
    }

    /// Puts editor `key`'s caret at the character nearest `point` (logical
    /// viewport px), with no selection, as a click there would — without
    /// the click: focus, the window's selection and the pointer are left
    /// alone, so an app moving the keyboard into the editor places its
    /// caret first and focuses it after (backlog F154). False for a key
    /// with no editor in the last frame.
    pub fn edit_caret_to(&mut self, key: Key, point: Vec2) -> bool {
        let Some(origin) = self.interaction.edit_origin_of(key) else {
            return false;
        };
        let q = self.unturned(key, point);
        let local = Vec2::new(q.x - origin.x, q.y - origin.y);
        self.edit_with_fonts(|edit, fs| edit.click(key, local, 1, false, fs));
        true
    }

    /// Current text of an editor by key.
    pub fn edit_text(&self, key: Key) -> Option<String> {
        let t = self.edit.text(key);
        // A password is not copied into a kept slot's journal, where
        // nothing zeroes it (backlog F177): a slot that reads one runs
        // again rather than replay.
        if self.edit.is_secure(key) {
            self.note_read(|| replay::Read::Opaque);
        } else {
            self.note_read(|| replay::Read::EditText(key, t.clone()));
        }
        t
    }

    /// Replaces an editor's text, leaving the caret at the end.
    ///
    /// The key need not have an editor behind it yet: an `update` that
    /// opens a rename field runs a frame ahead of the view that declares
    /// it, so the text is held and seeds the editor the next frame
    /// declares under this key, over its `initial`. Held for that one
    /// frame — a key nothing declares on it drops its text and raises
    /// [`crate::diag::EDIT_TEXT_WITHOUT_EDITOR`].
    ///
    /// Returns whether the text reached an editor now. `false` is the
    /// held case: nothing on screen changed, and a driver that redraws on
    /// it re-lowers the tree that declares no editor, which is the frame
    /// the hold expires on — so a binding asks for a redraw
    /// only on `true`.
    pub fn set_edit_text(&mut self, key: Key, text: &str) -> bool {
        let sess = &mut *self.session.state();
        self.edit
            .set_text(key, text, &mut sess.fonts, &sess.resources)
    }

    /// The same call by the name the view declares — an editor's `key`
    /// prop / `label` — for the app that has no key to give: the hex key
    /// comes from an event the node fired, and an editor a rename opens
    /// for the first time has fired none.
    ///
    /// A label some frame declared resolves now ([`Core::key_of`]) and
    /// this is [`Core::set_edit_text`] on that key. One nothing has
    /// declared — a first open, or a second one, since an editor closed
    /// in between was in no recent frame — is held for the next frame
    /// that declares an editor under it, and seeds it there. An editor
    /// retained while its key was off screen takes the text over its
    /// draft, which is what a `set_edit_text` by key cannot say.
    ///
    /// Held for that one frame: a label nothing declares on it drops its
    /// text and raises [`crate::diag::EDIT_TEXT_WITHOUT_EDITOR`].
    ///
    /// Returns whether the text reached an editor now, as
    /// [`Core::set_edit_text`] does; a label held is `false`.
    pub fn set_edit_text_by_label(&mut self, label: &str, text: &str) -> bool {
        match self.key_of(label) {
            Some(key) => self.set_edit_text(key, text),
            None => {
                self.edit.hold_label(label, text);
                false
            }
        }
    }

    /// The pointer shape for wherever the pointer is now, derived from the
    /// frame's hit regions (see [`crate::cursor`]). Per-frame output like
    /// the window commands, but a query rather than a drain: it is a state,
    /// not a queue, so a driver reads it after each input and each frame and
    /// only touches the window when the answer changes. Headless drivers
    /// never read it, and the core stays device-free.
    pub fn cursor_shape(&self) -> crate::cursor::CursorShape {
        self.interaction.cursor_shape()
    }

    /// Changes an existing hit region's cursor immediately, without layout
    /// or rendering. Useful for a custom editor whose cursor depends on the
    /// modifiers or the text under the pointer. The next view's `cursor`
    /// declaration replaces this value; a cached reframe preserves it.
    ///
    /// Returns false when `key` has no hit region in the finished frame.
    /// This does not create a hit region or request a frame. Other regions,
    /// captured drags and scrollbars retain their usual hit-test priority.
    pub fn set_cursor(&mut self, key: Key, shape: Option<crate::cursor::CursorShape>) -> bool {
        if !self.interaction.set_cursor(key, shape) {
            return false;
        }
        if let Some(i) = self.tree.index_of(key) {
            self.tree.specs[i].cursor = shape;
        }
        true
    }
}

/// The raw key an editing key came from, for the keys a focused control
/// acts on — the one place the two input channels have to name the same
/// press. `None` for the editing vocabulary
/// with no control behaviour behind it (Backspace, PageUp, Undo): those
/// arms do nothing on a control either way.
/// The key a `boundary` event names: one of the six that can meet an
/// edge, spelled as a key event spells it.
fn boundary_code(ek: EditKey) -> KeyCode {
    match ek {
        EditKey::Up => KeyCode::Up,
        EditKey::Down => KeyCode::Down,
        EditKey::Left => KeyCode::Left,
        EditKey::Right => KeyCode::Right,
        EditKey::Backspace => KeyCode::Backspace,
        _ => KeyCode::Delete,
    }
}

fn edit_key_code(ek: EditKey) -> Option<KeyCode> {
    Some(match ek {
        EditKey::Enter => KeyCode::Enter,
        EditKey::Escape => KeyCode::Escape,
        EditKey::Tab => KeyCode::Tab,
        EditKey::Left => KeyCode::Left,
        EditKey::Right => KeyCode::Right,
        EditKey::Up => KeyCode::Up,
        EditKey::Down => KeyCode::Down,
        EditKey::Home => KeyCode::Home,
        EditKey::End => KeyCode::End,
        _ => return None,
    })
}

/// The access tree is cached on a hash of what
/// derives it, so every input that hash misses is a frame that serves a
/// stale reading. One case per input `access::build` reads, each mutating
/// only that input and asserting the tree was derived again *and* came out
/// different; plus the case the cache exists for, where a frame changes
/// something the tree cannot see and keeps the one it had.
#[cfg(test)]
mod access_cache {
    use crate::access::{Live, Role};
    use crate::*;

    /// Builds a frame from `spec` on a keyed node with a text child, reads
    /// the access tree, and reports (how many derivations have happened,
    /// the tree's own hash).
    fn frame(core: &mut Core, spec: NodeSpec) -> (u64, u64) {
        let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
        ui.configure_root(NodeSpec::column());
        ui.text_in_keyed("node", spec, "hello", TextStyle::new(12.0));
        ui.finish();
        let hash = core.access_tree().hash;
        (core.access_rebuilds, hash)
    }

    /// The base node: a button, so it is a semantic node with a name.
    fn base() -> NodeSpec {
        NodeSpec::column()
            .size(40.0, 20.0)
            .on_click(Value::from(1.0))
            .label("Save")
    }

    /// Draws `first`, then `second`, and says whether the second frame
    /// derived the tree again and whether the tree changed.
    fn change(first: NodeSpec, second: NodeSpec) -> (bool, bool) {
        let mut core = Core::new();
        let (b0, h0) = frame(&mut core, first.clone());
        let (b1, h1) = frame(&mut core, second);
        (b1 > b0, h1 != h0)
    }

    /// The case the cache is for: a pointer moving over a hover background
    /// changes `style.bg` before the node is pushed, and the access tree
    /// cannot see a background. The tree is kept, not rebuilt.
    #[test]
    fn a_change_the_tree_cannot_see_keeps_the_tree() {
        let (rebuilt, moved) = change(base().bg(Color::WHITE), base().bg(Color::BLACK));
        assert!(!rebuilt, "a colour the access tree never reads rebuilt it");
        assert!(!moved, "and the tree would have been the same anyway");
    }

    /// And the same frame twice: no input moved at all.
    #[test]
    fn an_identical_frame_keeps_the_tree() {
        assert_eq!(change(base(), base()), (false, false));
    }

    macro_rules! moves_the_tree {
        ($($name:ident: $first:expr => $second:expr;)*) => {$(
            #[test]
            fn $name() {
                let (rebuilt, moved) = change($first, $second);
                assert!(rebuilt, "the tree was served from the cache");
                assert!(moved, "it was derived again but came out the same");
            }
        )*};
    }

    moves_the_tree! {
        label:        base().label("Save") => base().label("Open");
        description:  base() => base().description("Writes the file");
        role:         base() => base().role(Role::Checkbox);
        clickable:    NodeSpec::column().label("x") => NodeSpec::column().label("x").on_click(Value::from(1.0));
        disabled:     base() => base().disabled(true);
        live:         base() => base().live(Live::Polite);
        checked:      base().role(Role::Checkbox) => base().role(Role::Checkbox).checked(true);
        unchecked_item: base().role(Role::ListItem) => base().role(Role::ListItem).checked(false);
        multiselectable: base().role(Role::List) => base().role(Role::List).multiselectable();
        selected:     base().role(Role::Tab) => base().role(Role::Tab).selected(true);
        expanded:     base() => base().expanded(true);
        value_now:    base().role(Role::Slider) => base().role(Role::Slider).value_now(3.0);
        value_min:    base().role(Role::Slider).value_now(3.0) => base().role(Role::Slider).value_now(3.0).value_min(1.0);
        value_text:   base().role(Role::Slider) => base().role(Role::Slider).value_text("three");
        focusable:    NodeSpec::column().role(Role::Group).label("g")
                          => NodeSpec::column().role(Role::Group).label("g").focusable();
        rect:         base() => base().width(80.0);
    }

    /// The text a node is named by is not in its spec at all — it is the
    /// child text node's content, reached through the text system.
    #[test]
    fn the_text_a_node_reads_moves_the_tree() {
        let mut core = Core::new();
        let mut draw = |s: &str| {
            let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
            ui.configure_root(NodeSpec::column());
            ui.text(s, TextStyle::new(12.0));
            ui.finish();
            let h = core.access_tree().hash;
            (core.access_rebuilds, h)
        };
        let (b0, h0) = draw("hello");
        let (b1, h1) = draw("goodbye");
        assert!(b1 > b0 && h1 != h0, "a changed string kept its old node");
    }

    /// The clip a node was emitted under is not in its spec either: a
    /// clipping parent narrowing cuts the rect of a node whose own box
    /// stayed where it was.
    #[test]
    fn a_parents_clip_moves_the_tree() {
        let mut core = Core::new();
        let mut draw = |w: f32| {
            let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
            ui.configure_root(NodeSpec::column());
            let clipper = NodeSpec::column().size(w, 40.0).clip();
            ui.with(clipper, |ui| {
                ui.leaf_keyed("node", base());
            });
            ui.finish();
            let hash = core.access_tree().hash;
            (core.access_rebuilds, hash)
        };
        let (b0, h0) = draw(100.0);
        let (b1, h1) = draw(30.0);
        assert!(b1 > b0 && h1 != h0, "the clip moved and the tree did not");
    }

    /// Focus is the core's, not any node's spec.
    #[test]
    fn focus_moves_the_tree() {
        let mut core = Core::new();
        let (b0, h0) = frame(&mut core, base().focusable());
        core.set_key_focus(Some(Key::ROOT.str("node")));
        let (b1, h1) = frame(&mut core, base().focusable());
        assert!(b1 > b0 && h1 != h0, "focus moved and the tree did not");
    }

    /// So is the scroll offset, which is retained across frames and only
    /// ever reaches the tree through the store.
    #[test]
    fn a_scroll_offset_moves_the_tree() {
        let mut core = Core::new();
        // Tall content, or the offset clamps to zero and nothing moved.
        let scroller = || NodeSpec::column().size(40.0, 20.0).scroll_y().label("list");
        let draw = |core: &mut Core| {
            let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
            ui.configure_root(NodeSpec::column());
            ui.with_keyed("node", scroller(), |ui| {
                ui.leaf_keyed("tall", NodeSpec::column().height(400.0));
            });
            ui.finish();
            let h = core.access_tree().hash;
            (core.access_rebuilds, h)
        };
        let (b0, h0) = draw(&mut core);
        core.set_scroll(Key::ROOT.str("node"), Vec2::new(0.0, 7.0));
        let (b1, h1) = draw(&mut core);
        assert!(b1 > b0 && h1 != h0, "the offset moved and the tree did not");
    }

    /// An editor's text reaches the tree through the store, and its shaped
    /// runs through a version that stands in for them.
    #[test]
    fn editor_text_moves_the_tree() {
        let mut core = Core::new();
        let draw = |core: &mut Core, text: &str| {
            let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
            ui.configure_root(NodeSpec::column());
            let key = ui.text_edit(
                "name",
                text,
                &Default::default(),
                NodeSpec::column().size(120.0, 20.0),
            );
            ui.finish();
            let h = core.access_tree().hash;
            (core.access_rebuilds, h, key)
        };
        let (b0, h0, key) = draw(&mut core, "one");
        core.frame(Size::new(200.0, 100.0), 1.0).finish();
        core.set_edit_text(key, "typed");
        let (b1, h1, _) = draw(&mut core, "one");
        assert!(
            b1 > b0 && h1 != h0,
            "the editor's text moved and the tree did not"
        );
    }

    /// And the viewport, which is the root node's whole rect.
    #[test]
    fn the_viewport_moves_the_tree() {
        let mut core = Core::new();
        let mut draw = |w: f32| {
            let mut ui = core.frame(Size::new(w, 100.0), 1.0);
            ui.configure_root(NodeSpec::column());
            ui.leaf_keyed("node", base());
            ui.finish();
            let h = core.access_tree().hash;
            (core.access_rebuilds, h)
        };
        let (b0, h0) = draw(200.0);
        let (b1, h1) = draw(300.0);
        assert!(
            b1 > b0 && h1 != h0,
            "the viewport moved and the tree did not"
        );
    }
}
