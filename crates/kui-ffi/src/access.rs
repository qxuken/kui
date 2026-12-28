//! The access tree and the requests assistive technology sends back.

use super::*;

#[derive(Default)]
pub(crate) struct NodeStrings {
    pub name: Option<String>,
    pub description: Option<String>,
    pub value: Option<String>,
}

/// The access tree of the last finished frame, which is what assistive
/// technology sees: fills `out` with up to `cap` nodes in tree order (the
/// root first) and returns the total count, so a short buffer can be
/// resized and the call repeated. Strings stay valid until the next call
/// on this context. A host that never asks pays nothing.
#[unsafe(no_mangle)]
pub extern "C" fn kui_access_tree(ptr: *mut KuiCtx, out: *mut KuiAccessNode, cap: usize) -> usize {
    guard(0, || {
        let Some(c) = (unsafe { ctx(ptr) }) else {
            return 0;
        };
        if out.is_null() || cap == 0 {
            return c.core().access_tree().nodes.len();
        }
        let mut strings = std::mem::take(&mut c.last_access);
        let nodes = &c.core().access_tree().nodes;
        let total = nodes.len();
        strings.resize_with(total.min(cap), Default::default);
        let s = |s: &Option<String>| match s {
            Some(s) => KuiStr {
                ptr: s.as_ptr(),
                len: s.len(),
            },
            None => KuiStr {
                ptr: std::ptr::null(),
                len: 0,
            },
        };
        for (i, (n, buf)) in nodes.iter().zip(&mut strings).enumerate() {
            buf.name.clone_from(&n.name);
            buf.description.clone_from(&n.description);
            buf.value.clone_from(&n.value);
            let mut flags = 0;
            if n.value.is_some() {
                flags |= KUI_ACCESS_HAS_VALUE;
            }
            if n.selection.is_some() {
                flags |= KUI_ACCESS_HAS_SELECTION;
            }
            if n.focused {
                flags |= KUI_ACCESS_FOCUSED;
            }
            if let Some(checked) = n.checked {
                flags |= KUI_ACCESS_CHECKED_SET;
                if checked {
                    flags |= KUI_ACCESS_CHECKED;
                }
                if n.mixed {
                    flags |= KUI_ACCESS_MIXED;
                }
            }
            if n.number.is_some() {
                flags |= KUI_ACCESS_HAS_NUMBER;
            }
            if n.min.is_some() {
                flags |= KUI_ACCESS_HAS_MIN;
            }
            if n.max.is_some() {
                flags |= KUI_ACCESS_HAS_MAX;
            }
            if n.scroll.is_some() {
                flags |= KUI_ACCESS_HAS_SCROLL;
            }
            if n.anchor.is_some() && n.focus.is_some() {
                flags |= KUI_ACCESS_HAS_TEXT_SELECTION;
            }
            if n.disabled {
                flags |= KUI_ACCESS_DISABLED;
            }
            if n.multiselectable {
                flags |= KUI_ACCESS_MULTISELECTABLE;
            }
            if let Some(selected) = n.selected {
                flags |= KUI_ACCESS_SELECTED_SET;
                if selected {
                    flags |= KUI_ACCESS_SELECTED;
                }
            }
            if let Some(expanded) = n.expanded {
                flags |= KUI_ACCESS_EXPANDED_SET;
                if expanded {
                    flags |= KUI_ACCESS_EXPANDED;
                }
            }
            if n.pos_in_set.is_some() {
                flags |= KUI_ACCESS_HAS_POS_IN_SET;
            }
            if n.set_size.is_some() {
                flags |= KUI_ACCESS_HAS_SET_SIZE;
            }
            if n.modal {
                flags |= KUI_ACCESS_MODAL;
            }
            for (v, bit) in [
                (n.row_index, KUI_ACCESS_HAS_ROW_INDEX),
                (n.column_index, KUI_ACCESS_HAS_COLUMN_INDEX),
                (n.row_count, KUI_ACCESS_HAS_ROW_COUNT),
                (n.column_count, KUI_ACCESS_HAS_COLUMN_COUNT),
            ] {
                if v.is_some() {
                    flags |= bit;
                }
            }
            if n.cells_focus {
                flags |= KUI_ACCESS_CELLS_FOCUS;
            }
            match n.live {
                kui_core::Live::Off => {}
                kui_core::Live::Polite => flags |= KUI_ACCESS_LIVE_POLITE,
                kui_core::Live::Assertive => flags |= KUI_ACCESS_LIVE_ASSERTIVE,
            }
            let scroll = n.scroll.unwrap_or_default();
            let (sel_start, sel_end) = n.selection.unwrap_or((0, 0));
            unsafe {
                out.add(i).write(KuiAccessNode {
                    key: n.key.0,
                    parent: n.parent.map_or(0, |k| k.0),
                    origin: n.origin.0 as u32,
                    role: role_code(n.role),
                    flags,
                    actions: n.actions,
                    name: s(&buf.name),
                    description: s(&buf.description),
                    value: s(&buf.value),
                    x: n.rect.x,
                    y: n.rect.y,
                    w: n.rect.w,
                    h: n.rect.h,
                    caret: n.caret.unwrap_or(0) as u32,
                    selection_start: sel_start as u32,
                    selection_end: sel_end as u32,
                    value_now: n.number.unwrap_or(0.0),
                    value_min: n.min.unwrap_or(0.0),
                    value_max: n.max.unwrap_or(0.0),
                    scroll_x: scroll.x,
                    scroll_y: scroll.y,
                    scroll_max_x: scroll.max_x,
                    scroll_max_y: scroll.max_y,
                    anchor_run: n.anchor.map_or(0, |p| p.run.0),
                    anchor_char: n.anchor.map_or(0, |p| p.character as u32),
                    focus_run: n.focus.map_or(0, |p| p.run.0),
                    focus_char: n.focus.map_or(0, |p| p.character as u32),
                    run_count: n.runs.len() as u32,
                    pos_in_set: n.pos_in_set.unwrap_or(0) as u32,
                    set_size: n.set_size.unwrap_or(0) as u32,
                    orientation: orientation_code(n.orientation),
                    row_index: n.row_index.unwrap_or(0) as u32,
                    column_index: n.column_index.unwrap_or(0) as u32,
                    row_count: n.row_count.unwrap_or(0) as u32,
                    column_count: n.column_count.unwrap_or(0) as u32,
                })
            };
        }
        c.last_access = strings;
        total
    })
}

/// A request from assistive technology on node `key`: one KUI_ACCESS_*
/// action bit (the node must advertise it in `KuiAccessNode.actions`),
/// with `value` the new text for KUI_ACCESS_SET_VALUE (empty otherwise).
/// Resolved the way the pointer or keyboard equivalent would be: a click
/// emits the node's payload, focus lands on an editor, and a slider's
/// increment, decrement or set value arrives on its `on_change` as
/// `change: {value, phase}` (ADR 0047) — a slider without one does not
/// move — as a custom editor's set value arrives as `change: {text}`.
#[unsafe(no_mangle)]
pub extern "C" fn kui_input_access(ptr: *mut KuiCtx, key: u64, action: u32, value: KuiStr) {
    guard((), || {
        let Some(action) = kui_core::AccessAction::ALL
            .iter()
            .copied()
            .find(|a| a.bit() == action)
        else {
            return;
        };
        let value = (!value.ptr.is_null() && value.len > 0).then(|| kstr(value).into_owned());
        push_input(
            ptr,
            InputEvent::Access(kui_core::AccessRequest {
                key: Key(key),
                action,
                value,
                anchor: None,
                focus: None,
            }),
        );
    });
}

/// Only pointer-backed fields need to outlive the call.
#[derive(Default)]
pub(crate) struct RunStorage {
    text: String,
    lengths: Vec<u8>,
    positions: Vec<f32>,
    widths: Vec<f32>,
    words: Vec<u8>,
}

/// The laid-out text of editor node `key` as runs (see `KuiAccessRun`):
/// fills `out` with up to `cap` of them and returns the total. Runs are
/// what `KuiAccessNode.anchor_run` / `focus_run` and
/// `kui_input_access_text` refer to. Borrowed until the next
/// `kui_access_tree` / `kui_access_runs` on the context; a node with no
/// text (or no such node) has none.
#[unsafe(no_mangle)]
pub extern "C" fn kui_access_runs(
    ptr: *mut KuiCtx,
    key: u64,
    out: *mut KuiAccessRun,
    cap: usize,
) -> usize {
    guard(0, || {
        let Some(c) = (unsafe { ctx(ptr) }) else {
            return 0;
        };
        // The node's runs alone, held apart: replacing `last_access` here
        // freed every string the host's last kui_access_tree still held.
        let mut storage = std::mem::take(&mut c.last_runs);
        let runs = c
            .core()
            .access_tree()
            .get(Key(key))
            .map_or(&[][..], |n| &n.runs);
        let total = runs.len();
        if out.is_null() || cap == 0 {
            c.last_runs = storage;
            return total;
        }
        storage.resize_with(cap.min(total), RunStorage::default);
        for (i, (r, buf)) in runs.iter().zip(&mut storage).enumerate() {
            buf.text.clone_from(&r.text);
            buf.lengths.clone_from(&r.char_lengths);
            buf.positions.clone_from(&r.char_positions);
            buf.widths.clone_from(&r.char_widths);
            buf.words.clone_from(&r.word_starts);
            unsafe {
                out.add(i).write(KuiAccessRun {
                    key: r.key.0,
                    line: r.line as u32,
                    start: r.start as u32,
                    end: r.end as u32,
                    text: KuiStr {
                        ptr: buf.text.as_ptr(),
                        len: r.text.len(),
                    },
                    x: r.rect.x,
                    y: r.rect.y,
                    w: r.rect.w,
                    h: r.rect.h,
                    char_count: r.char_lengths.len() as u32,
                    char_lengths: buf.lengths.as_ptr(),
                    char_positions: buf.positions.as_ptr(),
                    char_widths: buf.widths.as_ptr(),
                    word_start_count: r.word_starts.len() as u32,
                    word_starts: buf.words.as_ptr(),
                    rtl: r.rtl as u32,
                })
            };
        }
        c.last_runs = storage;
        total
    })
}

/// A text request from assistive technology on editor node `key`:
/// KUI_ACCESS_SET_TEXT_SELECTION with the selection as run positions
/// (`anchor_*` the end that stays, `focus_*` the caret), or
/// KUI_ACCESS_REPLACE_SELECTED_TEXT / KUI_ACCESS_SET_VALUE with `value`.
/// A built-in editor applies it (its `change` follows an edit); a custom
/// editor gets it as the event a user doing the same would cause (ADR
/// 0047): a selection as `select: {anchor, focus}` and a replacement as
/// `text: {text}` in its `on_key` message, a set value as
/// `change: {text}` in its `on_change`.
#[unsafe(no_mangle)]
pub extern "C" fn kui_input_access_text(
    ptr: *mut KuiCtx,
    key: u64,
    action: u32,
    anchor_run: u64,
    anchor_char: u32,
    focus_run: u64,
    focus_char: u32,
    value: KuiStr,
) {
    guard((), || {
        let Some(action) = kui_core::AccessAction::ALL
            .iter()
            .copied()
            .find(|a| a.bit() == action)
        else {
            return;
        };
        let mut req = kui_core::AccessRequest::new(Key(key), action);
        if !value.ptr.is_null() && value.len > 0 {
            req.value = Some(kstr(value).into_owned());
        }
        if action == kui_core::AccessAction::SetTextSelection {
            req.anchor = Some(kui_core::TextPos {
                run: Key(anchor_run),
                character: anchor_char as usize,
            });
            req.focus = Some(kui_core::TextPos {
                run: Key(focus_run),
                character: focus_char as usize,
            });
        }
        push_input(ptr, InputEvent::Access(req));
    });
}

/// Says something once, with no node behind it: "Saved", "3 results".
/// `live` is KUI_LIVE_POLITE or KUI_LIVE_ASSERTIVE; KUI_LIVE_OFF and an
/// empty string are both no-ops, the first so a caller can gate politeness
/// without a branch. A region whose message is on screen is `KuiSpec.live`
/// instead.
///
/// A host holding the context calls this from wherever the event is
/// handled; called from a frame builder it fires every frame, which the
/// core reports as `announcement-repeated`.
#[unsafe(no_mangle)]
pub extern "C" fn kui_announce(ptr: *mut KuiCtx, text: KuiStr, live: u32) {
    guard((), || {
        let Some(c) = (unsafe { ctx(ptr) }) else {
            return;
        };
        let text = kstr(text);
        c.core()
            .announce(&text, kui_core::Live::from_index(live as usize));
    })
}

/// Drains queued announcements into `out` (up to `cap`; the rest are
/// dropped, so size it generously) and returns the count. The strings stay
/// valid until the next call on this context.
///
/// Drain every frame whether or not assistive technology is attached and
/// discard what you cannot deliver: an announcement kept is an
/// announcement said minutes late. kui_run does this itself.
#[unsafe(no_mangle)]
pub extern "C" fn kui_take_announcements(
    ptr: *mut KuiCtx,
    out: *mut KuiAnnouncement,
    cap: usize,
) -> usize {
    guard(0, || {
        let Some(c) = (unsafe { ctx(ptr) }) else {
            return 0;
        };
        if out.is_null() || cap == 0 {
            return 0;
        }
        c.last_announcements = c.core().take_announcements();
        let n = c.last_announcements.len().min(cap);
        for (i, a) in c.last_announcements.iter().take(n).enumerate() {
            unsafe {
                out.add(i).write(KuiAnnouncement {
                    text: KuiStr {
                        ptr: a.text.as_ptr(),
                        len: a.text.len(),
                    },
                    live: match a.live {
                        kui_core::Live::Off => KUI_LIVE_OFF,
                        kui_core::Live::Polite => KUI_LIVE_POLITE,
                        kui_core::Live::Assertive => KUI_LIVE_ASSERTIVE,
                    },
                })
            };
        }
        n
    })
}

// ---------------------------------------------------------------------------
// The platform bridge on a host's own window (backlog F269)

/// What `kui_access_attach` holds on a context: the host's bridge
/// (`kui_access::HostBridge`). Empty, and never made, in a build without
/// the `access` feature; the context's field is a pointer either way.
pub(crate) struct CtxAccess {
    #[cfg(feature = "access")]
    bridge: kui_access::HostBridge,
}

/// Puts the platform's accessibility API on the window a host made:
/// VoiceOver, Narrator and Orca read the context's access tree, and what
/// they ask for arrives as the input it is. `handle` is the window's
/// native handle — an `NSView *` or `NSWindow *` on macOS, an `HWND` on
/// Windows (before the window is first shown), ignored on Linux — on the
/// thread that made the window. False on a NULL or borrowed context (a
/// `kui_run` callback's: the runner bridges its own windows), a handle
/// the platform does not take, a view that already has a bridge, and a
/// build without the `access` feature. Attaching again replaces the
/// bridge.
///
/// From then on the host loop's own calls carry it: what a client asked
/// is applied at the next `kui_input_*`, [`kui_poll_event`] or
/// [`kui_frame_begin`], and [`kui_frame_finish`] takes the frame's
/// announcements and sends the tree while a client listens and it
/// changed. `env.system.assistive` reads none from here until a client
/// asks.
#[unsafe(no_mangle)]
pub extern "C" fn kui_access_attach(ptr: *mut KuiCtx, handle: *mut c_void) -> bool {
    guard(false, || {
        let Some(c) = (unsafe { ctx(ptr) }) else {
            return false;
        };
        // A borrowed context's core is the runner's (or an extension
        // host's), whose windows have the runner's bridge.
        if c._owned.is_none() {
            return false;
        }
        // The old bridge goes first: a view takes one at a time.
        detach(c);
        attach(c, handle)
    })
}

/// Supply the attached AT-SPI bridge with the window's client bounds in
/// physical screen pixels and keyboard focus. Other platforms ignore it.
#[unsafe(no_mangle)]
pub extern "C" fn kui_access_window_state(
    ptr: *mut KuiCtx,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    focused: bool,
) {
    guard((), || {
        #[cfg(feature = "access")]
        if let Some(c) = unsafe { ctx(ptr) }
            && let Some(a) = c.access.as_mut()
        {
            a.bridge
                .window_state(kui_core::Rect::new(x, y, w, h), focused);
        }
        #[cfg(not(feature = "access"))]
        let _ = (ptr, x, y, w, h, focused);
    })
}

/// Wake a sleeping AT-SPI host on a request. The callback runs on the
/// bridge's thread and must only post a nonblocking event. The host keeps
/// its user data alive until clearing the callback or detaching returns.
#[unsafe(no_mangle)]
pub extern "C" fn kui_access_set_waker(
    ptr: *mut KuiCtx,
    wake: Option<AccessWakeFn>,
    user: *mut c_void,
) {
    guard((), || {
        #[cfg(feature = "access")]
        if let Some(c) = unsafe { ctx(ptr) }
            && let Some(a) = c.access.as_mut()
        {
            // Opaque to kui. The host guarantees thread-safe use by wake.
            let user = user as usize;
            let callback =
                wake.map(|f| Box::new(move || f(user as *mut c_void)) as Box<dyn Fn() + Send>);
            a.bridge.set_waker(callback);
        }
        #[cfg(not(feature = "access"))]
        let _ = (ptr, wake, user);
    })
}

/// Takes the bridge [`kui_access_attach`] put on, restoring the window as
/// it was; `env.system.assistive` reads unknown again. Call it before
/// destroying the window. [`kui_ctx_free`] does it too. Nothing on a
/// context with none.
#[unsafe(no_mangle)]
pub extern "C" fn kui_access_detach(ptr: *mut KuiCtx) {
    guard((), || {
        if let Some(c) = unsafe { ctx(ptr) } {
            detach(c);
        }
    })
}

fn detach(c: &mut KuiCtx) {
    if c.access.take().is_some() {
        c.core().env.system.assistive = kui_core::Assistive::Unknown;
    }
}

#[cfg(feature = "access")]
fn attach(c: &mut KuiCtx, handle: *mut c_void) -> bool {
    let Some(bridge) = (unsafe { kui_access::HostBridge::attach(handle) }) else {
        return false;
    };
    // Up and nobody asking: "none", not the "unknown" of no bridge.
    c.core().env.system.assistive = kui_core::Assistive::None;
    c.access = Some(Box::new(CtxAccess { bridge }));
    true
}

#[cfg(not(feature = "access"))]
fn attach(_c: &mut KuiCtx, _handle: *mut c_void) -> bool {
    false
}

/// What a client asked since the host's last call, applied: its arrival
/// as `env.system.assistive`, its actions as the input they are, their
/// events queued for [`kui_poll_event`]. Called where the host's loop may
/// change the context and is outside a frame: each input, each poll, the
/// start of a frame. A context with no bridge pays a branch.
pub(crate) fn access_apply(c: &mut KuiCtx) {
    #[cfg(feature = "access")]
    if let Some(a) = c.access.as_mut() {
        let core: &mut Core = unsafe { &mut *c.core };
        let events = a.bridge.apply(core);
        c.absorb(events);
    }
    #[cfg(not(feature = "access"))]
    let _ = c;
}

/// After a finished frame: the bridge takes the announcements and sends
/// the tree when it changed.
pub(crate) fn access_publish(c: &mut KuiCtx) {
    #[cfg(feature = "access")]
    if let Some(a) = c.access.as_mut() {
        let core: &mut Core = unsafe { &mut *c.core };
        a.bridge.publish(core);
    }
    #[cfg(not(feature = "access"))]
    let _ = c;
}

/// Whether the bridge owes the host a turn: a request waiting, or a
/// client that asked and has had no tree yet.
pub(crate) fn access_owed(c: &KuiCtx) -> bool {
    #[cfg(feature = "access")]
    return c.access.as_ref().is_some_and(|a| a.bridge.owed());
    #[cfg(not(feature = "access"))]
    {
        let _ = c;
        false
    }
}
