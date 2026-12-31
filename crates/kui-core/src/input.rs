//! Input in, events out.
//!
//! A runner feeds [`InputEvent`]s, in logical coordinates, to
//! [`Core::handle_input`](crate::Core::handle_input). The core hit-tests
//! them against the frame that last finished (the standard immediate-mode
//! trade: a click lands on what was drawn) and answers with [`UiEvent`]s:
//! plain data, each carrying the node's key, the origin that declared
//! the node (the host app or an extension) and the window, so the runner
//! can route it without knowing what either looks like.
//!
//! What an input becomes depends on what the node under it declared: a
//! primary click on an `on_click` node is the node's message as the
//! payload, an `on_hover` node's message arrives with `hover: {...}` in
//! it, a focused
//! editor takes [`InputEvent::Text`] and [`InputEvent::Key`], a key sink
//! takes [`InputEvent::KeyDown`] and [`InputEvent::KeyUp`].
//!
//! ```rust
//! use kui_core::{Core, InputEvent, NodeSpec, Size, Vec2};
//!
//! let mut core = Core::new();
//! let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
//! ui.leaf_keyed("ok", NodeSpec::row().size(80.0, 30.0).on_click("ok"));
//! ui.finish();
//!
//! // A click is a move, a press and a release; the release resolves it.
//! core.handle_input(InputEvent::CursorMoved(Vec2::new(10.0, 10.0)));
//! core.handle_input(InputEvent::mouse_down(1));
//! let events = core.handle_input(InputEvent::mouse_up());
//! assert_eq!(events.len(), 1);
//! assert_eq!(events[0].payload.get_str("tag"), Some("ok"));
//! assert_eq!(Some(events[0].key), core.key_of("ok"));
//! ```

use crate::cursor::CursorShape;
use crate::geom::{Rect, Vec2};
use crate::key::Key;
use crate::tree::OriginId;
use crate::value::Value;
use crate::window::{WindowCommand, WindowId, WindowRole};

#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    /// Logical coordinates.
    CursorMoved(Vec2),
    CursorLeft,
    /// A button press. `clicks` is driver-measured multi-click state
    /// (1 = single, 2 = double, 3+ = triple) — the core is clock-free, so
    /// click timing lives with whoever owns the event loop. Only the
    /// primary button presses, drags and clicks; see [`MouseButton`].
    MouseDown {
        button: MouseButton,
        clicks: u8,
    },
    /// The release of `button`. A non-primary release resolves nothing:
    /// the primary button is the one that can be holding a press.
    MouseUp {
        button: MouseButton,
    },
    /// Wheel/trackpad delta in logical px (positive y = scroll up), a
    /// scroll gesture of its own: the same as
    /// [`InputEvent::ScrollGesture`] with `begins: true`. What a driver
    /// that cannot tell one gesture from the next sends, and what every
    /// door taking a bare delta (`kui_input_scroll`, Node's `scroll`)
    /// feeds.
    Scroll(Vec2),
    /// A wheel or trackpad delta that is part of a scroll *gesture*:
    /// a swipe and its momentum, or a wheel spun without
    /// a pause. `begins` is true on a gesture's first event. The target
    /// is chosen then, per axis — the innermost scroller under the
    /// pointer that can still move that way, a scroller at its limit
    /// passing the gesture to the one around it unless it says
    /// `overscroll: contain`, an `on_scroll` node taking the axes its
    /// `scroll_axes` names — and the rest of the gesture goes on to that
    /// target (it is *latched*) wherever the pointer or the content
    /// under it has gone since, until the next `begins`. An axis the
    /// gesture had not moved on picks its target the first time it
    /// does; a target whose node is gone, or behind a modal, is picked
    /// again. Where gestures begin and end is the driver's to say — the
    /// core is clock-free: the native runner begins one after a 200 ms
    /// pause, on a switch between a wheel's notches and a trackpad's
    /// pixels, and for a wheel on a pointer move.
    ScrollGesture {
        delta: Vec2,
        begins: bool,
    },
    /// A wheel's notches, in lines (positive y = scroll up), as part of
    /// a scroll gesture: routed and latched as [`InputEvent::ScrollGesture`]
    /// is, at the wheel feel's line distance (48 px by default), and on a scroll container a whole notch glides
    /// toward a target every further notch moves rather than jumping
    /// (ADR 0050) — unless `Core::set_smooth_wheel(false)` or the
    /// system's reduced motion. A fraction of a line — a precision
    /// touchpad on Windows, a high-resolution wheel — is applied as it
    /// comes, or added to a glide under way. A handler hears the pixels,
    /// unsmoothed. What the native runner sends for winit's `LineDelta`
    /// (`kui_input_wheel`, Node's `wheel`).
    Wheel {
        lines: Vec2,
        begins: bool,
    },
    /// A trackpad's pinch, as part of a pinch gesture (backlog F256):
    /// `delta` the magnification since the last event as the platform
    /// reports it (positive = zoom in, macOS's `magnification`), `begins`
    /// true on the gesture's first event. It is no scroll: no container
    /// moves for it. The gesture's first event picks the innermost node
    /// around the pointer that declared `on_scroll`, whatever its
    /// `scroll_axes` — one that names `scroll_mods` is passed by, as by a
    /// gesture begun with nothing held — and the rest of the gesture goes
    /// to it (*latched*) wherever the pointer goes, as its `on_scroll`
    /// message with `zoom` in the `scroll` data (`dx`/`dy` 0, `lines`
    /// null, `x`/`y` the pointer). A pinch begun over no such node is
    /// nobody's to its end; a latched node that is gone, or behind a
    /// modal, is picked again. A delta of 0 (the beginning macOS reports)
    /// latches and is heard by nobody. What the native runner sends for
    /// winit's `PinchGesture` (`kui_input_pinch`, Node's `pinch`).
    Pinch {
        delta: f32,
        begins: bool,
    },
    /// Committed text (typing, paste). Routed to the focused editor; with
    /// none, a printable character presses or searches the focused
    /// control. Never delivered to an `onKey` sink: the raw press already
    /// reached it as a `key` event carrying `text`, and a sink hearing
    /// both would type every character twice.
    Text(String),
    /// Text an IME committed at the end of a composition.
    /// Routed like `Text` to a focused editor; otherwise delivered to the
    /// focused sink as its `on_key` message with `text: {text}` in it — the
    /// one committed text
    /// the platform never reports as a key press with `text`, so it is the
    /// one a sink has to be told about. Drivers send `Ime::Commit` here and
    /// keep typing on `Text`.
    Commit(String),
    /// The clipboard's answer to a paste the app asked for
    /// (`Core::request_paste`, a menu's Paste), with what the pasteboard
    /// said about it. Routed exactly as [`InputEvent::Commit`]
    /// is — a focused editor takes it as typing, a focused sink hears
    /// its `on_key` message with `text: {text}` in it — and the event's
    /// `text` gains `concealed: true` and `transient: true` for the markers
    /// that are
    /// set, and nothing for those that are not.
    ///
    /// A variant of its own rather than two fields on `Commit`, so every
    /// match on a commit still compiles and a driver that answers with a
    /// bare `Commit` (an older C or Node host) is still an answer: both
    /// clear the one-ask gate, and a `Commit` is a paste
    /// whose pasteboard marked nothing.
    Paste {
        text: String,
        marks: ClipboardMarks,
    },
    /// In-progress IME composition (text and the caret byte range inside
    /// it), inserted inline at the focused editor's caret as an uncommitted
    /// marked range: following text shifts and the paragraph rewraps.
    /// Empty text cancels it; the commit arrives separately as `Commit`.
    /// With no editor focused it goes to the focused sink as
    /// its `on_key` message with `preedit: {text, cursor: [start, end] |
    /// null}` in it, an
    /// empty `text` meaning the composition ended without a commit.
    Preedit(String, Option<(usize, usize)>),
    /// Navigation/editing key. Routed to the focused editor.
    Key(EditKey, Mods),
    /// A full key press, routed to whatever holds key focus (see
    /// `Core::set_key_focus`). Apps that own their own text model take
    /// keys through this instead of the editor path.
    KeyDown(KeyPress),
    /// The release of a key, routed the way [`InputEvent::KeyDown`] is —
    /// so a held-key interaction (WASD, press-and-hold to preview, a key
    /// that arms a mode) is a pair of events, not a guess about timing.
    /// Only a key whose press was delivered produces one: a release the
    /// focused sink never saw the press of is dropped, and focus moving
    /// away while a key is held synthesizes the release first (see
    /// `Core::release_held_keys`). The core clears `text` and `repeat` on
    /// the way out — a release inserts nothing and never repeats.
    KeyUp(KeyPress),
    /// A request from assistive technology (see [`crate::access`]):
    /// activate, focus, set an editor's text, scroll. Resolved in the core
    /// the way the pointer or keyboard equivalent would be, so the app
    /// sees the same events either way.
    Access(crate::access::AccessRequest),
    /// The physical modifier state changed. Reaches the host as a
    /// `{kind="modifiers", shift, ctrl, alt, super}` event on the root (an
    /// Elm-style app keeps it in its model and lets the view react — a
    /// Cmd-held drag overlay, a hint bar) and is queryable while building
    /// a frame (`Ui::modifiers`).
    Modifiers(KeyMods),
    /// A force click at a point in logical viewport coordinates: the
    /// press deepened past the second stage of a Force Touch trackpad.
    ///
    /// Routed like the secondary press — the topmost node under the point,
    /// no focus moved, no caret placed, no click — because it arrives
    /// *during* an ordinary press that is still running, and the click
    /// that press produces still happens afterwards. Over text it selects
    /// the word and asks the host to look it up; anywhere else it reaches
    /// a node declaring `on_force_click`.
    ///
    /// macOS-only in practice: no other platform winit supports reports
    /// pressure at all, and there a user can switch it off.
    ForceClick(Vec2),
    /// Files dragged in from the OS are over the window at `at` (logical
    /// viewport coordinates) — entering and moving alike: the core tells
    /// the two apart by whether the zone under the point changed, and a
    /// change is the old zone's `leave` then the new one's `enter`.
    /// `paths` are the OS paths as the driver reported them.
    /// A repeat at the same point emits nothing.
    DragFiles {
        paths: Vec<String>,
        at: Vec2,
    },
    /// The dragged files were released at `at`: the zone there hears
    /// its `on_drop` message with `drop: {phase="drop"}` in it and nothing
    /// hears a `leave`; with no
    /// zone there, nothing is emitted and whatever was lit hears its
    /// `leave`.
    DropFiles {
        paths: Vec<String>,
        at: Vec2,
    },
    /// The dragged files left the window, or the OS ended the drag
    /// elsewhere: the lit zone hears its `leave`.
    DragCancel,
    /// A file dialog's answer: the paths the user picked,
    /// none for a dialog cancelled. Whoever asked with
    /// `Core::request_files` hears the message it gave with `files: {paths}`
    /// in it; with no ask outstanding it is dropped.
    Files(Vec<String>),
    /// The OS asked the app to open these documents (backlog F124): the
    /// Finder's Open With, a file dropped on the Dock icon, `open -a`, a
    /// double-click on a document whose type the app declares. Unlike
    /// [`InputEvent::Files`] nothing asked for it, so it is always
    /// delivered: the host hears `{kind:"open", paths}` on the root of the
    /// window it was handed to (the main window, in the runner). `paths`
    /// are file-system paths as strings; an empty list emits nothing. A
    /// URL of a scheme of the app's own is not a path and is not carried
    /// here — the payload leaves room for a `urls` beside `paths`.
    ///
    /// The macOS runner sends it, at launch (before the window opens: the
    /// paths wait for it) and while running; on Windows and Linux the
    /// documents arrive in the process's arguments instead, and nothing
    /// sends it.
    Open(Vec<String>),
}

/// What the pasteboard said about the text a paste brought back: the markers
/// password managers set on a copied secret, after the
/// convention at nspasteboard.org that 1Password, Bitwarden, KeePassXC and
/// the macOS clipboard managers follow. Read by the driver, which owns the
/// clipboard, and handed over with the text as [`InputEvent::Paste`].
///
/// Where the runner reads each:
///
/// - `concealed`: the macOS pasteboard type `org.nspasteboard.ConcealedType`;
///   on Windows the registered format
///   `ExcludeClipboardContentFromMonitorProcessing` being present.
/// - `transient`: `org.nspasteboard.TransientType`; on Windows the format
///   `CanIncludeInClipboardHistory` holding 0.
///
/// The runner does not read them on Linux yet — KDE's
/// `x-kde-passwordManagerHint: secret` is a MIME type arboard writes but
/// cannot list — so there both stay false.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ClipboardMarks {
    /// The text is a secret: do not show it, log it or keep it anywhere.
    pub concealed: bool,
    /// The text is on the clipboard for a moment: do not keep it in a
    /// history.
    pub transient: bool,
}

impl ClipboardMarks {
    /// Both markers: what a password manager puts on a secret it copies,
    /// and what `Core::set_clipboard_secret` writes.
    pub const SECRET: Self = Self {
        concealed: true,
        transient: true,
    };

    /// Neither marker set.
    pub fn is_empty(self) -> bool {
        !self.concealed && !self.transient
    }

    /// As bits, the C ABI's spelling: `KUI_PASTE_CONCEALED` 1,
    /// `KUI_PASTE_TRANSIENT` 2.
    pub fn bits(self) -> u32 {
        self.concealed as u32 | (self.transient as u32) << 1
    }

    /// From [`ClipboardMarks::bits`]; unknown bits are ignored.
    pub fn from_bits(bits: u32) -> Self {
        Self {
            concealed: bits & 1 != 0,
            transient: bits & 2 != 0,
        }
    }
}

/// Which button a press came from — driver-facing rather than shaped after
/// any one windowing library, so every driver maps its own vocabulary onto
/// this one.
///
/// Only [`MouseButton::Primary`] drives the pointer model: it presses,
/// drags, places the caret and produces `on_click`. A
/// [`MouseButton::Secondary`] press asks the node under it for a context
/// menu (`NodeSpec::on_context_menu`) and touches nothing else — not
/// focus, not the caret, not a scrollbar thumb — because a right-click on
/// a selection has to leave that selection alone. Every non-primary
/// button, the secondary one included, reaches a node that claims it with
/// `NodeSpec::on_button`: its press, the motion while it is
/// held and its release, captured by that node; a claimed secondary press
/// is that node's instead of a context menu. A non-primary press moves no
/// focus, caret, selection or scrollbar either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MouseButton {
    /// The button that clicks and drags. The OS has already applied a
    /// left-handed swap, so this is not necessarily the left one.
    #[default]
    Primary,
    /// The context-menu button.
    Secondary,
    Middle,
    /// A button this vocabulary does not name (back, forward, thumb
    /// buttons), by driver index.
    Other(u8),
}

impl MouseButton {
    /// The number bindings pass buttons as: 0 primary, 1 secondary,
    /// 2 middle, `3 + n` for `Other(n)`.
    pub fn code(self) -> u32 {
        match self {
            MouseButton::Primary => 0,
            MouseButton::Secondary => 1,
            MouseButton::Middle => 2,
            MouseButton::Other(n) => 3 + n as u32,
        }
    }

    /// Inverse of [`MouseButton::code`]; anything past the named three is
    /// an `Other`, saturating rather than wrapping.
    pub fn from_code(code: u32) -> Self {
        match code {
            0 => MouseButton::Primary,
            1 => MouseButton::Secondary,
            2 => MouseButton::Middle,
            n => MouseButton::Other((n - 3).min(u8::MAX as u32) as u8),
        }
    }

    /// The three buttons that have a name, in code order. `Other` has no
    /// name: a binding that needs one takes a [`MouseButton::code`].
    pub const NAMED: [MouseButton; 3] = [
        MouseButton::Primary,
        MouseButton::Secondary,
        MouseButton::Middle,
    ];

    /// The wire name of a named button (`"primary"`, `"secondary"`,
    /// `"middle"`); `None` for an `Other`.
    pub fn name(self) -> Option<&'static str> {
        match self {
            MouseButton::Primary => Some("primary"),
            MouseButton::Secondary => Some("secondary"),
            MouseButton::Middle => Some("middle"),
            MouseButton::Other(_) => None,
        }
    }

    /// The three named buttons by name, for bindings that spell them as
    /// strings: the inverse of [`Self::name`].
    pub fn from_name(name: &str) -> Option<Self> {
        Self::NAMED.into_iter().find(|b| b.name() == Some(name))
    }

    /// The value a `button` event carries for this button: its name for a
    /// named one, its [`MouseButton::code`] for an
    /// `Other`.
    pub fn to_value(self) -> Value {
        match self.name() {
            Some(name) => Value::str(name),
            None => Value::Int(self.code() as i64),
        }
    }
}

/// Which of the non-primary buttons a node's `on_button` claims:
/// [`Buttons::SECONDARY`], [`Buttons::MIDDLE`] and
/// [`Buttons::OTHER`] (every button past the named three), or-ed together.
/// A node declaring `on_button` claims [`Buttons::ALL`] unless it says
/// otherwise. The primary button is never in it: that one presses, drags
/// and clicks for every node.
///
/// The C ABI's spelling is the same bits (`KuiSpec.buttons`: 1 secondary,
/// 2 middle, 4 other), a zeroed field meaning all three; the schema's is
/// the names, `"secondary middle"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Buttons(u8);

impl Buttons {
    /// Claims nothing: an `on_button` that hears no press.
    pub const NONE: Self = Self(0);
    /// The context-menu button. Claimed, its press is the owner's
    /// `button` event instead of a `contextmenu` event or the stock menu.
    pub const SECONDARY: Self = Self(1);
    pub const MIDDLE: Self = Self(2);
    /// Every button past the named three (back, forward, thumb buttons).
    pub const OTHER: Self = Self(4);
    pub const ALL: Self = Self(7);

    /// Whether `button` is in the set. The primary button never is.
    pub fn contains(self, button: MouseButton) -> bool {
        let bit = match button {
            MouseButton::Primary => return false,
            MouseButton::Secondary => Self::SECONDARY,
            MouseButton::Middle => Self::MIDDLE,
            MouseButton::Other(_) => Self::OTHER,
        };
        self.0 & bit.0 != 0
    }

    /// As bits, the C ABI's spelling: 1 secondary, 2 middle, 4 other.
    pub const fn bits(self) -> u32 {
        self.0 as u32
    }

    /// From [`Buttons::bits`]; unknown bits are ignored. Zero is
    /// [`Buttons::NONE`] here: it is the C binding that reads a zeroed
    /// field as all three, being a field the host never set.
    pub fn from_bits(bits: u32) -> Self {
        Self((bits & Self::ALL.0 as u32) as u8)
    }

    /// From the schema's spelling: names separated by spaces or commas —
    /// `"middle"`, `"secondary middle"`, `"secondary, middle, other"`. A
    /// word that is none of the three is skipped, so a string of none of
    /// them claims nothing: a typo never takes the secondary button away
    /// from a context menu.
    pub fn parse(names: &str) -> Self {
        names.split(|c: char| c == ',' || c.is_whitespace()).fold(
            Self::NONE,
            |set, name| match name {
                "secondary" => set | Self::SECONDARY,
                "middle" => set | Self::MIDDLE,
                "other" => set | Self::OTHER,
                _ => set,
            },
        )
    }
}

impl Default for Buttons {
    fn default() -> Self {
        Self::ALL
    }
}

impl std::ops::BitOr for Buttons {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for Buttons {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl InputEvent {
    /// A primary-button press — the spelling drivers and tests want when
    /// they only ever send one button.
    pub fn mouse_down(clicks: u8) -> Self {
        InputEvent::MouseDown {
            button: MouseButton::Primary,
            clicks,
        }
    }

    /// A primary-button release.
    pub fn mouse_up() -> Self {
        InputEvent::MouseUp {
            button: MouseButton::Primary,
        }
    }
}

/// Editing keys, decoupled from any windowing library's key codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Enter,
    Tab,
    SelectAll,
    /// Undo/redo of the edit widget's own history (drivers map the platform
    /// chords; hosts with their own text model never see these — they take
    /// the raw chord through `KeyDown`).
    Undo,
    Redo,
    Escape,
}

impl EditKey {
    /// Every editing key, in declaration order — the list a binding's
    /// name table and a generated type union are checked against, so a
    /// key added here reaches C, Node and TypeScript or fails a build.
    pub const ALL: [EditKey; 16] = [
        EditKey::Left,
        EditKey::Right,
        EditKey::Up,
        EditKey::Down,
        EditKey::Home,
        EditKey::End,
        EditKey::PageUp,
        EditKey::PageDown,
        EditKey::Backspace,
        EditKey::Delete,
        EditKey::Enter,
        EditKey::Tab,
        EditKey::SelectAll,
        EditKey::Undo,
        EditKey::Redo,
        EditKey::Escape,
    ];

    /// The wire name a binding spells the key as (`"pageup"`,
    /// `"selectall"`: lower case, no separator).
    pub fn name(self) -> &'static str {
        match self {
            EditKey::Left => "left",
            EditKey::Right => "right",
            EditKey::Up => "up",
            EditKey::Down => "down",
            EditKey::Home => "home",
            EditKey::End => "end",
            EditKey::PageUp => "pageup",
            EditKey::PageDown => "pagedown",
            EditKey::Backspace => "backspace",
            EditKey::Delete => "delete",
            EditKey::Enter => "enter",
            EditKey::Tab => "tab",
            EditKey::SelectAll => "selectall",
            EditKey::Undo => "undo",
            EditKey::Redo => "redo",
            EditKey::Escape => "escape",
        }
    }

    /// The key a wire name spells: the inverse of [`Self::name`].
    pub fn from_name(name: &str) -> Option<EditKey> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// Modifier state for editing keys. `word` is Alt/Option (word-wise motion),
/// `doc` is the platform primary modifier (line/document-wise motion), and
/// `ctrl` is Control itself, whatever the platform (backlog C94): off a Mac
/// it is held whenever `doc` is, and on one it is the key ⌘ is not — what
/// an app's binding of Ctrl+Tab or Ctrl+Enter, and Tab's way out of a
/// multiline editor, read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub word: bool,
    pub doc: bool,
    pub ctrl: bool,
}

impl Mods {
    /// No modifier held: what the `with_*` steps start from —
    /// `Mods::NONE.with_shift().with_word()`.
    pub const NONE: Mods = Mods {
        shift: false,
        word: false,
        doc: false,
        ctrl: false,
    };

    pub const fn with_shift(mut self) -> Self {
        self.shift = true;
        self
    }

    pub const fn with_word(mut self) -> Self {
        self.word = true;
        self
    }

    pub const fn with_doc(mut self) -> Self {
        self.doc = true;
        self
    }

    pub const fn with_ctrl(mut self) -> Self {
        self.ctrl = true;
        self
    }
}

/// A physical key press: the full keyboard, decoupled from any windowing
/// library. [`EditKey`] is the input widget's closed navigation vocabulary;
/// this is what apps that own their own text model bind against — an editor
/// with modal keymaps, a game, a scripted panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCode {
    /// A character-producing key, as the active layout produced it — `W`
    /// and `$` arrive as themselves (shift already applied), which is what
    /// keymaps bind against.
    ///
    /// A layout that produces something outside ASCII does not reach here:
    /// the driver substitutes the US-QWERTY key at that position, as Shift
    /// prints it (`J`, `:`; unshifted under Alt), so a keymap written in
    /// Latin keeps working on a Cyrillic, Greek, Hebrew or Arabic layout
    /// instead of matching nothing at all. `text` is still the layout's
    /// own character. See [`KeyPress::from_layout`], [`KeyPress::physical`]:
    /// the layout still wins whenever it speaks ASCII.
    Char(char),
    /// Function key: `F(1)` .. `F(35)`.
    F(u8),
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Enter,
    Tab,
    Escape,
    Space,
    Insert,
    /// Print Screen / SysRq.
    PrintScreen,
    /// Pause / Break.
    Pause,
    /// The context-menu key (the one beside the right-hand Ctrl).
    Menu,
    /// The keypad's middle key with Num Lock off (X11's `KP_Begin`), and
    /// Clear where a keyboard has one.
    Clear,
    /// The modifier keys themselves, which side in [`KeyPress::location`].
    /// Heard only by a sink that asked for them
    /// ([`crate::NodeSpec::modifier_keys`]): to every other sink a
    /// modifier is only ever held, in [`KeyMods`], and a Shift pressed
    /// between two keys of a sequence must not read as a key between
    /// them.
    Shift,
    Ctrl,
    Alt,
    /// Command on a Mac, the Windows key, Super.
    Super,
    /// The lock keys, as keys; what they lock is [`KeyPress::locks`].
    /// Modifier keys as far as delivery goes (see [`KeyCode::Shift`]).
    CapsLock,
    NumLock,
    ScrollLock,
    MediaPlay,
    MediaPause,
    MediaPlayPause,
    MediaStop,
    MediaNext,
    MediaPrev,
    MediaRecord,
    MediaFastForward,
    MediaRewind,
    VolumeUp,
    VolumeDown,
    VolumeMute,
    /// A key this vocabulary doesn't name; `KeyPress::text` may still carry
    /// what it would insert.
    Unknown,
}

/// Every named key with its payload name, in one table so
/// [`KeyCode::name`] and [`KeyCode::from_name`] cannot drift apart —
/// all but `Char` and `F`, which are spelled by rule.
const NAMED_KEYS: [(KeyCode, &str); 38] = [
    (KeyCode::Left, "left"),
    (KeyCode::Right, "right"),
    (KeyCode::Up, "up"),
    (KeyCode::Down, "down"),
    (KeyCode::Home, "home"),
    (KeyCode::End, "end"),
    (KeyCode::PageUp, "pageup"),
    (KeyCode::PageDown, "pagedown"),
    (KeyCode::Backspace, "backspace"),
    (KeyCode::Delete, "delete"),
    (KeyCode::Enter, "enter"),
    (KeyCode::Tab, "tab"),
    (KeyCode::Escape, "escape"),
    (KeyCode::Space, "space"),
    (KeyCode::Insert, "insert"),
    (KeyCode::PrintScreen, "printscreen"),
    (KeyCode::Pause, "pause"),
    (KeyCode::Menu, "menu"),
    (KeyCode::Clear, "clear"),
    (KeyCode::Shift, "shift"),
    (KeyCode::Ctrl, "ctrl"),
    (KeyCode::Alt, "alt"),
    (KeyCode::Super, "super"),
    (KeyCode::CapsLock, "capslock"),
    (KeyCode::NumLock, "numlock"),
    (KeyCode::ScrollLock, "scrolllock"),
    (KeyCode::MediaPlay, "mediaplay"),
    (KeyCode::MediaPause, "mediapause"),
    (KeyCode::MediaPlayPause, "mediaplaypause"),
    (KeyCode::MediaStop, "mediastop"),
    (KeyCode::MediaNext, "medianext"),
    (KeyCode::MediaPrev, "mediaprev"),
    (KeyCode::MediaRecord, "mediarecord"),
    (KeyCode::MediaFastForward, "mediafastforward"),
    (KeyCode::MediaRewind, "mediarewind"),
    (KeyCode::VolumeUp, "volumeup"),
    (KeyCode::VolumeDown, "volumedown"),
    (KeyCode::VolumeMute, "volumemute"),
];

impl KeyCode {
    /// Stable lowercase name for the data payload: `"a"`, `"f5"`, `"pageup"`.
    /// Bindings in C and Lua match on these.
    pub fn name(self) -> String {
        match self {
            KeyCode::Char(c) => c.to_string(),
            KeyCode::F(n) => format!("f{n}"),
            KeyCode::Unknown => "unknown".into(),
            named => NAMED_KEYS
                .iter()
                .find(|(k, _)| *k == named)
                .map_or("unknown", |(_, n)| n)
                .into(),
        }
    }

    /// Every key this vocabulary names but `Char` and `F`, with its
    /// payload name — for a binding that lists them (the generated key
    /// name types) and a test that walks them.
    pub fn named() -> &'static [(KeyCode, &'static str)] {
        &NAMED_KEYS
    }

    /// Whether this is a modifier or lock key — heard only by a sink
    /// that asked for them ([`crate::NodeSpec::modifier_keys`]).
    pub fn is_modifier(self) -> bool {
        matches!(
            self,
            KeyCode::Shift
                | KeyCode::Ctrl
                | KeyCode::Alt
                | KeyCode::Super
                | KeyCode::CapsLock
                | KeyCode::NumLock
                | KeyCode::ScrollLock
        )
    }

    /// The inverse of [`KeyCode::name`]: the name a binding spells a key
    /// with. A single character is that character (already
    /// layout-resolved, so `"W"` and `"$"` arrive as themselves), `"f1"`
    /// .. `"f35"` a function key, and the rest are the names above.
    /// `None` for a name this vocabulary does not know — every binding
    /// that takes keys as strings parses them here, so they cannot drift
    /// apart.
    pub fn from_name(s: &str) -> Option<KeyCode> {
        Self::parse_name(s, false)
    }

    // Shortcut names ignore ASCII case. Wire names remain case-sensitive.
    pub(crate) fn parse_name(s: &str, ignore_case: bool) -> Option<KeyCode> {
        let mut chars = s.chars();
        let first = chars.next()?;
        if chars.as_str().is_empty() {
            return Some(KeyCode::Char(first));
        }
        if (first == 'f' || (ignore_case && first == 'F'))
            && let Ok(n @ 1..=35) = chars.as_str().parse::<u8>()
        {
            return Some(KeyCode::F(n));
        }
        let matches = |name: &str| s == name || (ignore_case && s.eq_ignore_ascii_case(name));
        if matches("unknown") {
            return Some(KeyCode::Unknown);
        }
        NAMED_KEYS.iter().find(|(_, n)| matches(n)).map(|(k, _)| *k)
    }

    /// What a press of this key types, for a door whose host did not say:
    /// the character itself, a space for Space, nothing for any other
    /// named key or under Ctrl, Alt or Super — the rule the winit runner
    /// reads off the layout's own key.
    ///
    /// Asked of the key *as the layout named it*, never of the code
    /// [`KeyPress::from_layout`] resolved: on a Russian layout ⇧ on the
    /// key printed `;` binds as `:` and types `Ж`, and asking the stand-in
    /// typed the `:` into an editor.
    pub fn typed(self, mods: KeyMods) -> Option<String> {
        if mods.ctrl || mods.alt || mods.super_key {
            return None;
        }
        match self {
            KeyCode::Char(c) => Some(c.to_string()),
            KeyCode::Space => Some(" ".to_string()),
            _ => None,
        }
    }
}

/// Which half of a key's life an event reports. Both halves arrive as one
/// `key` field in the sink's message — the way a drag's three phases and a
/// hover's two do — so an app binds one handler and matches `phase`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyPhase {
    #[default]
    Down,
    Up,
}

impl KeyPhase {
    /// The payload spelling: `"down"` / `"up"`.
    pub fn name(self) -> &'static str {
        match self {
            KeyPhase::Down => "down",
            KeyPhase::Up => "up",
        }
    }
}

/// Where on the keyboard a key sits, for the keys that have twins: the
/// left or right Shift, Ctrl, Alt or Super, and the keypad's digits,
/// operators, Enter and (with Num Lock off) arrows beside the main
/// block's. Everything else is `Standard`. `code` stays what the key is
/// — the keypad's `1` is `Char('1')`, its Enter is `Enter` — so a keymap
/// that does not care reads nothing new, and one that does (a terminal
/// speaking kitty's keyboard protocol, a game) reads this.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KeyLocation {
    #[default]
    Standard,
    Left,
    Right,
    Numpad,
}

impl KeyLocation {
    /// The payload spelling: `"standard"`, `"left"`, `"right"`, `"numpad"`.
    pub fn name(self) -> &'static str {
        match self {
            KeyLocation::Standard => "standard",
            KeyLocation::Left => "left",
            KeyLocation::Right => "right",
            KeyLocation::Numpad => "numpad",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "standard" => KeyLocation::Standard,
            "left" => KeyLocation::Left,
            "right" => KeyLocation::Right,
            "numpad" => KeyLocation::Numpad,
            _ => return None,
        })
    }

    /// The C door's spelling, two bits above the modifiers in the same
    /// word (`KUI_KLOC_*`): 0 standard, 1 left, 2 right, 3 numpad, at
    /// [`KeyLocation::SHIFT`].
    pub const SHIFT: u32 = 8;
    pub const MASK: u32 = 3 << Self::SHIFT;

    pub fn bits(self) -> u32 {
        (match self {
            KeyLocation::Standard => 0,
            KeyLocation::Left => 1,
            KeyLocation::Right => 2,
            KeyLocation::Numpad => 3,
        }) << Self::SHIFT
    }

    pub fn from_bits(bits: u32) -> Self {
        match (bits & Self::MASK) >> Self::SHIFT {
            1 => KeyLocation::Left,
            2 => KeyLocation::Right,
            3 => KeyLocation::Numpad,
            _ => KeyLocation::Standard,
        }
    }
}

/// Which Option keys act as Alt on macOS — what a frame
/// declares with [`crate::Ui::option_as_alt`]. On a Mac, Option composes:
/// ⌥m types "µ", and ⌥u, ⌥e, ⌥i, ⌥n and ⌥\` are *dead keys* that start
/// an accent and wait for the next key, so the press never arrives as a
/// key at all and a keymap that binds `<A-u>` never hears it. An Option
/// key named here is Alt instead: it composes nothing, types nothing, and
/// every key under it arrives as a chord of the key the layout prints
/// unmodified — what a terminal's "Option as Meta" and an editor's Alt
/// bindings want. `None`, the default, is the Mac's own behaviour; one
/// side leaves the other composing, so a user keeps `ü` on the right
/// Option while the left one is Alt. Other platforms have no such
/// composition on Alt and read nothing here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OptionAsAlt {
    #[default]
    None,
    Left,
    Right,
    Both,
}

impl OptionAsAlt {
    /// Every value, in the order of the C door's numbers.
    pub const ALL: [OptionAsAlt; 4] = [
        OptionAsAlt::None,
        OptionAsAlt::Left,
        OptionAsAlt::Right,
        OptionAsAlt::Both,
    ];

    /// The prop's spelling: `"none"`, `"left"`, `"right"`, `"both"`.
    pub fn name(self) -> &'static str {
        match self {
            OptionAsAlt::None => "none",
            OptionAsAlt::Left => "left",
            OptionAsAlt::Right => "right",
            OptionAsAlt::Both => "both",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.name() == s)
    }

    /// The C door's number (`KUI_OPTION_AS_ALT_*`) and the binary IR's: 0
    /// none, 1 left, 2 right, 3 both.
    pub fn index(self) -> u32 {
        self as u32
    }

    /// The value at `index`; `None` past the four, so a door can refuse
    /// what it does not know rather than guess.
    pub fn from_index(index: u32) -> Option<Self> {
        Self::ALL.get(index as usize).copied()
    }

    /// Whether an Option key at `location` is Alt under this setting.
    pub fn covers(self, location: KeyLocation) -> bool {
        match self {
            OptionAsAlt::None => false,
            OptionAsAlt::Left => location == KeyLocation::Left,
            OptionAsAlt::Right => location == KeyLocation::Right,
            OptionAsAlt::Both => matches!(location, KeyLocation::Left | KeyLocation::Right),
        }
    }
}

/// What the lock keys hold at a press: Caps Lock and Num Lock on or off.
/// Not a modifier held — [`KeyMods`] is only what is down, which
/// accelerators and chords compare exactly — but state a press was made
/// under, which a terminal speaking kitty's keyboard protocol reports
/// and a keypad reading needs (its `1` is an End with Num Lock off).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyLocks {
    pub caps: bool,
    pub num: bool,
}

impl KeyLocks {
    /// The C door's spelling, beside the modifiers in the same word:
    /// `KUI_KLOCK_CAPS`, `KUI_KLOCK_NUM`.
    pub const CAPS: u32 = 1 << 4;
    pub const NUM: u32 = 1 << 5;

    pub fn bits(self) -> u32 {
        (if self.caps { Self::CAPS } else { 0 }) | (if self.num { Self::NUM } else { 0 })
    }

    pub fn from_bits(bits: u32) -> Self {
        KeyLocks {
            caps: bits & Self::CAPS != 0,
            num: bits & Self::NUM != 0,
        }
    }
}

/// Which alphabet the layout a press was typed on writes, as the platform
/// answers it: what decides whose ASCII a keymap matches.
///
/// A Latin layout's ASCII is the label on the key — AZERTY's `&` on the
/// key US-QWERTY prints 1, German's `-` on its `/` — and a keymap matches
/// it. A non-Latin layout's ASCII is incidental: macOS's Russian puts `]`
/// on the key US-QWERTY prints `` ` ``, `"` on ⇧2 and `:` on ⇧5, Windows'
/// Russian `.` on `/`, and the user reaching for `` ` `` there means the
/// key, as the letters beside it mean theirs. So on a non-Latin layout
/// every key reads as US-QWERTY prints it, punctuation and digits
/// included — macOS's own rule for a ⌘ shortcut, which it resolves
/// through the ASCII-capable layout whenever the current one is not.
///
/// `Latin` is also what a driver says when it cannot ask: each key is
/// then judged by itself, and only one the layout put no ASCII on falls
/// back (see [`KeyPress::from_layout`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LayoutScript {
    #[default]
    Latin,
    NonLatin,
}

impl LayoutScript {
    /// The C door's spelling, beside the modifiers and the locks in the
    /// same word: `KUI_KLAYOUT_NONLATIN`.
    pub const NON_LATIN: u32 = 1 << 6;

    pub fn from_bits(bits: u32) -> Self {
        if bits & Self::NON_LATIN != 0 {
            LayoutScript::NonLatin
        } else {
            LayoutScript::Latin
        }
    }

    /// The Node door's spelling: `"latin"`, `"nonLatin"`.
    pub fn from_name(s: &str) -> Option<Self> {
        match s {
            "latin" => Some(LayoutScript::Latin),
            "nonLatin" | "non_latin" => Some(LayoutScript::NonLatin),
            _ => None,
        }
    }
}

/// Physical modifier state. Unlike [`Mods`] — which abstracts platform
/// conventions for the input widget (`word`, `doc`) — nothing here is
/// normalized: an app binding `Ctrl-w` needs to know it was Control and not
/// Command.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyMods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Windows key / Command / Super.
    pub super_key: bool,
}

impl KeyMods {
    /// Bit 0 Shift, 1 Ctrl, 2 Alt, 3 Super — the order the fields are
    /// declared in, and the C header's `KUI_KMOD_*` (pinned there). What
    /// a wire that carries the state as one integer spells it as: the
    /// conformance corpus's `modifiers` step, the C input door.
    pub const SHIFT: u32 = 1 << 0;
    pub const CTRL: u32 = 1 << 1;
    pub const ALT: u32 = 1 << 2;
    pub const SUPER: u32 = 1 << 3;

    /// No modifier held: what the `with_*` steps start from —
    /// `KeyMods::NONE.with_shift().with_ctrl()`.
    pub const NONE: KeyMods = KeyMods {
        shift: false,
        ctrl: false,
        alt: false,
        super_key: false,
    };

    pub const fn with_shift(mut self) -> Self {
        self.shift = true;
        self
    }

    pub const fn with_ctrl(mut self) -> Self {
        self.ctrl = true;
        self
    }

    pub const fn with_alt(mut self) -> Self {
        self.alt = true;
        self
    }

    pub const fn with_super(mut self) -> Self {
        self.super_key = true;
        self
    }

    /// The platform primary shortcut modifier held: Command on macOS,
    /// Control elsewhere — the one [`Self::primary`] reads.
    pub const fn with_primary(self) -> Self {
        self.with_primary_on(crate::rules::Platform::current())
    }

    /// The primary shortcut modifier for an explicit host convention.
    pub const fn with_primary_on(self, platform: crate::rules::Platform) -> Self {
        if matches!(platform, crate::rules::Platform::MacOs) {
            self.with_super()
        } else {
            self.with_ctrl()
        }
    }

    pub fn from_bits(bits: u32) -> Self {
        Self {
            shift: bits & Self::SHIFT != 0,
            ctrl: bits & Self::CTRL != 0,
            alt: bits & Self::ALT != 0,
            super_key: bits & Self::SUPER != 0,
        }
    }

    pub fn bits(self) -> u32 {
        let bit = |on: bool, b: u32| if on { b } else { 0 };
        bit(self.shift, Self::SHIFT)
            | bit(self.ctrl, Self::CTRL)
            | bit(self.alt, Self::ALT)
            | bit(self.super_key, Self::SUPER)
    }

    pub fn any(self) -> bool {
        self.shift || self.ctrl || self.alt || self.super_key
    }

    /// Whether any modifier of `other` is held here.
    pub fn any_of(self, other: KeyMods) -> bool {
        self.bits() & other.bits() != 0
    }

    /// From the schema's spelling (the `scrollMods` row): names separated
    /// by spaces or commas — `"ctrl"`, `"ctrl super"`, `"shift, alt"`. A
    /// word that is none of the four is skipped, so a string of none of
    /// them names nothing.
    pub fn parse(names: &str) -> Self {
        names.split(|c: char| c == ',' || c.is_whitespace()).fold(
            Self::NONE,
            |m, name| match name {
                "shift" => m.with_shift(),
                "ctrl" => m.with_ctrl(),
                "alt" => m.with_alt(),
                "super" => m.with_super(),
                _ => m,
            },
        )
    }

    /// `{shift=, ctrl=, alt=, super=}`: the state as an event carries it
    /// under a field of its own (a `scroll` event's `mods`).
    pub fn to_fields(self) -> Value {
        Value::map([
            ("shift", Value::Bool(self.shift)),
            ("ctrl", Value::Bool(self.ctrl)),
            ("alt", Value::Bool(self.alt)),
            ("super", Value::Bool(self.super_key)),
        ])
    }

    /// The platform primary shortcut modifier: Command on macOS, Control
    /// elsewhere.
    pub fn primary(self) -> bool {
        self.primary_on(crate::rules::Platform::current())
    }

    /// [`Self::primary`] on `platform`: what a core told it runs on
    /// another platform than the build's reads a shortcut by (backlog
    /// F220).
    pub fn primary_on(self, platform: crate::rules::Platform) -> bool {
        if platform == crate::rules::Platform::MacOs {
            self.super_key
        } else {
            self.ctrl
        }
    }

    /// A modifier change's data, `{shift, ctrl, alt, super}`: the
    /// `modifiers` field of the root's `onModifiers` message (ADR 0048).
    pub fn to_value(self) -> Value {
        Value::map([
            ("shift", Value::Bool(self.shift)),
            ("ctrl", Value::Bool(self.ctrl)),
            ("alt", Value::Bool(self.alt)),
            ("super", Value::Bool(self.super_key)),
        ])
    }
}

/// What US-QWERTY prints on a key under Shift: the upper-case letter, the
/// symbol above a digit, the pair on a punctuation key. Anything else —
/// already shifted, or not a US key at all — is itself.
fn us_shifted(c: char) -> char {
    match c {
        'a'..='z' => c.to_ascii_uppercase(),
        '1' => '!',
        '2' => '@',
        '3' => '#',
        '4' => '$',
        '5' => '%',
        '6' => '^',
        '7' => '&',
        '8' => '*',
        '9' => '(',
        '0' => ')',
        '`' => '~',
        '-' => '_',
        '=' => '+',
        '[' => '{',
        ']' => '}',
        '\\' => '|',
        ';' => ':',
        '\'' => '"',
        ',' => '<',
        '.' => '>',
        '/' => '?',
        other => other,
    }
}

/// One key press, delivered to whatever holds key focus. Carries both the
/// binding view (`code` + `mods`) and the typing view (`text`), so an app can
/// serve a modal keymap and an insert mode from the same event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyPress {
    pub code: KeyCode,
    /// Where the key *is*, independent of the layout: the US-QWERTY key at
    /// that position, in the same vocabulary as `code`. The key left of B
    /// is `Char('v')` on every layout on earth, so a chord map written
    /// against this one binds a shape rather than a character — what a
    /// game's WASD wants, and what a keymap wants when it would rather be
    /// wrong about the label than wrong about the finger.
    ///
    /// `code` is usually the better default; see its note. `Unknown` when
    /// the platform reports a position this vocabulary cannot name.
    pub physical: KeyCode,
    pub mods: KeyMods,
    /// What this press would insert, if anything — already resolved through
    /// the keyboard layout. `None` for pure navigation and chords, but for
    /// a Mac's Option while it composes: ⌥- is the chord on `-` and types
    /// `–`, as it does in an editor (backlog F195). An Option the window
    /// made Alt ([`OptionAsAlt`]) types nothing.
    pub text: Option<String>,
    /// Set when the press came from OS key repeat.
    pub repeat: bool,
    /// Which of a key's twins this is: the left or right modifier, the
    /// keypad's digit or the main block's (see [`KeyLocation`]).
    pub location: KeyLocation,
    /// Caps Lock and Num Lock as the press left them: a lock key's own
    /// press reports the state it turned the lock to, on every platform.
    pub locks: KeyLocks,
}

impl KeyPress {
    /// A press whose position is its own code — what a layout that agrees
    /// with US-QWERTY produces, and the sane reading of an injected press:
    /// naming a key is saying which key was pressed. The one fold: an
    /// ASCII letter's position is its lower-case letter, since a window
    /// reports `physical` from a table that never sees Shift (`Z` beside
    /// `code: "Z"` for ⇧Z would be a pair no window ever sends). A `physical`
    /// a caller spells is delivered as spelled — this
    /// is only the default, which was already a guess.
    pub fn new(code: KeyCode, mods: KeyMods) -> Self {
        let physical = match code {
            KeyCode::Char(c) if c.is_ascii_uppercase() => KeyCode::Char(c.to_ascii_lowercase()),
            other => other,
        };
        Self {
            code,
            physical,
            mods,
            text: None,
            repeat: false,
            location: KeyLocation::Standard,
            locks: KeyLocks::default(),
        }
    }

    /// Says which of a key's twins this is (`Numpad` for the keypad's,
    /// `Left` / `Right` for a modifier's).
    pub fn with_location(mut self, location: KeyLocation) -> Self {
        self.location = location;
        self
    }

    /// Says what the lock keys held at the press.
    pub fn with_locks(mut self, locks: KeyLocks) -> Self {
        self.locks = locks;
        self
    }

    /// Says which physical key produced this press, when the layout put a
    /// different code on it (`⌥v` on Dvorak: code `v`, physical `.`).
    pub fn with_physical(mut self, physical: KeyCode) -> Self {
        self.physical = physical;
        self
    }

    /// The press a driver builds from the two things the OS tells it: what
    /// the active layout put on the key, and which key it was. Every driver
    /// resolves `code` the same way because they all come through here.
    ///
    /// The layout wins while it speaks ASCII, so a chord lands on the key
    /// the user can *see* — Dvorak's `⌥v` on the key printed V, AZERTY's
    /// `⌘a` on the one printed A, QWERTZ's `⌘z` on the one printed Z. A
    /// layout that produces anything else (Cyrillic, Greek, Hebrew, Arabic)
    /// would make every Latin keymap in every app match nothing at all, so
    /// the US-QWERTY letter at that position stands in; this is the rule
    /// browsers use to keep `⌘C` copying on a Russian layout. A layout key
    /// this vocabulary cannot name falls back the same way.
    ///
    /// The stand-in is what US-QWERTY would have produced for the *same
    /// press*, Shift included: a window reports `physical` from a table
    /// that never sees Shift, so ⇧ on the key printed J is
    /// `J`, not `j`, and ⇧ on the key printed `;` is `:` — the key a vim
    /// hand on a Russian layout reaches for, and gets `;` from otherwise.
    ///
    /// Except under Alt, where the stand-in is the unshifted position.
    /// What a layout puts on an ⌥ key is a composed character (macOS US
    /// ⌥⇧J is `Ô`), so a driver resolving a chord reads the key with
    /// every modifier stripped — the winit runner's `j` for ⌥⇧J, on a
    /// US layout and a Russian one alike — and a host that passes the
    /// composed character lands here instead. Folding Shift here too is
    /// what makes the two agree; `mods` still says Shift was held.
    ///
    /// Caps Lock is not read here: it is [`KeyPress::locks`], set after,
    /// so the stand-in follows Shift alone and a Caps-Locked non-Latin
    /// key stands in as the lower-case letter, where US-QWERTY would
    /// print the upper-case one.
    ///
    /// `physical` is reported either way, for a keymap that would rather
    /// bind the finger than the label.
    ///
    /// This judges each key by itself, which is all a driver that cannot
    /// ask about the layout can do; one that can says so through
    /// [`KeyPress::from_layout_in`].
    pub fn from_layout(layout: KeyCode, physical: KeyCode, mods: KeyMods) -> Self {
        Self::from_layout_in(layout, physical, mods, LayoutScript::Latin)
    }

    /// [`KeyPress::from_layout`] on a layout whose alphabet the driver
    /// knows. On a [`LayoutScript::NonLatin`] one the US-QWERTY key stands
    /// in for every character the layout put where US-QWERTY has another,
    /// ASCII or not, so macOS Russian's `]` on the key printed `` ` `` is
    /// `` ` ``, its `"` on ⇧2 is `@`, and Windows Russian's `.` on the key
    /// printed `/` is `/`. A key that already is its
    /// position's character — a digit, the keypad's — keeps it, and a key
    /// at a position this vocabulary cannot name (ISO's extra key) keeps
    /// the layout's, there being nothing to stand in.
    pub fn from_layout_in(
        layout: KeyCode,
        physical: KeyCode,
        mods: KeyMods,
        script: LayoutScript,
    ) -> Self {
        let stand_in = || match (mods.shift && !mods.alt, physical) {
            (true, KeyCode::Char(c)) => KeyCode::Char(us_shifted(c)),
            _ => physical,
        };
        let code = match layout {
            KeyCode::Char(c) if !c.is_ascii() => stand_in(),
            KeyCode::Unknown => stand_in(),
            KeyCode::Char(c)
                if script == LayoutScript::NonLatin
                    && matches!(physical, KeyCode::Char(p) if p != c) =>
            {
                stand_in()
            }
            named_or_ascii => named_or_ascii,
        };
        Self {
            code,
            physical,
            mods,
            text: None,
            repeat: false,
            location: KeyLocation::Standard,
            locks: KeyLocks::default(),
        }
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// Whether `other` is a press or release of the same key as this one
    /// — how a release is matched to the press it lets go of, and a repeat
    /// to the press it repeats. By position when the platform reported
    /// one, because `code` moves under a held key: hold `w`, press Shift,
    /// and the OS repeat arrives as `W`, which by `code` would be a second
    /// key held, with the first stuck down until focus moved. A
    /// press whose position the vocabulary could not name is matched on
    /// `code`, which is all it has. And by [`KeyPress::location`] too:
    /// the keypad's `1` and the main block's share a position's name,
    /// as the two Shifts do, and are two keys.
    pub fn same_key(&self, other: &KeyPress) -> bool {
        self.location == other.location
            && if self.physical != KeyCode::Unknown && other.physical != KeyCode::Unknown {
                self.physical == other.physical
            } else {
                self.code == other.code
            }
    }

    /// The **second** event a real key press produces, after its
    /// [`InputEvent::KeyDown`] — the other half of what a window does with
    /// one key going down, and the one table that says which key is which.
    ///
    /// A press is two channels, and every driver drives both, in this
    /// order. `KeyDown` goes to whatever holds key focus, so an app that
    /// owns its keyboard hears the raw key; this is what the *core* is
    /// asked to do with the same key — Escape dismisses a modal, Tab walks
    /// the focus ring, the arrows nudge a focused slider, Space presses a
    /// focused control, a printable character reaches the focused editor.
    /// A test that sent only `KeyDown` got the first channel and none of
    /// the second, which is why `key_down("escape")` left a modal open;
    /// [`crate::Core::press`] is the pair.
    ///
    /// `None` for a key this vocabulary does not name — a function key,
    /// Insert — and for every chord, which carries no `text` because it
    /// inserts nothing. The press still stands on the sink channel.
    pub fn edit_event(&self) -> Option<InputEvent> {
        self.edit_event_on(crate::rules::Platform::current())
    }

    /// [`Self::edit_event`] with `doc` read as `platform`'s primary
    /// modifier (backlog F220): what the core makes of a key, by the
    /// platform it says it runs on.
    pub fn edit_event_on(&self, platform: crate::rules::Platform) -> Option<InputEvent> {
        let key = match self.code {
            KeyCode::Left => EditKey::Left,
            KeyCode::Right => EditKey::Right,
            KeyCode::Up => EditKey::Up,
            KeyCode::Down => EditKey::Down,
            KeyCode::Home => EditKey::Home,
            KeyCode::End => EditKey::End,
            KeyCode::PageUp => EditKey::PageUp,
            KeyCode::PageDown => EditKey::PageDown,
            KeyCode::Backspace => EditKey::Backspace,
            KeyCode::Delete => EditKey::Delete,
            KeyCode::Enter => EditKey::Enter,
            KeyCode::Tab => EditKey::Tab,
            KeyCode::Escape => EditKey::Escape,
            // Space is the text channel rather than an `EditKey`: it
            // inserts into a focused editor and presses a focused control
            // (`docs/adr/0002`). Under Shift it is still a space; under
            // any other modifier it is a chord like every other chord —
            // an IME toggle, an Emacs mark — and inserts nothing (AR10;
            // before that it said " " whatever was held, so Ctrl+Space
            // typed a space into an editor and clicked a control). What it
            // inserts is its `text` when it has some: after a dead key it
            // is the accent, `^ space` typing `^` (backlog RG127).
            KeyCode::Space => {
                let m = self.mods;
                let text = self
                    .text
                    .as_deref()
                    .filter(|t| t.chars().any(|c| !c.is_control()))
                    .unwrap_or(" ");
                return (!m.ctrl && !m.alt && !m.super_key)
                    .then(|| InputEvent::Text(text.to_string()));
            }
            // Anything else inserts whatever it inserts. A driver leaves
            // `text` unset for a chord, so this is where one stops.
            _ => {
                let text = self.text.as_deref()?;
                return text
                    .chars()
                    .any(|c| !c.is_control())
                    .then(|| InputEvent::Text(text.to_string()));
            }
        };
        // `word` is Alt and `doc` the platform primary, which is what the
        // editing vocabulary normalizes (see [`Mods`]); `ctrl` is Control
        // as pressed (backlog C94), which on macOS is not the primary —
        // Ctrl+Tab, the way out of an editor whose plain Tab types
        // (`EditOptions::tab_moves_focus`), reads it there, ⌘Tab being
        // the system's.
        Some(InputEvent::Key(
            key,
            Mods {
                shift: self.mods.shift,
                word: self.mods.alt,
                doc: self.mods.primary_on(platform),
                ctrl: self.mods.ctrl,
            },
        ))
    }

    /// Strips a press down to what a release reports: nothing is inserted
    /// on the way up, and a release never comes from key repeat.
    pub fn released(mut self) -> Self {
        self.text = None;
        self.repeat = false;
        self
    }

    /// The `key` event's data, as it crosses into C, Lua and Node:
    /// `{phase="down"|"up", code="w", physical="w", shift=, ctrl=, alt=,
    /// super=, text=, repeat=, location="standard", caps_lock=,
    /// num_lock=}`.
    pub fn to_value(&self, phase: KeyPhase) -> Value {
        Value::map([
            ("phase", Value::str(phase.name())),
            ("code", Value::Str(self.code.name())),
            ("physical", Value::Str(self.physical.name())),
            ("shift", Value::Bool(self.mods.shift)),
            ("ctrl", Value::Bool(self.mods.ctrl)),
            ("alt", Value::Bool(self.mods.alt)),
            ("super", Value::Bool(self.mods.super_key)),
            (
                "text",
                match &self.text {
                    Some(t) => Value::Str(t.clone()),
                    None => Value::Null,
                },
            ),
            ("repeat", Value::Bool(self.repeat)),
            ("location", Value::str(self.location.name())),
            ("caps_lock", Value::Bool(self.locks.caps)),
            ("num_lock", Value::Bool(self.locks.num)),
        ])
    }
}

/// Which event happened: what an event's envelope says beside its payload
/// (ADR 0047, decision 14). The payload no longer says it, since a node
/// event's payload is the app's own message — a plain click and a submit
/// can both arrive as the bare message — so this is where a decode, the
/// devtools and the corpus read it.
///
/// The wire name ([`EventKind::name`]) is also the field a node event's
/// data rides under in the message (decision 2): a drag's is `drag`. The
/// `schema::EVENTS` table has a row for every kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EventKind {
    Click,
    Drag,
    Key,
    Text,
    Preedit,
    Select,
    SelectionRange,
    ContextMenu,
    Menu,
    ForceClick,
    Button,
    Scroll,
    Focus,
    Hover,
    Drop,
    Files,
    Open,
    Layout,
    Resize,
    Window,
    System,
    Fonts,
    Modifiers,
    Change,
    Submit,
    Cancel,
    Boundary,
    Sound,
    /// A capture or a recording the app asked for was written, or could
    /// not be (ADR 0055).
    Capture,
    Dismiss,
    /// A component's event (ADR 0060): the message its host passed for
    /// the event prop, with what the extension sent under the prop's
    /// field (`onSelect`'s data under `select`).
    Component,
    /// The data rows in a node's view changed (ADR 0065).
    Range,
    /// A node's matched own-size and window entries changed, or a lazy
    /// branch's decision did (ADR 0069).
    Query,
    /// A type-ahead search a composite's built rows did not answer, asked
    /// of the app (ADR 0070).
    Typeahead,
    /// A key a composite's focused item did not claim, heard by the
    /// composite with the item named (backlog C120).
    ItemKey,
    /// A one-shot message scheduled by the host or a component instance.
    Timer,
}

impl EventKind {
    /// Every kind, in `schema::EVENTS` order.
    pub const ALL: &[EventKind] = &[
        EventKind::Click,
        EventKind::Drag,
        EventKind::Key,
        EventKind::Text,
        EventKind::Preedit,
        EventKind::Select,
        EventKind::SelectionRange,
        EventKind::ContextMenu,
        EventKind::Menu,
        EventKind::ForceClick,
        EventKind::Button,
        EventKind::Scroll,
        EventKind::Focus,
        EventKind::Hover,
        EventKind::Drop,
        EventKind::Files,
        EventKind::Open,
        EventKind::Layout,
        EventKind::Resize,
        EventKind::Window,
        EventKind::System,
        EventKind::Fonts,
        EventKind::Modifiers,
        EventKind::Change,
        EventKind::Submit,
        EventKind::Cancel,
        EventKind::Boundary,
        EventKind::Sound,
        EventKind::Capture,
        EventKind::Dismiss,
        EventKind::Component,
        EventKind::Range,
        EventKind::Query,
        EventKind::Typeahead,
        EventKind::ItemKey,
        EventKind::Timer,
    ];

    /// The wire name: what `ev.event` reads in every binding, a root
    /// event's `kind`, and the field a node event's data rides under.
    pub fn name(self) -> &'static str {
        match self {
            EventKind::Click => "click",
            EventKind::Drag => "drag",
            EventKind::Key => "key",
            EventKind::Text => "text",
            EventKind::Preedit => "preedit",
            EventKind::Select => "select",
            EventKind::SelectionRange => "selectionrange",
            EventKind::ContextMenu => "contextmenu",
            EventKind::Menu => "menu",
            EventKind::ForceClick => "forceclick",
            EventKind::Button => "button",
            EventKind::Scroll => "scroll",
            EventKind::Focus => "focus",
            EventKind::Hover => "hover",
            EventKind::Drop => "drop",
            EventKind::Files => "files",
            EventKind::Open => "open",
            EventKind::Layout => "layout",
            EventKind::Resize => "resize",
            EventKind::Window => "window",
            EventKind::System => "system",
            EventKind::Fonts => "fonts",
            EventKind::Modifiers => "modifiers",
            EventKind::Change => "change",
            EventKind::Submit => "submit",
            EventKind::Cancel => "cancel",
            EventKind::Boundary => "boundary",
            EventKind::Sound => "sound",
            EventKind::Capture => "capture",
            EventKind::Dismiss => "dismiss",
            EventKind::Component => "component",
            EventKind::Range => "range",
            EventKind::Query => "query",
            EventKind::Typeahead => "typeahead",
            EventKind::ItemKey => "itemkey",
            EventKind::Timer => "timer",
        }
    }

    /// The kind a wire name names, `None` for one that names none.
    pub fn from_name(name: &str) -> Option<EventKind> {
        EventKind::ALL.iter().copied().find(|k| k.name() == name)
    }
}

/// An event produced by the UI, ready for routing.
#[derive(Clone, Debug, PartialEq)]
pub struct UiEvent {
    pub origin: OriginId,
    /// Which window the event came from — a *new* field and not a second
    /// reading of `origin`, which says which frontend drew the node and
    /// answers `HOST` for a window an extension also draws into.
    ///
    /// Most producers cannot fill it in: a hit test and the edit buffer
    /// know nothing about windows. They leave it [`WindowId::MAIN`] and the
    /// core stamps its own `env.window.id` over it as the event leaves
    /// (`Core::handle_input`, `Core::take_pending_events`) — one core is
    /// one window, so that is the whole answer. The audio store is the
    /// exception: its mounts are per window, so a `sound` event carries
    /// the window that declared the node and the stamp leaves it alone. A
    /// driver that builds an event itself stamps it itself.
    pub window: WindowId,
    pub key: Key,
    /// Which event it was. The payload does not say: see [`EventKind`].
    pub event: EventKind,
    /// What the event carries: the message that declared it — a node's
    /// handler row, a window's `windowEvents` key or `windows` entry, a
    /// playback's tag, a file dialog's — with the event's data in one
    /// field named for the event ([`UiEvent::declared`]).
    pub payload: Value,
    /// The component instance whose fill drew the node — its key, the one
    /// its placement got (`key_of` of a `key` prop answers it) — or `None`
    /// for a node the host drew itself. What `origin` cannot say: one
    /// extension is placed many times (a Lua host with a panel per pane),
    /// and an event routed by pane needs the instance, not the extension.
    /// Stamped by the core on the way out like `window`, from the fill
    /// ranges the last frame recorded (`Tree::fills`); a producer leaves it
    /// `None`.
    pub instance: Option<Key>,
    /// The namespace of the extension that raised a component's event
    /// (ADR 0067), or `None` for any other event. Every contributor to a
    /// slot raises the host's one message, so this is what tells them
    /// apart; stamped by `Extensions::route`.
    pub from: Option<String>,
    /// The message already had a field named for the event, and the
    /// event's data replaced it: what the core raises
    /// `message-field-taken` for on the way out (ADR 0047, decision 4).
    pub(crate) taken: bool,
    /// The payload's field named for the event is the core's: it wrote
    /// the event's data there. An event with no data (a plain click, a
    /// submit, `fonts`) leaves the message as declared, and a field the
    /// app's own message has under the event's name is the app's, which
    /// [`UiEvent::data`] does not read as the event's (the alpha.60 pre-tag
    /// pass, backlog RG157).
    pub(crate) data: bool,
    /// The field the data is under when it is not the event kind's name: a
    /// component's event carries it under its prop's (`select` for
    /// `onSelect`, ADR 0060), which [`UiEvent::data`] reads.
    pub(crate) field: Option<Box<str>>,
    /// A fact about the window ([`UiEvent::fact`]) whose message is not
    /// known where it was noticed: a resize, a modifier change, the OS's
    /// documents. Its payload is the bare data until the core resolves it
    /// against the root's `windowEvents` on the way out
    /// (`Core::resolve_window_facts`), and none leaves the core unresolved
    /// (ADR 0048).
    pub(crate) fact: bool,
    // A child may emit through a handler that has changed since this input.
    pub(crate) input_frame: u64,
    /// Build that first queued this report, including host controls.
    pub(crate) queued_frame: u64,
    pub(crate) input_scope: Option<std::sync::Arc<InputScope>>,
    pub(crate) delivery: Option<crate::runtime::Delivery>,
    pub(crate) key_repeat: bool,
}

impl UiEvent {
    pub(crate) fn deliverable(&self) -> bool {
        self.delivery
            .as_ref()
            .is_none_or(crate::runtime::Delivery::live)
    }

    /// Whether this event came from an OS key repeat, including a click
    /// or submit translated from a held key and forwarded by a child.
    /// A new question's on-mount response is local to that question.
    /// Its outer recipients still see the initiating repeat.
    pub fn is_key_repeat(&self) -> bool {
        self.key_repeat && self.placement_scope().is_none()
    }

    /// Frame where the input began, including a key or pointer press behind a release.
    /// Child emits and requests scheduled on the resulting draw carry
    /// the same frame. A component timer without input uses its build
    /// frame. Events with no associated input or build have no stamp.
    pub fn input_frame(&self) -> Option<u64> {
        (self.input_frame != 0).then_some(self.input_frame)
    }

    /// The start of the input as seen by its receiving placement.
    /// A child mounted for a new question may answer that question
    /// locally. A result forwarded out still carries the original press.
    pub fn placement_input_frame(&self) -> Option<u64> {
        self.placement_scope()
            .map(|s| s.frame)
            .or_else(|| self.input_frame())
    }

    fn placement_scope(&self) -> Option<&InputScope> {
        let mut scope = self.input_scope.as_deref();
        while let Some(current) = scope {
            if Some(current.owner) == self.instance {
                return Some(current);
            }
            scope = current.outer.as_deref();
        }
        None
    }

    /// Keep the input that advanced a component, without retaining its
    /// event payload. Pass it to [`crate::Core::set_fill_input`] on redraw.
    pub fn deferred_input(&self) -> DeferredInput {
        let mut input = DeferredInput::default();
        input.include(self);
        input
    }

    pub(crate) fn outer_input_scope(&self) -> Option<std::sync::Arc<InputScope>> {
        let scope = self.input_scope.as_ref()?;
        if Some(scope.owner) == self.instance {
            scope.outer.clone()
        } else {
            self.input_scope.clone()
        }
    }

    /// An event as it arrives at the app: the message that declared it —
    /// a node's handler row, a playback's tag, a file dialog's — with the
    /// event's `data` written into it under the event's name (ADR 0047).
    /// The payload is always a map. A map message keeps its own fields
    /// beside the one written; a `Null` or absent message is a map of that
    /// field alone, `{}` for an event with no data; any other message is
    /// kept under `tag` (decision 3). A `Null` `data` writes nothing, so a
    /// plain click on a map message arrives exactly as declared. A field
    /// the message already has is the core's: the event's data replaces
    /// it.
    ///
    /// The window is left [`WindowId::MAIN`] and the instance `None` for
    /// the core to stamp on the way out (see [`UiEvent::window`],
    /// [`UiEvent::instance`]).
    pub fn declared(
        event: EventKind,
        origin: OriginId,
        key: Key,
        message: Option<&Value>,
        data: Value,
    ) -> Self {
        let mut taken = false;
        let has_data = data != Value::Null;
        let mut entries = match message {
            Some(Value::Map(own)) => own.clone(),
            None | Some(Value::Null) => Vec::new(),
            Some(other) => vec![("tag".to_string(), other.clone())],
        };
        if has_data {
            let field = event.name();
            match entries.iter_mut().find(|(k, _)| k == field) {
                Some(slot) => {
                    slot.1 = data;
                    taken = true;
                }
                None => entries.push((field.to_string(), data)),
            }
        }
        let payload = Value::Map(entries);
        Self {
            origin,
            window: WindowId::MAIN,
            key,
            event,
            payload,
            instance: None,
            from: None,
            taken,
            data: has_data,
            field: None,
            fact: false,
            input_frame: 0,
            queued_frame: 0,
            input_scope: None,
            delivery: None,
            key_repeat: false,
        }
    }

    /// A component instance's event (ADR 0060): the host's `message` for
    /// the event prop, as a node's declared event carries one (a map as it
    /// is, anything else under `tag`), with `data` under `field` — the
    /// prop's name less its `on` (`select` for `onSelect`) — unless it is
    /// null. Addressed to `origin`, the placer, about the instance `key`.
    pub fn component(
        origin: OriginId,
        key: Key,
        message: &Value,
        field: &str,
        data: Value,
    ) -> Self {
        let mut entries = match message {
            Value::Map(own) => own.clone(),
            Value::Null => Vec::new(),
            other => vec![("tag".to_string(), other.clone())],
        };
        let has_data = data != Value::Null;
        let mut taken = false;
        if has_data {
            match entries.iter_mut().find(|(k, _)| k == field) {
                Some(slot) => {
                    slot.1 = data;
                    taken = true;
                }
                None => entries.push((field.to_string(), data)),
            }
        }
        Self {
            origin,
            window: WindowId::MAIN,
            key,
            event: EventKind::Component,
            payload: Value::Map(entries),
            instance: None,
            from: None,
            taken,
            data: has_data,
            field: Some(field.into()),
            fact: false,
            input_frame: 0,
            queued_frame: 0,
            input_scope: None,
            delivery: None,
            key_repeat: false,
        }
    }

    /// A fact about the window, noticed where the message it arrives as
    /// is not known — the input router's modifier change, the frame's
    /// resize. The core reads its message from the root's `windowEvents`
    /// on the way out, and drops it when the root declared none (ADR 0048).
    pub(crate) fn fact(event: EventKind, data: Value) -> Self {
        Self {
            origin: OriginId::HOST,
            window: WindowId::MAIN,
            key: Key::ROOT,
            event,
            payload: data,
            instance: None,
            from: None,
            taken: false,
            data: false,
            field: None,
            fact: true,
            input_frame: 0,
            queued_frame: 0,
            input_scope: None,
            delivery: None,
            key_repeat: false,
        }
    }

    /// The event's own data: its field in the message, and `None` for an
    /// event that carries none (a plain click, a submit) — even when the
    /// app's message has a field of that name, which is the app's.
    pub fn data(&self) -> Option<&Value> {
        if !self.data {
            return None;
        }
        self.payload
            .get(self.field.as_deref().unwrap_or(self.event.name()))
    }

    /// The event's data map, for a producer adding a field after the
    /// event is built: a hover's `by`, a scroll's `mods`, a click's
    /// pointer fields. `None` when the event carries no data map.
    pub(crate) fn data_fields_mut(&mut self) -> Option<&mut Vec<(String, Value)>> {
        if !self.data {
            return None;
        }
        let field = self.field.as_deref().unwrap_or(self.event.name());
        let Value::Map(entries) = &mut self.payload else {
            return None;
        };
        match entries.iter_mut().find(|(k, _)| k == field) {
            Some((_, Value::Map(data))) => Some(data),
            _ => None,
        }
    }

    /// [`Self::data_fields_mut`], making the field when the event carries
    /// none yet — what a click on a grid or a line row is given its
    /// `click: {cell, line, …}` by. A bare non-map message is kept under
    /// `tag` beside the new field, as [`Self::declared`] keeps one.
    pub(crate) fn data_fields_or_new(&mut self) -> &mut Vec<(String, Value)> {
        let field = self.event.name();
        let core_data = std::mem::replace(&mut self.data, true);
        if !matches!(self.payload, Value::Map(_)) {
            let own = std::mem::take(&mut self.payload);
            self.payload = Value::Map(match own {
                Value::Null => Vec::new(),
                other => vec![("tag".to_string(), other)],
            });
        }
        let Value::Map(entries) = &mut self.payload else {
            unreachable!("made a map above")
        };
        let at = match entries.iter().position(|(k, _)| k == field) {
            // The core's own data map: added to.
            Some(at) if core_data && matches!(entries[at].1, Value::Map(_)) => at,
            // The app's field of the event's name: the event's data takes
            // it, as `declared` takes one, and says so.
            Some(at) => {
                if !core_data {
                    self.taken = true;
                }
                entries[at].1 = Value::Map(Vec::new());
                at
            }
            None => {
                entries.push((field.to_string(), Value::Map(Vec::new())));
                entries.len() - 1
            }
        };
        match &mut entries[at].1 {
            Value::Map(data) => data,
            _ => unreachable!("made a map above"),
        }
    }

    /// Whether this is the event `kind`.
    #[inline]
    pub fn is(&self, kind: EventKind) -> bool {
        self.event == kind
    }
}

/// The node whose `on_context_menu` a secondary press on a region opens:
/// the region's own node or an ancestor's (see `HitRegion::context_menu`).
#[derive(Clone, Debug, PartialEq)]
pub struct MenuOwner {
    pub key: Key,
    pub origin: OriginId,
    pub tag: Value,
}

/// The zone files dragged over a region land on: the region's own node
/// or an ancestor's (see `HitRegion::drop`). The
/// same three fields as [`MenuOwner`], resolved by the same walk.
pub type DropOwner = MenuOwner;

/// The node a non-primary button's press went to and whose capture it is
/// until the release: the nearest node at or above the
/// region pressed whose `on_button` claims that button. The same three
/// fields as [`MenuOwner`], resolved by the core at the press rather than
/// carried on every region — a middle press is one event in a session,
/// and a tag on `HitRegion` would be a clone on every region of every
/// frame.
pub type ButtonOwner = MenuOwner;

/// The node above the region pressed whose `on_drag` a primary press
/// starts, when the region itself does nothing with a press (backlog
/// F176): a thumb that only lights up under the pointer is its track's.
/// Resolved by the core at the press, as [`ButtonOwner`] is, and lent to
/// the one `MouseDown` it routes next.
#[derive(Clone, Debug)]
pub(crate) struct DragOwner {
    pub key: Key,
    pub origin: OriginId,
    pub tag: Value,
    /// The owner's parent rect, not the region's: a drag's fractions are
    /// of the container the dragged node sits in.
    pub parent_rect: Rect,
}

/// The shape inside a region's rect that a point has to be in to hit it.
/// The rect is always tested
/// first, so a shape is evaluated only for the few regions under the
/// pointer. Inline on the region rather than behind an index: the twenty
/// bytes measured nothing on a 10k-region frame, so the simpler shape won.
/// Points for a stroke or a fill live
/// in the interaction's own list, relative to the region's top-left in
/// logical px, copied at emission because the frame's stores do not
/// outlive the frame and a press does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HitShape {
    /// The whole rect — every box, and what every region was before.
    Rect,
    /// A box with rounded corners: a point in a corner's square but past
    /// its arc misses. Radii clockwise from the top-left, logical px,
    /// as the node's `radius` row.
    Rounded([f32; 4]),
    /// A round-capped stroke through `len` points from `first`, `width`
    /// wide: a point within half the width of any piece hits. A hairline
    /// is hard to hit, so the grab is at least [`MIN_STROKE_GRAB`] wide.
    Segments { first: u32, len: u32, width: f32 },
    /// A filled outline through `len` points from `first`: a point inside
    /// by the even-odd rule hits — the same rule the stock polygon paints
    /// by, so the hit is the fill exactly, a self-intersecting outline's
    /// unfilled overlaps included.
    Polygon { first: u32, len: u32 },
    /// A `path`'s flattened outline: `len` points from `first`, closed
    /// contours each followed by `crate::path::CONTOUR_BREAK`, hit by the
    /// fill rule it paints with (`crate::path::in_path`) — and, where a
    /// stroke is painted over the fill, by the stroke too: `stroke` is
    /// its width, 0 for none, and a point within half of it of any piece
    /// hits, so the half of a thick stroke outside the fill is not dead.
    Path {
        first: u32,
        len: u32,
        rule: crate::path::FillRule,
        stroke: f32,
    },
}

/// The narrowest a stroke's hit target gets, logical px, whatever its
/// drawn width: a 1 px connector is a 4 px target, the way a 1 px splitter
/// handle is wider than its line everywhere.
pub const MIN_STROKE_GRAB: f32 = 4.0;

/// The turn a region is drawn through (ADR 0043): the clip entry's
/// transform, and the clip from inside the turned subtree, in the
/// region's own space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitTurn {
    /// Logical px: the region's space to the viewport's.
    pub transform: crate::geom::Transform,
    /// The inner clip, in the region's space; `NO_CLIP` for none.
    pub inner: Rect,
}

impl HitTurn {
    /// The turn a clip entry carries, when it carries one.
    pub fn of(clip: &crate::display::Clip) -> Option<Self> {
        clip.turned().then_some(HitTurn {
            transform: clip.transform,
            inner: clip.inner,
        })
    }
}

/// A box that blocks a host's world without being a hit region (backlog
/// F233): one that paints — a background, a border, an image — or
/// declares `host_hit: block`. kui's own input never reads these; they
/// answer `Core::hit` and `Core::pointer_wants`.
#[derive(Clone, Debug)]
pub struct Blocker {
    pub key: Key,
    /// How many of the frame's hit regions were painted before it: a
    /// region at that index or later is over it.
    pub above: u32,
    /// Logical px, in the node's own space, as a region's `rect`.
    pub rect: Rect,
    /// Ancestor clip in viewport coordinates.
    pub clip: Rect,
    /// The turn it is drawn through, as a region's.
    pub turn: Option<Box<HitTurn>>,
    /// Its corner radii, logical px; square for none.
    pub radius: [f32; 4],
}

impl Blocker {
    /// Whether `p` (viewport px) is in the box: in its clip, then through
    /// its turn into its own space, in its rect and its rounded corners.
    fn contains(&self, p: Vec2) -> bool {
        if !self.clip.contains(p) {
            return false;
        }
        let p = match &self.turn {
            None => p,
            Some(turn) => {
                let q = turn.transform.unapply(p);
                if !turn.inner.contains(q) {
                    return false;
                }
                q
            }
        };
        if !self.rect.contains(p) {
            return false;
        }
        self.radius == crate::display::SQUARE
            || in_rounded_rect(
                Vec2::new(p.x - self.rect.x, p.y - self.rect.y),
                self.rect.w,
                self.rect.h,
                self.radius,
            )
    }
}

#[derive(Clone, Debug)]
pub struct HitRegion {
    pub key: Key,
    pub origin: OriginId,
    /// Logical coordinates, in the node's own space (ADR 0043: the space
    /// its clip entry's transform maps from; the viewport's when nothing
    /// above it turns).
    pub rect: Rect,
    /// Ancestor clip in viewport coordinates; a point must be inside both
    /// to hit.
    pub clip: Rect,
    /// The turn the node is drawn through, when one is (ADR 0043): the
    /// pointer is pulled back through it before `rect`, `shape` and the
    /// inner clip are tested, so a tilted card is hit on its tilted edge.
    /// `None` for the region every frame had before. Boxed: a region is
    /// written per hit node per frame, and the 36 bytes inline cost a frame
    /// of a thousand buttons 1% when nothing turned.
    pub turn: Option<Box<HitTurn>>,
    /// The shape inside `rect` a point must also be in, when there is one.
    pub shape: HitShape,
    /// Click payload; None for hover-only regions (hoverable, edits) — a
    /// click on those emits no `UiEvent`.
    pub payload: Option<Value>,
    /// Drag message when the node declared `on_drag`: pressing it starts a
    /// pointer-captured drag, and cursor motion until release emits it on
    /// this node with `drag: {phase, x, y, dx, dy, parent}` in it.
    pub drag: Option<Value>,
    /// The node's parent rect (logical) — carried into drag payloads so
    /// handlers can turn absolute positions into fractions of the container
    /// (a splitter's ratio) without any geometry query API.
    pub parent_rect: Rect,
    /// Content-box origin of an editable text node; None for plain hits.
    pub edit_origin: Option<Vec2>,
    /// The selection scope this node is inside, when it is inside one:
    /// a press here starts a
    /// drag-select over the scope's text. A region that also carries a
    /// click payload is a control first — a press on a button inside a
    /// selectable card clicks it — so this is read only where nothing
    /// else claims the press.
    pub select_scope: Option<Key>,
    /// Key-sink message when the node declared `on_key`: clicking it takes
    /// key focus, and key presses then arrive on it as this message.
    pub key_sink: Option<Value>,
    /// The sink declared `key_up`: releases reach it too. Without it a
    /// release is dropped at routing, and the sink hears presses only.
    pub key_up: bool,
    /// The context menu a secondary press here opens: the node's own
    /// `on_context_menu`, or the nearest enclosing one — a container
    /// offering a menu for everything inside it is the common case, and
    /// a press on a child that declared none is unclaimed,
    /// so it reaches the enclosing menu the way an
    /// unclaimed key reaches the enclosing sink. Resolved at
    /// emission, where the tree is; the walk stops at the modal boundary
    /// and skips a disabled node's own. The press emits
    /// the owner's message with `contextmenu: {x, y}` in it, on the
    /// *owner*, not on this node.
    /// None when nothing encloses this region offers one, and the press
    /// is swallowed here.
    pub context_menu: Option<MenuOwner>,
    /// The drop zone this region belongs to — its own `on_drop` or the
    /// nearest enclosing declaration's — resolved at emission. None where no
    /// zone encloses it: files dragged over
    /// such a region look past it to the topmost zone beneath.
    pub drop: Option<DropOwner>,
    /// A press on this node moves keyboard focus to it (an editor, a
    /// sink, a control, a `focusable` node — never a disabled one).
    pub focusable: bool,
    /// Window-chrome role: interactions become `WindowCommand`s, not events.
    pub window: Option<WindowRole>,
    /// Hover message when the node declared `on_hover`: the pointer entering
    /// or leaving emits it on the node with `hover: {phase="enter"|"leave"}`
    /// in it.
    pub hover: Option<Value>,
    /// Hover group id (`NodeSpec::hover_group`): hovering or pressing any
    /// member lights up every member.
    pub group: Option<u64>,
    /// Sounds the node declared (`NodeSpec::click_sound` / `hover_sound`):
    /// a click / the pointer entering queues them as sound requests the
    /// core turns into audio commands.
    pub click_sound: Option<crate::resources::SoundId>,
    pub hover_sound: Option<crate::resources::SoundId>,
    /// Pointer shape declared by the node (`NodeSpec::cursor`). None = the
    /// I-beam over text, the arrow otherwise (`Interaction::implied_shape`).
    pub cursor: Option<CursorShape>,
    /// A slider's track when the node declared `on_change`: a press here
    /// proposes the value under the pointer and
    /// captures the pointer until release, each new value a `change`
    /// event. Boxed: nearly every region has none.
    pub slider: Option<Box<crate::slider::SliderTrack>>,
    /// Where a primary press here goes when this region does nothing
    /// with one (backlog C91): the nearest ancestor that takes a press —
    /// a click, a drag, a slider's track, a key sink, window chrome, an
    /// editor, a focusable node. A node that declares only a hover, a
    /// cursor, a hover group or a hover message tracks the pointer, so it
    /// is the topmost region under it and took the press, which its
    /// clickable parent never saw: a slider's handle that lit up under
    /// the pointer swallowed the press its track was waiting for. Hover
    /// composes as it did — the child is what is hovered — and the press
    /// is the ancestor's, as an unclaimed key is the enclosing sink's.
    /// Resolved at emission, where the tree is; `None` for a region that
    /// takes the press itself, a disabled one (which swallows it, as a
    /// disabled control does), and one nothing above takes it for.
    pub press_to: Option<Key>,
}

/// An OS file drag over a zone: what `dropBg` reads and what
/// the next `DragFiles` compares against.
#[derive(Clone, Debug)]
struct DropHover {
    owner: DropOwner,
    /// Where the last `DragFiles` put the pointer: a repeat at the same
    /// point is not a `move`.
    last: Vec2,
    /// The `leave`, built at `enter` with the paths of that moment.
    leave: UiEvent,
}

/// The points a frame's stroke and fill shapes index, built beside its
/// regions.
#[derive(Clone, Debug, Default)]
pub struct HitShapes {
    pub points: Vec<Vec2>,
}

impl HitShapes {
    /// Adds a stroke's points and returns the shape over them.
    pub fn segments(&mut self, points: &[Vec2], width: f32) -> HitShape {
        let first = self.points.len() as u32;
        self.points.extend_from_slice(points);
        HitShape::Segments {
            first,
            len: points.len() as u32,
            width,
        }
    }

    /// Adds a path's flattened contours and returns the shape over them.
    /// `stroke` is the width of the stroke painted over the fill, 0 for
    /// none; with one, `points` are the stroke's polylines
    /// (`path::flatten_stroke`), which the fill reads the same.
    pub fn path(&mut self, points: &[Vec2], rule: crate::path::FillRule, stroke: f32) -> HitShape {
        let first = self.points.len() as u32;
        self.points.extend_from_slice(points);
        HitShape::Path {
            first,
            len: points.len() as u32,
            rule,
            stroke,
        }
    }

    /// Adds a fill's points and returns the shape over them.
    pub fn polygon(&mut self, points: &[Vec2]) -> HitShape {
        let first = self.points.len() as u32;
        self.points.extend_from_slice(points);
        HitShape::Polygon {
            first,
            len: points.len() as u32,
        }
    }
}

/// Whether `p` (relative to the box's top-left) is inside a `w`×`h` box
/// with the given corner radii: in the box, and not in a corner's square
/// past its arc. Radii are clamped to the half extents as the shader
/// clamps them, so an oversized radius is the pill it draws as.
pub fn in_rounded_rect(p: Vec2, w: f32, h: f32, radii: [f32; 4]) -> bool {
    let cap = (w * 0.5).min(h * 0.5).max(0.0);
    // Corner centres clockwise from the top-left, each with its radius.
    let corners = [
        (radii[0].min(cap), radii[0].min(cap), radii[0].min(cap)),
        (w - radii[1].min(cap), radii[1].min(cap), radii[1].min(cap)),
        (
            w - radii[2].min(cap),
            h - radii[2].min(cap),
            radii[2].min(cap),
        ),
        (radii[3].min(cap), h - radii[3].min(cap), radii[3].min(cap)),
    ];
    for (i, &(cx, cy, r)) in corners.iter().enumerate() {
        if r <= 0.0 {
            continue;
        }
        // Past the centre toward the corner on both axes: in the square.
        let in_square = match i {
            0 => p.x < cx && p.y < cy,
            1 => p.x > cx && p.y < cy,
            2 => p.x > cx && p.y > cy,
            _ => p.x < cx && p.y > cy,
        };
        if in_square && (p.x - cx).powi(2) + (p.y - cy).powi(2) > r * r {
            return false;
        }
    }
    true
}

/// Distance from `p` to the segment `a`–`b`.
pub fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let (ex, ey) = (b.x - a.x, b.y - a.y);
    let (wx, wy) = (p.x - a.x, p.y - a.y);
    let ee = ex * ex + ey * ey;
    let t = if ee > 0.0 {
        ((wx * ex + wy * ey) / ee).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (dx, dy) = (wx - ex * t, wy - ey * t);
    (dx * dx + dy * dy).sqrt()
}

/// Whether `p` is inside the outline through `pts` by the even-odd rule
/// (the crossing test). A point on an edge counts as inside on one side
/// and outside on the other, which is what every hit test of a shared
/// edge between two wedges wants: exactly one of them.
pub fn in_polygon(p: Vec2, pts: &[Vec2]) -> bool {
    let n = pts.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (pts[i], pts[j]);
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
            if p.x < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// A scroll container's on-screen area, for wheel routing — or an
/// `on_scroll` node's, which takes the wheel the same way and turns it
/// into an event instead of an offset.
#[derive(Clone, Copy, Debug)]
pub struct ScrollRegion {
    pub key: Key,
    /// The scroller's index in the frame's tree: what its bars are
    /// emitted from, at the end of its layer.
    pub(crate) node: u32,
    pub rect: Rect,
    pub clip: Rect,
    /// The turn the scroller is drawn through, as a hit region's.
    pub turn: Option<HitTurn>,
    /// Outside the frame's modal scope: the bar still draws, the wheel
    /// and the thumb do nothing.
    pub inert: bool,
    /// The node declared `on_scroll`: the wheel over it is an event on
    /// it, no bars are drawn and no offset is kept. A region that is
    /// both — a scroller that also declared the row — is the handler's:
    /// the app asked to hear the wheel, and hearing it *and* having the
    /// content move under it would be two answers to one notch.
    pub handler: bool,
    /// The axes a gesture may take here: a container's `scroll_x` /
    /// `scroll_y`, a handler's `scroll_axes`. Carried from the frame that
    /// drew the region, with `contain` and `parent`, so the wheel never
    /// reads the tree by `node` — a tree a build under way may have
    /// cleared or refilled.
    pub(crate) takes_x: bool,
    pub(crate) takes_y: bool,
    /// The axes it scrolls as a container (`scroll_x` / `scroll_y`): a
    /// handler that is one too is answered on them by its room, as a
    /// container is.
    pub(crate) scrolls_x: bool,
    pub(crate) scrolls_y: bool,
    /// `overscroll: contain`: a gesture starting here stays here.
    pub(crate) contain: bool,
    /// A handler's `scroll_mods`, as `KeyMods::bits`: it takes a gesture
    /// begun with one of them held, ahead of every region that names
    /// none, and no other. Zero for a region that names none.
    pub(crate) mods: u32,
    /// The index in the frame's region list of the nearest scroll region
    /// around this one in the tree, [`crate::tree::NIL`] for none: where
    /// a gesture this one passes goes next, whatever else is painted under the pointer.
    pub(crate) parent: u32,
}

impl ScrollRegion {
    pub(crate) fn hit(&self, p: Vec2) -> bool {
        !self.inert && self.clip.contains(p) && self.under(p)
    }

    /// Whether `p` (viewport px) is over the scroller's box: pulled back
    /// through its turn first, when it has one (ADR 0043).
    pub(crate) fn under(&self, p: Vec2) -> bool {
        match &self.turn {
            None => self.rect.contains(p),
            Some(turn) => {
                let q = turn.transform.unapply(p);
                turn.inner.contains(q) && self.rect.contains(q)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollAxis {
    X,
    Y,
}

/// One scrollbar drawn this frame (logical coordinates), for thumb dragging
/// and track jumps. Rebuilt by `finish_frame` alongside the indicator quads.
#[derive(Clone, Copy, Debug)]
pub struct ScrollbarRegion {
    pub key: Key,
    pub axis: ScrollAxis,
    /// The thumb as drawn.
    pub thumb: Rect,
    /// The full track strip (the grabbable gutter).
    pub track: Rect,
    /// Thumb length along the axis.
    pub bar_len: f32,
    /// The container's max scroll offset on this axis.
    pub max: f32,
    /// Behind a modal: drawn, but not grabbable.
    pub inert: bool,
    /// The hit list's length when the bar was painted: every region below
    /// this index is under the bar, every one at or above it is in a layer
    /// over it.
    pub(crate) above: u32,
}

/// What a press at a point lands on, in paint order: the topmost hit
/// region, unless a scrollbar painted over it is there too.
pub(crate) enum Target {
    Bar(ScrollbarRegion),
    Hit(usize),
}

impl ScrollbarRegion {
    /// Offset for a cursor position, given where inside the thumb it grabbed.
    pub(crate) fn offset_for(&self, p: Vec2, grab: f32) -> f32 {
        let (pos, track_start, track_len) = match self.axis {
            ScrollAxis::X => (p.x, self.track.x, self.track.w),
            ScrollAxis::Y => (p.y, self.track.y, self.track.h),
        };
        let range = (track_len - self.bar_len).max(1.0);
        ((pos - track_start - grab) / range).clamp(0.0, 1.0) * self.max
    }
}

/// An in-flight pointer-captured drag on an `on_drag` node.
#[derive(Clone, Debug)]
struct DragState {
    key: Key,
    origin: OriginId,
    tag: Value,
    parent_rect: Rect,
    /// Where the press landed. Every `dx`/`dy` the drag reports is the
    /// displacement from here — `start` is zero, a `move` is where the
    /// pointer is now, `end` is the whole distance — so a handler commits
    /// from any phase without summing anything, and the slop below drops
    /// nothing from the total.
    press: Vec2,
    /// Where the pointer was last seen: the `end` position of a drag
    /// released while the cursor was outside the window.
    last: Vec2,
    /// Whether motion left the click slop; suppresses the click on
    /// release so a node can carry both `on_click` and `on_drag`. Once
    /// set it stays set — a drag that wanders back is still a drag.
    moved: bool,
}

/// How far from the press point a pointer may wander before the press
/// stops counting as a click and the drag starts reporting `move`s.
/// Measured from the press, not per event, so a slow pointer that never
/// covers 3 px between two events still gets there.
pub(crate) const DRAG_SLOP: f32 = 3.0;

impl DragState {
    /// The displacement `p` is from the press point.
    fn displacement(&self, p: Vec2) -> Vec2 {
        Vec2::new(p.x - self.press.x, p.y - self.press.y)
    }
}

/// A non-primary button held on the node that claimed it:
/// its motion and its release go to `owner` wherever the pointer is.
#[derive(Clone, Debug)]
struct ButtonCapture {
    press_frame: u64,
    button: MouseButton,
    owner: ButtonOwner,
    /// Where the pointer was last seen: a repeat at the same point is not
    /// a `move`, and a release with the cursor outside the window happens
    /// here.
    last: Vec2,
}

// A reverse search can reject a whole block of event payloads with four
// floats. Keep endpoints rather than reconstructing a width (rounding a
// union inward can reject the last pixel of a distant child).
const HIT_BLOCK: usize = 16;

// A frame with a stationary pointer may only ask once. Two reverse scans
// cost about as much as building the bounds for every region. Pay for
// that pass only when queries continue, retaining storage across frames.
#[derive(Default)]
struct HitIndex {
    queries: u8,
    bounds: Vec<[f32; 4]>,
}

impl HitIndex {
    fn reset(&mut self) {
        self.bounds.clear();
        self.queries = 0;
    }

    fn prepare(&mut self, hits: &[HitRegion]) -> bool {
        if self.queries < 2 {
            self.queries += 1;
            return false;
        }
        if self.bounds.is_empty() {
            self.bounds.extend(hits.chunks(HIT_BLOCK).map(|chunk| {
                let mut b = [
                    f32::INFINITY,
                    f32::INFINITY,
                    f32::NEG_INFINITY,
                    f32::NEG_INFINITY,
                ];
                for h in chunk {
                    // A turned rect is local. Only the outer clip is
                    // guaranteed to bound it in viewport coordinates.
                    let r = if h.turn.is_some() { h.clip } else { h.rect };
                    b[0] = b[0].min(r.x);
                    b[1] = b[1].min(r.y);
                    b[2] = b[2].max(r.x + r.w);
                    b[3] = b[3].max(r.y + r.h);
                }
                b
            }));
        }
        true
    }
}

/// The gesture that caused a deferred focus or hover report. Both the
/// starting frame and key repeat must survive layout and virtual rows.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InputStamp {
    pub frame: u64,
    pub key_repeat: bool,
}

/// Only deferred requests in a newly entered interaction need an
/// allowance for their local owner. Sibling requests share the chain.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct InputScope {
    owner: Key,
    frame: u64,
    outer: Option<std::sync::Arc<InputScope>>,
}

/// The gesture behind a deferred action, including nested interactions.
#[derive(Default, Clone)]
pub struct DeferredInput {
    pub(crate) source: InputStamp,
    scope: Option<std::sync::Arc<InputScope>>,
}

impl From<InputStamp> for DeferredInput {
    fn from(source: InputStamp) -> Self {
        Self {
            source,
            scope: None,
        }
    }
}

impl DeferredInput {
    pub(crate) fn at(frame: u64) -> Self {
        Self {
            source: InputStamp {
                frame,
                key_repeat: false,
            },
            scope: None,
        }
    }

    /// A surface opened by a new question cannot accept a press from
    /// before that question, even when the press started the workflow.
    pub(crate) fn surface_frame(&self) -> u64 {
        self.scope
            .as_ref()
            .map_or(self.source.frame, |scope| scope.frame)
    }

    pub(crate) fn enter(&mut self, owner: Key, frame: u64) {
        if self.source.frame != 0 && self.source.frame < frame {
            self.scope = Some(std::sync::Arc::new(InputScope {
                owner,
                frame,
                outer: self.scope.take(),
            }));
        }
    }

    // A single draw can respond to several queued events. A delayed
    // effect is safe only if all the contributing input is current.
    pub(crate) fn include(&mut self, event: &UiEvent) {
        let outer = event.outer_input_scope();
        // A repeat arriving after an initial focus or mount cannot
        // borrow that earlier event's local allowance. Nor may an
        // older event arriving late grant one to a pending repeat.
        let incompatible = self.source.frame != 0
            && self.scope != outer
            && (self.source.key_repeat || event.key_repeat);
        if self.source.frame == 0
            || (event.input_frame != 0 && event.input_frame < self.source.frame)
        {
            self.source.frame = event.input_frame;
            self.scope = outer;
        }
        if incompatible {
            self.scope = None;
        }
        self.source.key_repeat |= event.key_repeat;
    }

    pub(crate) fn stamp(&self, event: &mut UiEvent) {
        event.input_frame = self.source.frame;
        event.input_scope = self.scope.clone();
        event.key_repeat |= self.source.key_repeat;
    }
}

#[derive(Default)]
pub struct Interaction {
    /// In paint order: later entries are on top.
    pub(crate) hits: Vec<HitRegion>,
    hit_index: std::sync::Mutex<HitIndex>,
    /// The frame's painted boxes that are no hit region, in paint order,
    /// for the host's hit query (backlog F233).
    pub(crate) blockers: Vec<Blocker>,
    /// The points the stroke and fill shapes index, rebuilt with the
    /// hits; empty on a frame of plain boxes.
    shape_points: Vec<Vec2>,
    /// In paint order: later entries are on top (innermost last).
    pub(crate) scroll_regions: Vec<ScrollRegion>,
    /// This frame's scrollbars, topmost last (they draw over content).
    pub(crate) scrollbars: Vec<ScrollbarRegion>,
    /// Scrollbar thumb being dragged: which bar, and the grab point inside
    /// the thumb (axis-local). Offset math happens in `Core::handle_input`
    /// (it needs the `ScrollStore`).
    pub(crate) scrollbar_drag: Option<(Key, ScrollAxis, f32)>,
    /// Window intents produced by chrome nodes; drained by the driver via
    /// `Core::take_window_commands`.
    pub(crate) window_commands: Vec<WindowCommand>,
    /// The window this core draws, for the commands chrome nodes issue —
    /// a hit region has no window, so the core writes it here from
    /// `env.window.id` before routing each input.
    pub(crate) window: WindowId,
    /// Sounds nodes asked for (`click_sound` on click, `hover_sound` on
    /// enter); the core turns them into play commands (`take_sound_requests`).
    pub(crate) sound_requests: Vec<crate::resources::SoundId>,
    /// Clicks, drags, slides and hover can reach a newly enabled handler.
    pub(crate) primary_press_frame: u64,
    /// A force click deepening this press must not reach a replacement.
    pub(crate) primary_retired: bool,
    /// Pointer-captured drag on an `on_drag` node.
    drag: Option<DragState>,
    /// The enclosing drag the core found for the press it is about to
    /// route; taken by that `MouseDown` whatever it lands on.
    pub(crate) lent_drag: Option<DragOwner>,
    /// The non-primary buttons held on the node that claimed each with
    /// `on_button`, one capture per button, in press order.
    /// Empty — and unallocated — in an app that declares none.
    held_buttons: Vec<ButtonCapture>,
    /// Pointer-captured slide on a slider that declared `on_change`: the
    /// node, its track, and the last value proposed, so a move that lands
    /// on the same step proposes nothing.
    slide: Option<(Key, OriginId, Box<crate::slider::SliderTrack>, f64)>,
    /// The last primary press's driver-measured click count (1 for a
    /// single, 2 for a double, …): what the `clicks` a press or drag
    /// inside a key sink carries reads.
    press_clicks: u8,
    /// Last reported physical modifier state.
    modifiers: KeyMods,
    cursor: Option<Vec2>,
    /// Last pointer movement. An on_hover handler reattached under a
    /// still cursor can be notified without a fresh gesture.
    pub(crate) cursor_frame: u64,
    hovered: Option<Key>,
    pressed: Option<Key>,
    /// The hovered region's `press_to`: the node a press here would be
    /// (backlog C91) — what a release over a hover-only child is matched
    /// against, and what keeps its ancestor pressed under the pointer.
    hovered_press_to: Option<Key>,
    /// The region a press landed on when it went to `press_to`'s node
    /// instead: still drawn pressed while the pointer is over it, as it
    /// was when it kept the press itself.
    press_via: Option<Key>,
    /// The press clicked its node already, on the way down (an
    /// `opens_on_press` node, backlog C108): its release is no click.
    pub(crate) clicked_on_press: bool,
    /// Hover group of the hovered / pressed region, for group styling.
    hovered_group: Option<u64>,
    pressed_group: Option<u64>,
    /// Last live handler, even when the next build removes the node.
    hovered_leave: Option<(OriginId, Value)>,
    /// The zone files dragged in from the OS are over, with the `leave`
    /// prepared at `enter` — the region may be gone from the next
    /// frame's hits.
    drop: Option<DropHover>,
    /// Hover enter/leave events raised outside `handle` — a new frame's hit
    /// regions changing what sits under a still cursor. Drained by the next
    /// `handle` or by `take_pending`.
    pending: Vec<UiEvent>,
}

/// The native OLE callback must answer synchronously, before the
/// runner can dispatch the point. Keep only the last frame's drop
/// geometry, without cloning event payloads or borrowing the core.
#[doc(hidden)]
#[derive(Default)]
pub struct DropRegions {
    regions: Vec<(Rect, Rect, Option<HitTurn>, HitShape)>,
    points: Vec<Vec2>,
}

impl DropRegions {
    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    pub fn update(&mut self, core: &crate::Core) {
        self.regions.clear();
        self.points.clear();
        if !core.tree.any_drop {
            return;
        }
        let input = &core.interaction;
        for h in input.hits.iter().filter(|h| h.drop.is_some()) {
            let mut shape = h.shape;
            match &mut shape {
                HitShape::Rect | HitShape::Rounded(_) => {}
                HitShape::Segments { first, len, .. }
                | HitShape::Polygon { first, len }
                | HitShape::Path { first, len, .. } => {
                    let Some(points) = input
                        .shape_points
                        .get(*first as usize..(*first + *len) as usize)
                    else {
                        continue;
                    };
                    *first = self.points.len() as u32;
                    self.points.extend_from_slice(points);
                }
            }
            self.regions
                .push((h.rect, h.clip, h.turn.as_deref().copied(), shape));
        }
    }

    pub fn contains(&self, point: Vec2) -> bool {
        self.regions.iter().any(|(rect, clip, turn, shape)| {
            Interaction::contains_point(*rect, *clip, turn.as_ref(), *shape, &self.points, point)
        })
    }
}

impl Interaction {
    /// A different component occupying the same node key did not receive
    /// the press. Neither a click nor an ongoing drag transfers to it.
    pub(crate) fn drop_replaced_captures(
        &mut self,
        replaced: impl Fn(Key) -> bool,
        retired: impl Fn(Key) -> bool,
    ) {
        // The cached leave event belongs to the component that received
        // enter. A replacement under the cursor gets its own enter.
        if self.hovered.is_some_and(retired) {
            self.hovered = None;
            self.hovered_leave = None;
        }
        if self.pressed.is_some_and(&replaced) || self.press_via.is_some_and(&replaced) {
            self.pressed = None;
            self.press_via = None;
            self.pressed_group = None;
        }
        if self.drag.as_ref().is_some_and(|d| replaced(d.key)) {
            self.drag = None;
        }
        if self.slide.as_ref().is_some_and(|s| replaced(s.0)) {
            self.slide = None;
        }
        if self.scrollbar_drag.is_some_and(|s| replaced(s.0)) {
            self.scrollbar_drag = None;
        }
        self.held_buttons.retain(|held| !replaced(held.owner.key));
    }

    pub fn set_hits(&mut self, hits: Vec<HitRegion>) {
        self.set_hits_shaped(hits, HitShapes::default());
    }

    /// `set_hits` with the points the regions' shapes index.
    pub fn set_hits_shaped(&mut self, hits: Vec<HitRegion>, shapes: HitShapes) {
        self.set_scrolled_hits(hits, shapes, InputStamp::default());
    }

    pub(crate) fn set_scrolled_hits(
        &mut self,
        hits: Vec<HitRegion>,
        shapes: HitShapes,
        scroll: InputStamp,
    ) {
        self.hit_index
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .reset();
        self.hits = hits;
        self.shape_points = shapes.points;
        let mut out = std::mem::take(&mut self.pending);
        // The pointer is where it was: whatever changed under it is the
        // content (backlog DX20).
        self.refresh_hover(&mut out, "content", scroll);
        self.pending = out;
    }

    /// Events produced outside `handle` (see `pending`); drivers take them
    /// after finishing a frame so a hover change under a still cursor is
    /// not delayed until the next input.
    pub fn take_pending(&mut self) -> Vec<UiEvent> {
        std::mem::take(&mut self.pending)
    }

    /// Drains the sounds nodes asked for since the last drain.
    pub(crate) fn take_sound_requests(&mut self) -> Vec<crate::resources::SoundId> {
        std::mem::take(&mut self.sound_requests)
    }

    /// The frame's blockers, installed with its hits (backlog F233).
    pub(crate) fn set_blockers(&mut self, blockers: Vec<Blocker>) {
        self.blockers = blockers;
    }

    /// The previous frame's blocker buffer (cleared), as
    /// [`Self::take_hit_buffer`].
    pub(crate) fn take_blocker_buffer(&mut self) -> Vec<Blocker> {
        let mut blockers = std::mem::take(&mut self.blockers);
        blockers.clear();
        blockers
    }

    /// Hands back the previous frame's hit buffer (cleared) so emission can
    /// refill it without reallocating.
    pub fn take_hit_buffer(&mut self) -> Vec<HitRegion> {
        let mut hits = std::mem::take(&mut self.hits);
        hits.clear();
        hits
    }

    /// The previous frame's point list (cleared), on the same terms.
    pub fn take_shape_buffer(&mut self) -> HitShapes {
        let mut shapes = HitShapes {
            points: std::mem::take(&mut self.shape_points),
        };
        shapes.points.clear();
        shapes
    }

    /// Whether `p` is in region `h`: inside its rect and its clip, and
    /// inside its shape when it has one. The rect test is what every
    /// region pays; the shape is paid by the few under the pointer.
    #[inline]
    fn contains(&self, h: &HitRegion, p: Vec2) -> bool {
        Self::contains_point(
            h.rect,
            h.clip,
            h.turn.as_deref(),
            h.shape,
            &self.shape_points,
            p,
        )
    }

    #[inline]
    fn contains_point(
        rect: Rect,
        clip: Rect,
        turn: Option<&HitTurn>,
        shape: HitShape,
        points: &[Vec2],
        p: Vec2,
    ) -> bool {
        if !clip.contains(p) {
            return false;
        }
        // Under a turn the rect, the shape and the inner clip are in the
        // node's own space, so the pointer goes there first (ADR 0043).
        let p = match turn {
            None => p,
            Some(turn) => {
                let q = turn.transform.unapply(p);
                if !turn.inner.contains(q) {
                    return false;
                }
                q
            }
        };
        if !rect.contains(p) {
            return false;
        }
        if shape == HitShape::Rect {
            return true;
        }
        let local = Vec2::new(p.x - rect.x, p.y - rect.y);
        match shape {
            HitShape::Rect => true,
            HitShape::Rounded(radii) => in_rounded_rect(local, rect.w, rect.h, radii),
            // A shape whose points are not here — a region installed
            // through `set_hits` without its shapes, or one from another
            // frame — misses rather than panics in the input path.
            HitShape::Segments { first, len, width } => {
                let Some(pts) = points.get(first as usize..(first + len) as usize) else {
                    return false;
                };
                let half = (width * 0.5).max(MIN_STROKE_GRAB * 0.5);
                pts.windows(2)
                    .any(|w| segment_distance(local, w[0], w[1]) <= half)
            }
            HitShape::Polygon { first, len } => {
                let Some(pts) = points.get(first as usize..(first + len) as usize) else {
                    return false;
                };
                in_polygon(local, pts)
            }
            HitShape::Path {
                first,
                len,
                rule,
                stroke,
            } => {
                let Some(pts) = points.get(first as usize..(first + len) as usize) else {
                    return false;
                };
                // The fill, or the half of the stroke that lies outside
                // it: a break between contours is a NaN, whose distance
                // is one and never within the width.
                crate::path::in_path(local, pts, rule)
                    || (stroke > 0.0
                        && pts
                            .windows(2)
                            .any(|w| segment_distance(local, w[0], w[1]) <= stroke * 0.5))
            }
        }
    }

    pub fn cursor(&self) -> Option<Vec2> {
        self.cursor
    }

    /// Physical modifier state as of the last `InputEvent::Modifiers`.
    pub fn modifiers(&self) -> KeyMods {
        self.modifiers
    }

    /// This frame's hit regions in paint order (topmost last) — for hosts
    /// that mirror chrome regions into OS-level hit testing (e.g. answering
    /// Windows' WM_NCHITTEST so snap layouts and native caption behavior
    /// work over custom-drawn controls).
    pub fn hits(&self) -> &[HitRegion] {
        &self.hits
    }

    /// Compare the pointer geometry used by this frame and a delayed
    /// presentation. Local to one process. Does not identify handler data.
    #[doc(hidden)]
    pub fn hit_geometry_stamp(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        let rect = |r: Rect| [r.x, r.y, r.w, r.h].map(f32::to_bits);
        self.hits.len().hash(&mut h);
        for hit in &self.hits {
            (
                hit.key,
                hit.origin,
                hit.press_to,
                rect(hit.rect),
                rect(hit.clip),
            )
                .hash(&mut h);
            // The node rectangle is in local space. A transform alone can
            // put a different target under a stationary pointer.
            hit.turn
                .as_deref()
                .map(|turn| {
                    let crate::geom::Transform {
                        angle,
                        scale,
                        tx,
                        ty,
                        sx,
                        sy,
                        shear,
                    } = turn.transform;
                    (
                        [angle, scale, tx, ty, sx, sy, shear].map(f32::to_bits),
                        rect(turn.inner),
                    )
                })
                .hash(&mut h);
            std::mem::discriminant(&hit.shape).hash(&mut h);
            match hit.shape {
                HitShape::Rect => (),
                HitShape::Rounded(radii) => radii.map(f32::to_bits).hash(&mut h),
                HitShape::Segments { first, len, width } => {
                    (first, len, width.to_bits()).hash(&mut h)
                }
                HitShape::Polygon { first, len } => (first, len).hash(&mut h),
                HitShape::Path {
                    first,
                    len,
                    rule,
                    stroke,
                } => (first, len, rule as u8, stroke.to_bits()).hash(&mut h),
            }
        }
        self.shape_points.len().hash(&mut h);
        for p in &self.shape_points {
            (p.x.to_bits(), p.y.to_bits()).hash(&mut h);
        }
        for bar in &self.scrollbars {
            (
                bar.key,
                bar.axis as u8,
                bar.above,
                bar.inert,
                rect(bar.thumb),
                rect(bar.track),
                bar.bar_len.to_bits(),
                bar.max.to_bits(),
            )
                .hash(&mut h);
        }
        h.finish()
    }

    pub(crate) fn set_cursor(&mut self, key: Key, shape: Option<CursorShape>) -> bool {
        let mut found = false;
        for hit in &mut self.hits {
            if hit.key == key {
                hit.cursor = shape;
                found = true;
            }
        }
        found
    }

    fn hit_index(&self, p: Vec2) -> Option<usize> {
        let scan = || self.hits.iter().rposition(|h| self.contains(h, p));
        if self.hits.len() < HIT_BLOCK * 8 {
            return scan();
        }
        let mut index = self.hit_index.lock().unwrap_or_else(|e| e.into_inner());
        if !index.prepare(&self.hits) {
            drop(index);
            return scan();
        }
        for (i, &[x0, y0, x1, y1]) in index.bounds.iter().enumerate().rev() {
            if p.x >= x0 && p.x < x1 && p.y >= y0 && p.y < y1 {
                let start = i * HIT_BLOCK;
                let end = (start + HIT_BLOCK).min(self.hits.len());
                if let Some(j) = self.hits[start..end]
                    .iter()
                    .rposition(|h| self.contains(h, p))
                {
                    return Some(start + j);
                }
            }
        }
        None
    }

    pub(crate) fn hit_at(&self, p: Vec2) -> Option<&HitRegion> {
        self.hit_index(p).map(|i| &self.hits[i])
    }

    /// The topmost node at `p` that blocks a host's world (backlog F233):
    /// the topmost hit region there, or a blocker painted over it.
    pub(crate) fn host_hit_at(&self, p: Vec2) -> Option<Key> {
        let hit = self.hit_index(p);
        let block = self.blockers.iter().rev().find(|b| b.contains(p));
        match (hit, block) {
            (Some(h), Some(b)) if b.above as usize > h => Some(b.key),
            (Some(h), _) => Some(self.hits[h].key),
            (None, Some(b)) => Some(b.key),
            (None, None) => None,
        }
    }

    /// Whether the pointer is held by something kui started under it: a
    /// press, a drag, a slider's slide, a scrollbar's thumb, a claimed
    /// button. Its release is kui's wherever it lands.
    pub(crate) fn pointer_held(&self) -> bool {
        self.pressed.is_some()
            || self.drag.is_some()
            || self.slide.is_some()
            || self.scrollbar_drag.is_some()
            || !self.held_buttons.is_empty()
    }

    /// The region a primary press at `p` lands on: the topmost region
    /// there, or the ancestor it hands its press to (`press_to`, backlog
    /// C91) when it does nothing with one itself.
    pub(crate) fn press_hit_at(&self, p: Vec2) -> Option<&HitRegion> {
        let h = self.hit_at(p)?;
        Some(self.press_owner(h).unwrap_or(h))
    }

    /// The region `h` hands a primary press to, when it hands it on.
    fn press_owner(&self, h: &HitRegion) -> Option<&HitRegion> {
        let to = h.press_to?;
        self.hits.iter().rev().find(|r| r.key == to)
    }

    /// Every scroll region under the cursor — containers and `on_scroll`
    /// handlers — topmost by paint order first: what a notch walks when
    /// the innermost scroller moves on one axis only.
    pub fn scroll_regions_at(&self) -> impl Iterator<Item = &ScrollRegion> {
        self.scroll_regions_under(self.cursor)
    }

    fn scroll_regions_under(&self, point: Option<Vec2>) -> impl Iterator<Item = &ScrollRegion> {
        self.scroll_regions
            .iter()
            .rev()
            .filter(move |r| point.is_some_and(|p| r.hit(p)))
    }

    /// Whether a long press here can open an editor, selection, or application menu.
    pub fn has_context_menu_at(&self, point: Vec2) -> bool {
        self.hit_at(point).is_some_and(|hit| {
            hit.edit_origin.is_some() || hit.select_scope.is_some() || hit.context_menu.is_some()
        })
    }

    /// Whether a host can pan content here with a scroll gesture.
    pub fn prefers_scroll_at(&self, point: Vec2) -> bool {
        !self.prefers_drag_at(point)
            && self
                .scroll_regions_under(Some(point))
                .any(|r| r.mods == 0 && (r.takes_x || r.takes_y))
    }

    /// A scrollbar, text selection, slider or explicit drag owns its pointer
    /// gesture even when a host could pan the surrounding page.
    pub fn prefers_drag_at(&self, point: Vec2) -> bool {
        matches!(self.target_at(point), Some(Target::Bar(_)))
            || self.press_hit_at(point).is_some_and(|hit| {
                hit.drag.is_some()
                    || hit.slider.is_some()
                    || hit.edit_origin.is_some()
                    || (hit.select_scope.is_some() && hit.payload.is_none())
            })
    }

    /// The content origin the editor `key` was drawn at this frame — what
    /// a caret drag places against. Read off the frame rather than kept
    /// from the press: a scroller nudged under a held drag moves the
    /// origin, and a caret placed against the press's origin would land
    /// the nudge off.
    pub(crate) fn edit_origin_of(&self, key: Key) -> Option<Vec2> {
        self.hits
            .iter()
            .rev()
            .find(|h| h.key == key && h.edit_origin.is_some())
            .and_then(|h| h.edit_origin)
    }

    /// Re-resolves the hovered region under the cursor, emitting `on_hover`
    /// leave/enter events when the hovered node changes. `by` is what
    /// moved: `"pointer"` for the cursor, `"content"` for a frame that put
    /// something else under a still one — a list scrolled by the wheel or
    /// the keyboard, a row that grew.
    fn refresh_hover(&mut self, out: &mut Vec<UiEvent>, by: &'static str, scroll: InputStamp) {
        let before = self.hovered;
        // Through `target_at`, like the press and the cursor shape (ADR
        // 0023, decision 4): over a bar painted above the node, nothing
        // is hovered — the node beneath used to light its `hover_bg` and
        // fire `enter` while the press would have grabbed the thumb
        // (backlog AR31).
        let idx = self.cursor.and_then(|p| match self.target_at(p)? {
            Target::Bar(_) => None,
            Target::Hit(i) => Some(i),
        });
        let (hovered, group, press_to) = match idx {
            Some(i) => (
                Some(self.hits[i].key),
                self.hits[i].group,
                self.hits[i].press_to,
            ),
            None => (None, None, None),
        };
        self.hovered = hovered;
        self.hovered_group = group;
        self.hovered_press_to = press_to;
        let handler = idx.and_then(|i| {
            self.hits[i]
                .hover
                .as_ref()
                .map(|tag| (self.hits[i].origin, tag))
        });
        // A lazy branch can replace a hit at the same key. A newly
        // attached listener still needs its enter, and a removed one
        // must not leave an unpublished entry behind on a retry.
        if before == hovered && self.hovered_leave.is_some() == handler.is_some() {
            if by == "content"
                && let (Some((origin, old)), Some((next, tag))) = (&mut self.hovered_leave, handler)
            {
                *origin = next;
                if old != tag {
                    old.clone_from(tag);
                }
            }
            return;
        }
        let first = out.len();
        let event = |origin, key, tag: &Value, phase| {
            UiEvent::declared(
                EventKind::Hover,
                origin,
                key,
                Some(tag),
                Value::map([("phase", Value::str(phase)), ("by", Value::str(by))]),
            )
        };
        if let (Some(key), Some((origin, tag))) = (before, self.hovered_leave.take()) {
            let tag = if by == "content" {
                self.hits
                    .iter()
                    .find(|h| h.key == key && h.origin == origin)
                    .and_then(|h| h.hover.as_ref())
                    .unwrap_or(&tag)
            } else {
                &tag
            };
            out.push(event(origin, key, tag, "leave"));
        }
        if let Some(i) = idx {
            if let Some((origin, tag)) = handler {
                out.push(event(origin, self.hits[i].key, tag, "enter"));
                self.hovered_leave = Some((origin, tag.clone()));
            }
            if before != hovered
                && let Some(sound) = self.hits[i].hover_sound
            {
                self.sound_requests.push(sound);
            }
        }
        // Hover is shared by the pointer's captures. While a button is
        // held, both pointer movement and scrolling under it can change
        // the hovered node. Neither starts a new gesture.
        if first != out.len() {
            let movement = if by == "content" && scroll.frame == 0 {
                self.cursor_frame
            } else {
                scroll.frame
            };
            let frame = [
                movement,
                self.primary_press_frame,
                self.held_buttons.first().map_or(0, |held| held.press_frame),
            ]
            .into_iter()
            .filter(|&n| n != 0)
            .min()
            .unwrap_or_default();
            for event in &mut out[first..] {
                event.input_frame = frame;
                event.key_repeat |= scroll.key_repeat;
            }
        }
    }

    fn context_menu_event(region: &HitRegion, p: Vec2) -> Option<UiEvent> {
        let owner = region.context_menu.as_ref()?;
        let data = Value::map([
            ("x", Value::Float(p.x as f64)),
            ("y", Value::Float(p.y as f64)),
        ]);
        Some(UiEvent::declared(
            EventKind::ContextMenu,
            owner.origin,
            owner.key,
            Some(&owner.tag),
            data,
        ))
    }

    /// What is under `p`, by the paint order and nothing else: the topmost
    /// hit region there, or the topmost scrollbar there if it was painted
    /// over that region — a bar wins the content of its own scroller and
    /// loses to a float over it. The press and the
    /// cursor shape both ask this, so they cannot disagree. A bar behind a
    /// modal is drawn and not a target.
    pub(crate) fn target_at(&self, p: Vec2) -> Option<Target> {
        let hit = self.hit_index(p);
        let bar = self
            .scrollbars
            .iter()
            .rev()
            .find(|b| !b.inert && b.track.contains(p));
        match (bar, hit) {
            (Some(b), Some(h)) if (h as u32) < b.above => Some(Target::Bar(*b)),
            (Some(b), None) => Some(Target::Bar(*b)),
            (_, Some(h)) => Some(Target::Hit(h)),
            (None, None) => None,
        }
    }

    /// Whether this bar is being thumb-dragged (for active styling).
    pub fn is_scrollbar_dragging(&self, key: Key, axis: ScrollAxis) -> bool {
        matches!(self.scrollbar_drag, Some((k, a, _)) if k == key && a == axis)
    }

    fn drag_event(state: &DragState, phase: &str, p: Vec2, d: Vec2) -> UiEvent {
        let pr = state.parent_rect;
        let data = Value::map([
            ("phase", Value::str(phase)),
            ("x", Value::Float(p.x as f64)),
            ("y", Value::Float(p.y as f64)),
            ("dx", Value::Float(d.x as f64)),
            ("dy", Value::Float(d.y as f64)),
            (
                "parent",
                Value::map([
                    ("x", Value::Float(pr.x as f64)),
                    ("y", Value::Float(pr.y as f64)),
                    ("w", Value::Float(pr.w as f64)),
                    ("h", Value::Float(pr.h as f64)),
                ]),
            ),
        ]);
        UiEvent::declared(
            EventKind::Drag,
            state.origin,
            state.key,
            Some(&state.tag),
            data,
        )
    }

    /// `{button: {phase, button, x, y, clicks?}}` in the owner's message;
    /// `clicks` on the press only.
    fn button_event(held: &ButtonCapture, phase: &str, p: Vec2, clicks: Option<u8>) -> UiEvent {
        let mut fields = vec![
            ("phase", Value::str(phase)),
            ("button", held.button.to_value()),
            ("x", Value::Float(p.x as f64)),
            ("y", Value::Float(p.y as f64)),
        ];
        if let Some(clicks) = clicks {
            fields.push(("clicks", Value::Int(clicks as i64)));
        }
        let mut event = UiEvent::declared(
            EventKind::Button,
            held.owner.origin,
            held.owner.key,
            Some(&held.owner.tag),
            Value::map(fields),
        );
        event.input_frame = held.press_frame;
        event
    }

    /// A non-primary press the core found an `on_button` owner for:
    /// the owner hears `press`, and the button is captured
    /// by it — every move while it is held and its release go to the same
    /// node wherever the pointer is. A second press of a button already
    /// held (its release lost to another window) starts over: the old
    /// owner hears its capture end in a `release` first, since a capture
    /// never ends without one. Nothing else happens: no pressed state, no
    /// focus, no context menu. Returns how many pointer-made events it
    /// pushed, as `handle` does.
    pub(crate) fn press_button(
        &mut self,
        button: MouseButton,
        clicks: u8,
        owner: ButtonOwner,
        press_frame: u64,
        out: &mut Vec<UiEvent>,
    ) -> usize {
        out.append(&mut self.pending);
        let Some(p) = self.cursor else {
            return 0;
        };
        let mut n = 0;
        if let Some(i) = self.held_buttons.iter().position(|h| h.button == button) {
            let held = self.held_buttons.remove(i);
            out.push(Self::button_event(&held, "release", p, None));
            n += 1;
        }
        let held = ButtonCapture {
            press_frame,
            button,
            owner,
            last: p,
        };
        out.push(Self::button_event(&held, "press", p, Some(clicks)));
        self.held_buttons.push(held);
        n + 1
    }

    /// Lets go of every held button, each owner hearing its `release`
    /// where the pointer was last seen: the window lost the
    /// keyboard, and the real releases will happen where this window
    /// never hears them — as a held key gets its synthetic up. Returns
    /// how many events it pushed, for the core's `attach_pointer`.
    pub(crate) fn release_buttons(&mut self, out: &mut Vec<UiEvent>) -> usize {
        let n = self.held_buttons.len();
        for held in std::mem::take(&mut self.held_buttons) {
            let p = self.cursor.unwrap_or(held.last);
            out.push(Self::button_event(&held, "release", p, None));
        }
        n
    }

    /// Lets go of the primary button's hold without a click: an `on_drag` node
    /// hears its drag `end` and a slider its
    /// slide's `end` where the pointer was last seen, and the press is
    /// forgotten. The window lost the keyboard, and the release will
    /// happen where it never hears it — a click nobody finished must not
    /// fire. Returns how many events it pushed, for `attach_pointer`.
    pub(crate) fn release_primary(&mut self, out: &mut Vec<UiEvent>) -> usize {
        let mut n = 0;
        if let Some(drag) = self.drag.take() {
            let p = self.cursor.unwrap_or(drag.last);
            out.push(Self::drag_event(&drag, "end", p, drag.displacement(p)));
            n += 1;
        }
        if let Some((key, origin, track, last)) = self.slide.take() {
            let v = self.cursor.map_or(last, |p| track.value_at(p));
            out.push(crate::slider::change_event(
                origin, key, v, "end", &track.tag,
            ));
            n += 1;
        }
        self.pressed = None;
        self.pressed_group = None;
        self.clicked_on_press = false;
        self.press_via = None;
        n
    }

    /// Lets go of every held button whose owner `alive` says is gone from
    /// the frame: nothing is left to hear its release.
    pub(crate) fn drop_gone_buttons(&mut self, alive: impl Fn(Key) -> bool) {
        if !self.held_buttons.is_empty() {
            self.held_buttons.retain(|h| alive(h.owner.key));
        }
    }

    /// The node holding `button`'s capture, if a claimed press of it is
    /// held.
    pub fn button_owner(&self, button: MouseButton) -> Option<Key> {
        self.held_buttons
            .iter()
            .find(|h| h.button == button)
            .map(|h| h.owner.key)
    }

    /// Returns how many of the events at the end of `out` a press made —
    /// a drag in any phase, a click on the release — as against the
    /// hover, context-menu and modifier events it also raises. That is
    /// the mark `Core::attach_pointer` reads to give a click or drag its
    /// `cell` and `line` / `byte` / `clicks`: said here, where the event
    /// is built, rather than guessed afterwards from its payload's
    /// `kind`. Every arm pushes its pointer-made events last.
    pub fn handle(&mut self, ev: InputEvent, out: &mut Vec<UiEvent>) -> usize {
        out.append(&mut self.pending);
        let mut pointer_made = 0;
        match ev {
            InputEvent::CursorMoved(p) => {
                self.cursor = Some(p);
                self.refresh_hover(out, "pointer", InputStamp::default());
                if let Some((key, origin, track, last)) = &mut self.slide {
                    let v = track.value_at(p);
                    if v != *last {
                        *last = v;
                        out.push(crate::slider::change_event(
                            *origin, *key, v, "move", &track.tag,
                        ));
                        pointer_made += 1;
                    }
                }
                if let Some(drag) = &mut self.drag
                    && p != drag.last
                {
                    drag.last = p;
                    let d = drag.displacement(p);
                    if d.x.abs() + d.y.abs() > DRAG_SLOP {
                        drag.moved = true;
                    }
                    if drag.moved {
                        out.push(Self::drag_event(drag, "move", p, d));
                        pointer_made += 1;
                    }
                }
                // Every held button's owner hears the motion, with no
                // slop: a terminal reports a drag of one cell (F105).
                for held in &mut self.held_buttons {
                    if p != held.last {
                        held.last = p;
                        out.push(Self::button_event(held, "move", p, None));
                        pointer_made += 1;
                    }
                }
            }
            InputEvent::CursorLeft => {
                self.cursor = None;
                self.refresh_hover(out, "pointer", InputStamp::default());
            }
            InputEvent::MouseDown { button, .. } if button != MouseButton::Primary => {
                // Nothing but the primary button presses: no pressed
                // state, so a release cannot become a click, and a drag
                // already in flight keeps its capture. A secondary press
                // asks whatever is under the pointer for a context menu.
                // A press an `on_button` node claimed never gets here: the
                // core resolves it and calls `press_button` instead.
                if button == MouseButton::Secondary
                    && let Some(p) = self.cursor
                    && let Some(ev) = self.hit_at(p).and_then(|h| Self::context_menu_event(h, p))
                {
                    out.push(ev);
                }
            }
            InputEvent::MouseDown { clicks, .. } => {
                self.pressed = self.hovered;
                self.press_via = None;
                // A region that does nothing with a press hands it to the
                // ancestor that does (backlog C91): that node is pressed,
                // and its track, drag or chrome is what the press starts.
                if let Some(to) = self.hovered_press_to
                    && self.hits.iter().any(|r| r.key == to)
                {
                    self.press_via = self.hovered;
                    self.pressed = Some(to);
                }
                self.pressed_group = self.hovered_group;
                self.press_clicks = clicks;
                let lent = self.lent_drag.take();
                if let Some(h) = self.cursor.and_then(|p| self.press_hit_at(p)) {
                    if h.window == Some(WindowRole::Drag) {
                        // The OS drag steals subsequent mouse events, so don't
                        // leave a press pending.
                        self.pressed = None;
                        self.window_commands
                            .push(WindowCommand::StartDrag(self.window));
                    } else if let Some(track) = &h.slider {
                        let p = self.cursor.unwrap();
                        let v = track.value_at(p);
                        out.push(crate::slider::change_event(
                            h.origin, h.key, v, "move", &track.tag,
                        ));
                        pointer_made += 1;
                        self.slide = Some((h.key, h.origin, track.clone(), v));
                    } else if let Some(owner) = h
                        .drag
                        .as_ref()
                        .map(|tag| DragOwner {
                            key: h.key,
                            origin: h.origin,
                            tag: tag.clone(),
                            parent_rect: h.parent_rect,
                        })
                        .or(lent)
                    {
                        let p = self.cursor.unwrap();
                        let state = DragState {
                            key: owner.key,
                            origin: owner.origin,
                            tag: owner.tag,
                            parent_rect: owner.parent_rect,
                            press: p,
                            last: p,
                            moved: false,
                        };
                        out.push(Self::drag_event(&state, "start", p, Vec2::ZERO));
                        pointer_made += 1;
                        self.drag = Some(state);
                    }
                }
            }
            InputEvent::Modifiers(m) => {
                if m != self.modifiers {
                    self.modifiers = m;
                    out.push(UiEvent::fact(EventKind::Modifiers, m.to_value()));
                }
            }
            // Routed by the core (they need the retained stores).
            InputEvent::Scroll(_)
            | InputEvent::ScrollGesture { .. }
            | InputEvent::Wheel { .. }
            | InputEvent::Pinch { .. }
            | InputEvent::Text(_)
            | InputEvent::Commit(_)
            | InputEvent::Paste { .. }
            | InputEvent::Preedit(..)
            | InputEvent::Key(..)
            | InputEvent::KeyDown(_)
            | InputEvent::KeyUp(_)
            | InputEvent::Access(_)
            // A force click needs the text and selection stores, and the
            // node it lands on it finds by hit test the way a secondary
            // press does.
            | InputEvent::ForceClick(_) => {}
            InputEvent::DragFiles { paths, at } => self.drag_files(&paths, at, out),
            InputEvent::DropFiles { paths, at } => self.drop_files(&paths, at, out),
            InputEvent::DragCancel => self.drag_cancel(out),
            // The core's, answered before the pointer is asked.
            InputEvent::Files(_) | InputEvent::Open(_) => {}
            // A non-primary release resolves no click; it ends the capture
            // its press began, if an `on_button` node claimed that press.
            InputEvent::MouseUp { button } if button != MouseButton::Primary => {
                if let Some(i) = self.held_buttons.iter().position(|h| h.button == button) {
                    let held = self.held_buttons.remove(i);
                    let p = self.cursor.unwrap_or(held.last);
                    out.push(Self::button_event(&held, "release", p, None));
                    pointer_made += 1;
                }
            }
            InputEvent::MouseUp { .. } => {
                let dragged = self.drag.take().inspect(|drag| {
                    let p = self.cursor.unwrap_or(drag.last);
                    out.push(Self::drag_event(drag, "end", p, drag.displacement(p)));
                    pointer_made += 1;
                });
                // A slide ends where the pointer let go: the value to
                // commit, proposed again whether or not it moved.
                let slid = self.slide.take().inspect(|(key, origin, track, last)| {
                    let v = self.cursor.map_or(*last, |p| track.value_at(p));
                    out.push(crate::slider::change_event(
                        *origin, *key, v, "end", &track.tag,
                    ));
                    pointer_made += 1;
                });
                // A press that actually dragged is not a click, and a
                // press on a slider's track is the slide, never a click;
                // nor is one that clicked on the way down (backlog C108).
                let early = std::mem::take(&mut self.clicked_on_press);
                let click_ok = !dragged.is_some_and(|d| d.moved) && slid.is_none() && !early;
                // Released over the pressed node, or over a region that
                // hands its press to it (backlog C91).
                if click_ok
                    && let (Some(pressed), Some(hovered)) = (self.pressed, self.hovered)
                    && (pressed == hovered || self.hovered_press_to == Some(pressed))
                    && let Some(region) = self.hits.iter().rev().find(|h| h.key == pressed)
                {
                    if let Some(sound) = region.click_sound {
                        self.sound_requests.push(sound);
                    }
                    match (region.window, &region.payload) {
                        (Some(WindowRole::Button(b)), _) => {
                            self.window_commands.push(b.command(self.window))
                        }
                        (Some(WindowRole::Drag), _) | (None, None) => {}
                        (None, Some(payload)) => {
                            out.push(UiEvent::declared(
                                EventKind::Click,
                                region.origin,
                                region.key,
                                Some(payload),
                                Value::Null,
                            ));
                            pointer_made += 1;
                        }
                    }
                }
                self.pressed = None;
                self.press_via = None;
                self.pressed_group = None;
            }
        }
        pointer_made
    }

    pub fn is_hovered(&self, key: Key) -> bool {
        self.hovered == Some(key)
    }

    /// Whether files dragged in from the OS are over `key`:
    /// what `drop_bg` reads when the node opens.
    pub fn is_drop_target(&self, key: Key) -> bool {
        self.drop.as_ref().is_some_and(|d| d.owner.key == key)
    }

    /// The zone the dragged files are over, if any — what a driver
    /// answers the OS with (a copy cursor over a zone, not-allowed
    /// elsewhere) and what a test reads to say a zone was found.
    pub fn drop_target(&self) -> Option<Key> {
        self.drop.as_ref().map(|d| d.owner.key)
    }

    /// The topmost zone under `p`: the topmost
    /// region there whose resolved `drop` is some. A region resolving to
    /// no zone — an overlay the app showed on `enter` — is looked past.
    fn zone_at(&self, p: Vec2) -> Option<&DropOwner> {
        self.hits
            .iter()
            .rev()
            .find(|h| h.drop.is_some() && self.contains(h, p))
            .and_then(|h| h.drop.as_ref())
    }

    fn drop_event(owner: &DropOwner, phase: &str, paths: &[String], at: Option<Vec2>) -> UiEvent {
        let mut fields = vec![
            ("phase", Value::str(phase)),
            (
                "paths",
                Value::list(
                    paths
                        .iter()
                        .map(|p| Value::str(p.as_str()))
                        .collect::<Vec<_>>(),
                ),
            ),
        ];
        if let Some(p) = at {
            fields.push(("x", Value::Float(p.x as f64)));
            fields.push(("y", Value::Float(p.y as f64)));
        }
        UiEvent::declared(
            EventKind::Drop,
            owner.origin,
            owner.key,
            Some(&owner.tag),
            Value::map(fields),
        )
    }

    fn drag_files(&mut self, paths: &[String], at: Vec2, out: &mut Vec<UiEvent>) {
        let zone = self.zone_at(at).cloned();
        if let (Some(cur), Some(z)) = (&mut self.drop, &zone)
            && cur.owner.key == z.key
            && cur.owner.origin == z.origin
        {
            if cur.last != at {
                cur.last = at;
                out.push(Self::drop_event(z, "move", paths, Some(at)));
            }
            return;
        }
        out.extend(self.drop.take().map(|d| d.leave));
        if let Some(owner) = zone {
            out.push(Self::drop_event(&owner, "enter", paths, Some(at)));
            let leave = Self::drop_event(&owner, "leave", paths, None);
            self.drop = Some(DropHover {
                owner,
                last: at,
                leave,
            });
        }
    }

    fn drop_files(&mut self, paths: &[String], at: Vec2, out: &mut Vec<UiEvent>) {
        let zone = self.zone_at(at).cloned();
        // The lit zone is not the one under the point (a headless drive
        // that never sent `DragFiles`, a frame that moved the zone): it
        // hears its leave first. The zone that takes the drop hears no
        // leave — the drop ends the hover (decision 1).
        if let Some(cur) = self.drop.take()
            && !zone
                .as_ref()
                .is_some_and(|z| z.key == cur.owner.key && z.origin == cur.owner.origin)
        {
            out.push(cur.leave);
        }
        if let Some(owner) = zone {
            out.push(Self::drop_event(&owner, "drop", paths, Some(at)));
        }
    }

    fn drag_cancel(&mut self, out: &mut Vec<UiEvent>) {
        out.extend(self.drop.take().map(|d| d.leave));
    }

    pub fn is_pressed(&self, key: Key) -> bool {
        // A press a hover-only child handed on (backlog C91) holds both:
        // the node it went to, under the pointer anywhere it hands on
        // from, and the child, while the pointer is still on it.
        let held = self.pressed == Some(key)
            && (self.hovered == Some(key)
                || self.hovered_press_to == Some(key)
                || self.drag_captured(key));
        held || (self.press_via == Some(key) && self.hovered == Some(key))
    }

    /// Whether a pointer-captured drag is running on `key`. The press is
    /// stuck to that node until release, so it stays pressed even when the
    /// cursor wanders off it (hover itself keeps following the cursor, so
    /// drop targets under the drag still light up).
    fn drag_captured(&self, key: Key) -> bool {
        self.drag.as_ref().is_some_and(|d| d.key == key)
    }

    /// The hovered node, if any (its key from the last finished frame).
    pub fn hovered(&self) -> Option<Key> {
        self.hovered
    }

    pub(crate) fn hover_exit(&self) -> Option<(Key, &Value)> {
        Some((self.hovered?, &self.hovered_leave.as_ref()?.1))
    }

    /// The node a press is held on, if any.
    /// The click count the last primary press carried; see
    /// `press_clicks`. Zero after a click nothing pressed for — Enter,
    /// Space, an assistive-technology `click` — so a payload attached
    /// from the pointer's position does not describe a press that never
    /// happened.
    pub(crate) fn press_clicks(&self) -> u8 {
        self.press_clicks
    }

    /// A click is being made without a press (`Core::click_node`): the
    /// count the last press carried no longer describes it.
    pub(crate) fn note_synthetic_click(&mut self) {
        self.press_clicks = 0;
    }

    pub fn pressed_key(&self) -> Option<Key> {
        self.pressed
    }

    /// The pointer shape for where the pointer is now (see
    /// [`crate::cursor`]): what the topmost region under it — the same
    /// region a click would go to — declared with `cursor`, the I-beam
    /// over text, and the arrow otherwise. A clickable or draggable node
    /// that declared nothing is the arrow: a hand or a grab is the view's
    /// to say.
    pub fn cursor_shape(&self) -> CursorShape {
        // A captured drag owns the pointer: the shape stays the dragged
        // node's however far the cursor wanders off it.
        if let Some(drag) = &self.drag {
            return self
                .hits
                .iter()
                .rev()
                .find(|h| h.key == drag.key)
                .and_then(|h| h.cursor)
                .unwrap_or(CursorShape::Default);
        }
        // A bar that would take the press takes the shape too — an
        // overlay bar across an editor is not an I-beam — and a float
        // over the bar keeps its own.
        if self.scrollbar_drag.is_some() {
            return CursorShape::Default;
        }
        let Some(p) = self.cursor else {
            return CursorShape::Default;
        };
        match self.target_at(p) {
            Some(Target::Hit(i)) => {
                let region = &self.hits[i];
                region.cursor.unwrap_or_else(|| Self::implied_shape(region))
            }
            Some(Target::Bar(_)) | None => CursorShape::Default,
        }
    }

    /// The shape a region takes when it declares none: the I-beam over
    /// text that can be edited or selected — the one shape every desktop
    /// derives, because the words themselves are what says they can be
    /// taken — and the arrow over everything else. Nothing here reads
    /// `payload`, `drag` or `focusable`: a hand over a button and a grab
    /// over a handle are declared, and the stock button declares its own.
    fn implied_shape(region: &HitRegion) -> CursorShape {
        match region {
            // Window chrome is the platform's: every desktop points at a
            // titlebar and its buttons with the plain arrow.
            _ if region.window.is_some() => CursorShape::Default,
            _ if region.edit_origin.is_some() => CursorShape::Text,
            _ if region.select_scope.is_some() => CursorShape::Text,
            _ => CursorShape::Default,
        }
    }

    /// Whether any member of hover group `group` is hovered.
    pub fn is_group_hovered(&self, group: u64) -> bool {
        self.hovered_group == Some(group)
    }

    /// Whether the press started on a member of `group` and the pointer is
    /// still over one (the group analogue of `is_pressed`).
    pub fn is_group_pressed(&self, group: u64) -> bool {
        self.pressed_group == Some(group)
            && (self.hovered_group == Some(group) || self.drag.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(key: Key, origin: u16, x: f32, y: f32, w: f32, h: f32, tag: &str) -> HitRegion {
        HitRegion {
            key,
            origin: OriginId(origin),
            rect: Rect::new(x, y, w, h),
            clip: Rect::new(-1e9, -1e9, 2e9, 2e9),
            turn: None,
            shape: HitShape::Rect,
            payload: Some(Value::str(tag)),
            drag: None,
            parent_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            edit_origin: None,
            select_scope: None,
            key_sink: None,
            key_up: false,
            context_menu: None,
            drop: None,
            focusable: true,
            window: None,
            hover: None,
            group: None,
            click_sound: None,
            hover_sound: None,
            cursor: None,
            slider: None,
            press_to: None,
        }
    }

    fn drive(interaction: &mut Interaction, events: &[InputEvent]) -> Vec<UiEvent> {
        let mut out = Vec::new();
        for ev in events {
            interaction.handle(ev.clone(), &mut out);
        }
        out
    }

    #[test]
    fn click_inside_produces_event() {
        let mut it = Interaction::default();
        let k = Key::ROOT.str("btn");
        it.set_hits(vec![region(k, 0, 10.0, 10.0, 100.0, 30.0, "go")]);
        let evs = drive(
            &mut it,
            &[
                InputEvent::CursorMoved(Vec2::new(50.0, 20.0)),
                InputEvent::mouse_down(1),
                InputEvent::mouse_up(),
            ],
        );
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].key, k);
        assert_eq!(evs[0].payload.get_str("tag"), Some("go"));
    }

    #[test]
    fn press_then_drag_away_does_not_click() {
        let mut it = Interaction::default();
        let k = Key::ROOT.str("btn");
        it.set_hits(vec![region(k, 0, 0.0, 0.0, 50.0, 50.0, "go")]);
        let evs = drive(
            &mut it,
            &[
                InputEvent::CursorMoved(Vec2::new(10.0, 10.0)),
                InputEvent::mouse_down(1),
                InputEvent::CursorMoved(Vec2::new(500.0, 500.0)),
                InputEvent::mouse_up(),
            ],
        );
        assert!(evs.is_empty());
    }

    #[test]
    fn topmost_region_wins_on_overlap() {
        let mut it = Interaction::default();
        let bottom = Key::ROOT.str("bottom");
        let top = Key::ROOT.str("top");
        it.set_hits(vec![
            region(bottom, 0, 0.0, 0.0, 100.0, 100.0, "bottom"),
            region(top, 0, 25.0, 25.0, 50.0, 50.0, "top"),
        ]);
        let evs = drive(
            &mut it,
            &[
                InputEvent::CursorMoved(Vec2::new(50.0, 50.0)),
                InputEvent::mouse_down(1),
                InputEvent::mouse_up(),
            ],
        );
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].key, top);
    }

    #[test]
    fn event_carries_declaring_origin() {
        let mut it = Interaction::default();
        let k = Key::ROOT.str("ext-btn");
        it.set_hits(vec![region(k, 3, 0.0, 0.0, 10.0, 10.0, "x")]);
        let evs = drive(
            &mut it,
            &[
                InputEvent::CursorMoved(Vec2::new(5.0, 5.0)),
                InputEvent::mouse_down(1),
                InputEvent::mouse_up(),
            ],
        );
        assert_eq!(evs[0].origin, OriginId(3));
    }

    #[test]
    fn cursor_leave_clears_hover() {
        let mut it = Interaction::default();
        let k = Key::ROOT.str("btn");
        it.set_hits(vec![region(k, 0, 0.0, 0.0, 50.0, 50.0, "x")]);
        drive(&mut it, &[InputEvent::CursorMoved(Vec2::new(10.0, 10.0))]);
        assert!(it.is_hovered(k));
        drive(&mut it, &[InputEvent::CursorLeft]);
        assert!(!it.is_hovered(k));
        // Click after leaving produces nothing.
        let evs = drive(
            &mut it,
            &[InputEvent::mouse_down(1), InputEvent::mouse_up()],
        );
        assert!(evs.is_empty());
    }

    #[test]
    fn secondary_press_asks_the_node_under_it_for_a_menu() {
        let mut it = Interaction::default();
        let k = Key::ROOT.str("panel");
        let mut r = region(k, 0, 0.0, 0.0, 100.0, 100.0, "click-me");
        r.context_menu = Some(MenuOwner {
            key: k,
            origin: OriginId::HOST,
            tag: Value::str("panel-menu"),
        });
        it.set_hits(vec![r]);
        let evs = drive(
            &mut it,
            &[
                InputEvent::CursorMoved(Vec2::new(40.0, 30.0)),
                InputEvent::MouseDown {
                    button: MouseButton::Secondary,
                    clicks: 1,
                },
                InputEvent::MouseUp {
                    button: MouseButton::Secondary,
                },
            ],
        );
        // The menu arrives on the press, with the point to open it at, and
        // the release adds nothing — no click, though the node has one.
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].key, k);
        assert_eq!(evs[0].event, EventKind::ContextMenu);
        let at = evs[0].data().unwrap();
        assert_eq!(at.get("x").unwrap().as_float(), Some(40.0));
        assert_eq!(at.get("y").unwrap().as_float(), Some(30.0));
        assert_eq!(
            evs[0].payload.get("tag").unwrap().as_str(),
            Some("panel-menu")
        );
        assert!(!it.is_pressed(k));
    }

    /// The rules: a button inside a zone is the
    /// zone, an overlay that is no zone is looked past, a drop ends the
    /// hover without a leave, a cancel leaves.
    #[test]
    fn dragged_files_find_the_topmost_zone_and_look_past_what_is_none() {
        let mut it = Interaction::default();
        let zone = Key::ROOT.str("zone");
        let button = Key::ROOT.str("button");
        let overlay = Key::ROOT.str("overlay");
        let other = Key::ROOT.str("other");
        let owner = |k: Key, tag: &str| {
            Some(DropOwner {
                key: k,
                origin: OriginId::HOST,
                tag: Value::str(tag),
            })
        };
        let mut z = region(zone, 0, 0.0, 0.0, 100.0, 100.0, "z");
        z.drop = owner(zone, "files");
        // The button is inside the zone: its region resolved to the zone.
        let mut b = region(button, 0, 10.0, 10.0, 30.0, 30.0, "press");
        b.drop = owner(zone, "files");
        // The overlay is painted over everything and belongs to no zone.
        let o = region(overlay, 0, 0.0, 0.0, 100.0, 100.0, "overlay");
        let mut second = region(other, 0, 100.0, 0.0, 100.0, 100.0, "o");
        second.drop = owner(other, "other-files");
        it.set_hits(vec![z, b, second, o]);
        let paths = vec!["/drop/1.txt".to_string()];
        let phases = |evs: &[UiEvent]| {
            evs.iter()
                .map(|e| {
                    (
                        e.key,
                        e.data()
                            .unwrap()
                            .get("phase")
                            .unwrap()
                            .as_str()
                            .unwrap()
                            .to_string(),
                    )
                })
                .collect::<Vec<_>>()
        };
        // Over the button, through the overlay: the zone's enter.
        let evs = drive(
            &mut it,
            &[InputEvent::DragFiles {
                paths: paths.clone(),
                at: Vec2::new(20.0, 20.0),
            }],
        );
        assert_eq!(phases(&evs), vec![(zone, "enter".to_string())]);
        assert_eq!(evs[0].payload.get("tag").unwrap().as_str(), Some("files"));
        assert_eq!(evs[0].data().unwrap().get_float("x"), Some(20.0));
        assert_eq!(it.drop_target(), Some(zone));
        assert!(it.is_drop_target(zone));
        // The same point again is nothing; a new one is a move.
        let evs = drive(
            &mut it,
            &[
                InputEvent::DragFiles {
                    paths: paths.clone(),
                    at: Vec2::new(20.0, 20.0),
                },
                InputEvent::DragFiles {
                    paths: paths.clone(),
                    at: Vec2::new(60.0, 60.0),
                },
            ],
        );
        assert_eq!(phases(&evs), vec![(zone, "move".to_string())]);
        // Into the other zone: leave, then enter, in that order.
        let evs = drive(
            &mut it,
            &[InputEvent::DragFiles {
                paths: paths.clone(),
                at: Vec2::new(150.0, 50.0),
            }],
        );
        assert_eq!(
            phases(&evs),
            vec![(zone, "leave".to_string()), (other, "enter".to_string())]
        );
        assert!(evs[0].payload.get("x").is_none());
        // Dropped there: the drop and nothing after it.
        let evs = drive(
            &mut it,
            &[InputEvent::DropFiles {
                paths: paths.clone(),
                at: Vec2::new(150.0, 50.0),
            }],
        );
        assert_eq!(phases(&evs), vec![(other, "drop".to_string())]);
        assert_eq!(it.drop_target(), None);
        // Over the first zone, then out of the window: its leave.
        let evs = drive(
            &mut it,
            &[
                InputEvent::DragFiles {
                    paths: paths.clone(),
                    at: Vec2::new(50.0, 50.0),
                },
                InputEvent::DragCancel,
            ],
        );
        assert_eq!(
            phases(&evs),
            vec![(zone, "enter".to_string()), (zone, "leave".to_string())]
        );
        // A drop off every zone with one lit: the lit one's leave, no drop.
        let evs = drive(
            &mut it,
            &[
                InputEvent::DragFiles {
                    paths: paths.clone(),
                    at: Vec2::new(50.0, 50.0),
                },
                InputEvent::DropFiles {
                    paths: paths.clone(),
                    at: Vec2::new(250.0, 50.0),
                },
            ],
        );
        assert_eq!(
            phases(&evs),
            vec![(zone, "enter".to_string()), (zone, "leave".to_string())]
        );
        assert_eq!(it.drop_target(), None);
    }

    #[test]
    fn secondary_press_on_a_node_without_a_menu_emits_nothing() {
        let mut it = Interaction::default();
        let k = Key::ROOT.str("btn");
        it.set_hits(vec![region(k, 0, 0.0, 0.0, 100.0, 100.0, "go")]);
        let evs = drive(
            &mut it,
            &[
                InputEvent::CursorMoved(Vec2::new(40.0, 30.0)),
                InputEvent::MouseDown {
                    button: MouseButton::Secondary,
                    clicks: 1,
                },
                InputEvent::MouseUp {
                    button: MouseButton::Secondary,
                },
            ],
        );
        assert!(evs.is_empty());
    }

    /// A secondary press in the middle of a primary one leaves the press
    /// alone: the primary release still clicks.
    #[test]
    fn secondary_press_does_not_interrupt_a_held_primary() {
        let mut it = Interaction::default();
        let k = Key::ROOT.str("btn");
        it.set_hits(vec![region(k, 0, 0.0, 0.0, 100.0, 100.0, "go")]);
        let evs = drive(
            &mut it,
            &[
                InputEvent::CursorMoved(Vec2::new(40.0, 30.0)),
                InputEvent::mouse_down(1),
                InputEvent::MouseDown {
                    button: MouseButton::Secondary,
                    clicks: 1,
                },
                InputEvent::MouseUp {
                    button: MouseButton::Secondary,
                },
            ],
        );
        assert!(evs.is_empty());
        assert!(it.is_pressed(k));
        let evs = drive(&mut it, &[InputEvent::mouse_up()]);
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].payload.get_str("tag"), Some("go"));
    }

    #[test]
    fn middle_press_routes_nowhere() {
        let mut it = Interaction::default();
        let k = Key::ROOT.str("panel");
        let mut r = region(k, 0, 0.0, 0.0, 100.0, 100.0, "go");
        r.context_menu = Some(MenuOwner {
            key: k,
            origin: OriginId::HOST,
            tag: Value::str("panel-menu"),
        });
        it.set_hits(vec![r]);
        let evs = drive(
            &mut it,
            &[
                InputEvent::CursorMoved(Vec2::new(40.0, 30.0)),
                InputEvent::MouseDown {
                    button: MouseButton::Middle,
                    clicks: 1,
                },
                InputEvent::MouseUp {
                    button: MouseButton::Middle,
                },
            ],
        );
        assert!(evs.is_empty());
    }

    #[test]
    fn button_codes_round_trip() {
        for b in [
            MouseButton::Primary,
            MouseButton::Secondary,
            MouseButton::Middle,
            MouseButton::Other(0),
            MouseButton::Other(9),
        ] {
            assert_eq!(MouseButton::from_code(b.code()), b);
        }
    }

    #[test]
    fn block_search_matches_reverse_search_across_turns_clips_and_rebuilds() {
        let mut it = Interaction::default();
        let mut hits: Vec<_> = (0..259)
            .map(|i| region(Key::ROOT, 0, i as f32, 1., 2., 2., "x"))
            .collect();
        hits[258].turn = Some(Box::new(HitTurn {
            transform: crate::Transform {
                tx: -220.,
                ..Default::default()
            },
            inner: Rect::new(258., 1., 1., 1.),
        }));
        hits[129].clip = Rect::new(0., 0., 1., 1.);
        hits[77].shape = HitShape::Rounded([1.; 4]);
        it.set_hits(hits);
        for _ in 0..2 {
            assert_eq!(it.hit_index(Vec2::new(38.5, 1.5)), Some(258));
        }
        assert!(it.hit_index.get_mut().unwrap().bounds.is_empty());
        for x in 0..270 {
            for y in [1., 1.5, 2.5, 3.] {
                let p = Vec2::new(x as f32, y);
                assert_eq!(
                    it.hit_index(p),
                    it.hits.iter().rposition(|h| it.contains(h, p))
                );
            }
        }
        assert_eq!(it.hit_index.get_mut().unwrap().bounds.len(), 17);
        let hits = it.take_hit_buffer();
        assert_eq!(it.hit_index(Vec2::new(38.5, 1.5)), None);
        it.set_hits(hits);
        assert!(it.hit_index.get_mut().unwrap().bounds.is_empty());
    }

    #[test]
    fn new_frame_hits_preserve_hover_state() {
        let mut it = Interaction::default();
        let k = Key::ROOT.str("btn");
        it.set_hits(vec![region(k, 0, 0.0, 0.0, 50.0, 50.0, "x")]);
        drive(&mut it, &[InputEvent::CursorMoved(Vec2::new(10.0, 10.0))]);
        // Same widget moved: hover follows the rect under the cursor.
        it.set_hits(vec![region(k, 0, 100.0, 100.0, 50.0, 50.0, "x")]);
        assert!(!it.is_hovered(k));
        it.set_hits(vec![region(k, 0, 0.0, 0.0, 50.0, 50.0, "x")]);
        assert!(it.is_hovered(k));
    }
}
