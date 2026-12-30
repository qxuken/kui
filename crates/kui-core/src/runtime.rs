//! [`Core`]: one window's runtime, the state machine a runner drives frame
//! by frame.
//!
//! A core owns everything that survives across frames and belongs to one
//! window: the per-frame tree and its builder state, interaction state
//! (hover, press, drag), focus, the scroll and edit stores, animations,
//! the glyph atlas and the finished [`DisplayList`]. What a window must
//! not duplicate — the font database, the resource registry, the audio
//! store — lives in the [`Session`] a core is constructed against;
//! [`Core::new`] makes a private one, so a single-window app never sees
//! it. The frame lifecycle, with an example, is on [`Core`].
//!
//! Builder state lives in the core itself rather than in a borrowing
//! wrapper so that flat C bindings can drive a frame through one opaque
//! pointer; the Rust [`Ui`] is a thin safe facade over it.

use crate::cosmic_text;

use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::anim::{AnimStore, Slot, Track};
use crate::atlas::GlyphAtlas;
use crate::color::Color;
use crate::depart::{At, DepartStore, Ghost, GhostContent, Place, Playback, Replay};
use crate::diag::{Diagnostics, Warning};
use crate::display::{Clip, ClipId, DisplayList, NO_CLIP_ID, Quad, QuadKind};
use crate::edit::{EditOptions, EditStore};
use crate::env::{Env, SystemEnv};
use crate::geom::{Rect, Size, Vec2};
use crate::input::{
    DeferredInput, EditKey, EventKind, HitRegion, InputEvent, InputStamp, Interaction, KeyCode,
    KeyMods, KeyPhase, KeyPress, MouseButton, ScrollAxis, ScrollRegion, ScrollbarRegion, UiEvent,
};
use crate::key::{Key, LabelIndex};
use crate::keyframes;
use crate::layout::{self, TextMeasure};
use crate::line::Stroke;
use crate::resources::{FontId, Resources};
use crate::scroll::{ScrollStore, WheelFeel};
use crate::session::{
    MAIN_WINDOW_NAME, Session, SharedAudio, SharedResources, WindowChange, WindowDecl,
    WindowMessages,
};
use crate::spec::{NodeSpec, Sizing, TextStyle};
use crate::stats::FrameStats;
use crate::text::TextHit;
use crate::text::{Span, TextMetrics, TextSystem};
use crate::theme::{Theme, ThemeSource};
use crate::tree::{NIL, NodeContent, OriginId, Tree};
use crate::ui::Ui;
use crate::value::Value;
use crate::window::{WindowConfig, WindowEvents, WindowId, WindowLifecycle};

// `impl Core` continues in these, one concern per file (each opens with
// what it holds). Children of this module, so the fields stay private.
mod audit;
mod builder;
mod capture_api;
pub use audit::{PaintAudit, PaintEscape};
pub use builder::Content;
pub use replay::FillAnswer;
pub use svg_node::{SvgAssetRequest, SvgFileResolver, SvgFileUpdate, SvgOpts, SvgSource, SvgStamp};
pub mod cause;
mod composites;
pub mod devtools;
mod dispatch;
mod emit;
mod fills;
pub(crate) use fills::{Deliveries, Delivery, Placement};
mod focus;
pub mod follow;
mod gesture;
mod groups;
mod host_hit;
pub mod inspect;
mod layout_reuse;
mod menu_api;
mod paint_reuse;
pub mod perf;
mod reframe;
/// A slot replayed by its host (ADR 0045).
pub(crate) mod replay;
mod timers;
pub(crate) use menu_api::MenuSurface;
pub use menu_api::{MenuPopupAnswer, MenuPopupSubmenu};
mod menubar_api;
mod resources_api;
mod rooms;
mod scrolling;
mod select_api;
pub use select_api::RetryPriority;
mod svg_node;
mod when;
mod windows;

/// Wheel line-delta to logical px, at the legacy relaxed feel.
const SCROLL_LINE_PX: f32 = WheelFeel::RELAXED.line_px;

/// What a `Core::focus_region` call asked to enter, held until the frame
/// finishes: the main ring,
/// a region by key, or one by the label its node declares — the spelling
/// a caller has for a node the last frame did not build.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RegionTarget {
    Main,
    Key(Key),
    Label(String),
}

/// One window's runtime: the state a runner drives frame by frame.
///
/// Construct one with [`Core::new`] (a private [`Session`]) or
/// [`Core::new_in`] (joining a session another window shares). The public
/// fields are the stores a runner or a binding reads directly:
/// `resources` and `audio` for registration and playback commands, `env`
/// for the host facts a driver pushes, `stats` for frame timing.
///
/// # One frame, in order
///
/// 1. [`Core::set_time`] with the frame clock, so transitions advance.
/// 2. [`Core::frame`] with the viewport (logical px) and the scale. It
///    begins the frame and returns the [`Ui`] builder; build the tree
///    through it.
/// 3. [`Ui::finish`] runs layout and emission. The draw data is now in
///    [`Core::output`]: the [`DisplayList`] and the [`GlyphAtlas`] a
///    renderer mirrors to a texture.
/// 4. [`Core::take_pending_events`] drains events the frame itself raised
///    (a `resize`, a hover change under a still pointer); route them like
///    any other.
/// 5. Between frames, feed input through [`Core::handle_input`]. Each
///    call returns the [`UiEvent`]s it resolved to, hit-tested against
///    the frame that finished.
/// 6. [`Core::take_warnings`] for misconfigurations the core noticed, and
///    [`Core::animating`] to decide whether to draw another frame without
///    waiting for input.
///
/// A headless core needs no window or GPU, so a test can drive it:
///
/// ```rust
/// use kui_core::{Color, Core, InputEvent, NodeSpec, QuadKind, Size, TextStyle, Vec2};
///
/// let mut core = Core::new();
///
/// // 1–3: a frame. `frame` begins it, `finish` lays it out and emits.
/// core.set_time(0.0);
/// let mut ui = core.frame(Size::new(400.0, 300.0), 1.0);
/// ui.with_keyed("toolbar", NodeSpec::row().pad(8.0).gap(8.0), |ui| {
///     // A clickable node needs an accessible name, or `take_warnings`
///     // reports `control-without-name`.
///     let button = NodeSpec::row().size(80.0, 32.0).bg(Color::hex(0x3366cc));
///     ui.leaf_keyed("save", button.on_click("save").label("Save"));
///     ui.text("Untitled", TextStyle::new(14.0));
/// });
/// ui.finish();
///
/// // 4: what the frame itself raised (nothing on a first frame).
/// assert!(core.take_pending_events().is_empty());
///
/// // The renderer's view of the frame: quads in physical pixels.
/// let (list, atlas) = core.output();
/// assert!(list.quads.iter().any(|q| q.kind == QuadKind::Solid));
/// atlas.mark_uploaded(); // after uploading `atlas.dirty_rect()` of `atlas.pixels`
///
/// // 5: input, hit-tested against the frame that finished.
/// core.handle_input(InputEvent::CursorMoved(Vec2::new(20.0, 20.0)));
/// core.handle_input(InputEvent::mouse_down(1));
/// let events = core.handle_input(InputEvent::mouse_up());
/// assert_eq!(events.len(), 1);
/// assert_eq!(events[0].payload.get_str("tag"), Some("save"));
///
/// // 6: diagnostics, and whether another frame is owed.
/// assert!(core.take_warnings().is_empty());
/// assert!(!core.animating());
/// ```
///
/// A windowed runner does the same with real time, real input and a
/// renderer consuming [`Core::output`]; `kui-native` is that runner.
pub struct Core {
    /// The caches and registries this window shares with the rest of its
    /// session. Everything a frame needs from it is borrowed inside a
    /// method and dropped before it returns; see `session`'s module doc.
    session: Session,
    /// This window's shaped-text cache and rasterizer. Not the session's:
    /// its cache entries are stamped with `atlas`'s epoch, and `TextId`
    /// indexes its per-frame list.
    pub text: TextSystem,
    /// The frame's cell grids and their glyph tables.
    pub cells: crate::cells::CellStore,
    /// This window's glyph atlas — the CPU side of its renderer's texture,
    /// handed out by `output`.
    pub atlas: GlyphAtlas,
    /// The session's resource registry. A font, image or sound registered
    /// through it is registered for every window in the session.
    pub resources: SharedResources,
    /// The session's audio store: one device for the process, so playback
    /// bookkeeping and the command queue are shared, not per window.
    pub audio: SharedAudio,
    /// The family names of the session's fonts as of this window's last
    /// frame, so `font_family` can lend one out. Refreshed from
    /// `SessionState::fonts_rev`.
    font_names: FxHashMap<FontId, std::rc::Rc<str>>,
    fonts_rev: u64,
    /// The session's `weights_rev` this core's shaped text is of
    /// (`sync_weights`).
    weights_rev: u64,
    /// The session's `images_rev` this core last checked its atlas
    /// against (`sync_dropped`).
    images_rev: u64,
    pub interaction: Interaction,
    pub scroll: ScrollStore,
    pub edit: EditStore,
    /// Transition tweens, keyed by node; see `anim`. Fed by `set_time`.
    pub anim: AnimStore,
    /// Subtrees the view stopped declaring, played out and then dropped;
    /// see `depart`. Empty unless something declares `exit`.
    pub depart: DepartStore,
    /// Frame timing pushed by the frame driver; see `widgets::latency_graph`.
    pub stats: FrameStats,
    /// Host facts pushed by the frame driver (refresh rate, focus).
    pub env: Env,
    /// Display names supplied by a window driver; empty headlessly.
    pub display_names: Vec<String>,
    /// Where this window's palette comes from; see [`crate::theme`].
    /// `Derived` unless the app said otherwise, so an app that never
    /// mentions themes still follows the OS.
    theme_source: ThemeSource,
    /// `theme_source` resolved against `env.system`, re-resolved at the
    /// start of every frame. Read by the built-in controls, by the core's own
    /// chrome (ring, scrollbar, selection) and by any view that asks.
    theme: Theme,
    /// Moves whenever the resolved palette comes out different from what
    /// it was: what a kept fill's read of the palette is compared by, so a
    /// replay compares one integer, not a palette (backlog C64).
    theme_gen: u64,
    /// The sizes the built-in controls are built from: the
    /// palette's other axis, set by the app or
    /// [`Metrics::default`](crate::metrics::Metrics::default).
    metrics: crate::metrics::Metrics,
    /// [`Self::theme_gen`] for the sizes.
    metrics_gen: u64,
    /// The titlebar height the driver opened this window's strip at, over
    /// the platform's caption height ([`Core::set_platform_titlebar_h`]);
    /// `None` is the platform's.
    platform_titlebar_h: Option<f32>,
    /// The named colours and lengths each origin declared: the
    /// host's under `OriginId::HOST`, an extension's under its own, so a
    /// guest's declaration never replaces the host's palette. Read through
    /// [`Core::token_lookup`], which puts the running origin's table over
    /// the host's.
    tokens: rustc_hash::FxHashMap<OriginId, crate::tokens::Tokens>,
    /// The exported tables ([`crate::Tokens::exported`]), in origin order:
    /// what every lookup reads after its own table and the host's.
    exported_tokens: Vec<crate::tokens::Tokens>,
    /// Moves whenever any origin's token table is declared or re-picked:
    /// what a binding that mirrors the tables (Lua's `env.tokens`) checks
    /// before it builds them again.
    tokens_rev: u64,
    /// Window title declared this frame (immediate-mode: cleared each
    /// `begin_frame`; the driver diffs and applies). None = leave as-is.
    window_title: Option<String>,
    /// The recording (ADR 0058): nothing unless something listens.
    pub(crate) perf: perf::Recorder,
    /// The `windowEvents` group this frame's root declared (ADR 0048),
    /// cleared each `begin_frame`, and the last finished frame's, which
    /// is what the window's own events are read against
    /// (`resolve_window_facts`): a resize the next frame begins with
    /// arrives as the message the frame before it declared.
    window_events: Option<Box<crate::window::WindowEvents>>,
    window_events_seen: Option<Box<crate::window::WindowEvents>>,
    /// Who declared each of the two, and so who hears the events they
    /// name — the host, or the extension whose view declared the group,
    /// as the menu bar's origin is. A fact is noticed by the core, not by
    /// a node anyone filled, so the declaration is the only place its
    /// origin can come from.
    window_events_origin: OriginId,
    window_events_seen_origin: OriginId,
    /// Whether any frame has finished: before one has, no root has
    /// declared anything, and a window fact is held rather than dropped —
    /// the documents a launcher hands over before the first frame
    /// (`resolve_window_facts`).
    finished_any: bool,
    /// Whether this frame asked for the window to stay above every other
    /// app's. The title's shape — cleared each `begin_frame`,
    /// the driver diffs and applies on change — but a bool with a default
    /// rather than an option, so a frame that stops asking is what lowers
    /// the window again: the pin button an app draws for this is a
    /// toggle, and the fact follows it.
    always_on_top: bool,
    /// Whether this frame asked for secure keyboard entry while its window
    /// has the keyboard. `always_on_top`'s shape: cleared each
    /// `begin_frame`, so a frame that stops asking is what turns it off.
    secure_input: bool,
    /// Which Option keys this frame asked to act as Alt on macOS.
    /// `always_on_top`'s shape: cleared each `begin_frame`, so a
    /// frame that stops declaring it gives the Option keys back to the
    /// layout's composition.
    option_as_alt: crate::input::OptionAsAlt,
    /// Whether this frame asked for the platform's input method off in
    /// its window. `always_on_top`'s shape: cleared each `begin_frame`,
    /// so a frame that stops asking gives the window its IME back.
    ime_off: bool,
    /// Keyboard focus: the one node key input goes to — an editor (the
    /// edit store mirrors it), an `on_key` sink, a control Tab landed on.
    /// `set_focus` is
    /// the only writer.
    focus: Option<Key>,
    /// Focus got there by keyboard or assistive technology, so it shows:
    /// the default ring, or the node's `focus_bg`. A mouse press clears it.
    focus_visible: bool,
    /// Nodes that declared focus this frame and last (`set_key_focus`):
    /// a declaration takes focus only when it starts, so a repeated one
    /// does not clobber a Tab press.
    declared_focus: Vec<Key>,
    declared_focus_last: Vec<Key>,
    /// Editor autofocus edges also compare against the last presented tree.
    autofocus: Vec<Key>,
    autofocus_last: Vec<Key>,
    /// Whether the app moved focus through `set_focus` since the last
    /// frame began — the edge a closing modal's restore yields to, like a
    /// `keyFocus` edge. Cleared by `begin_frame`.
    focus_asked: bool,
    /// The `.str`-keyed nodes this frame and last, with their labels
    /// (`open_keyed`): what `key_of` resolves a name through. The same
    /// swap-and-clear pair as the focus declarations, so a frame that
    /// keys nothing costs two clears.
    key_labels: LabelIndex,
    key_labels_last: LabelIndex,
    /// The labels this build asked for that neither frame had declared —
    /// a fill's own scroller or measured box, on the frame it first
    /// declares it — with whom they were asked for: a view handed "none"
    /// builds by a guess, and once layout has laid the label out the frame
    /// built against it is owed (`unanswered_reads_answer`).
    label_misses: Vec<(Box<str>, crate::tree::OriginId, Key, bool)>,
    /// A component instance replayed (ADR 0060, `runtime::replay`): the
    /// fill being kept and the ask for the next one to keep.
    recording: Option<replay::Recording>,
    /// The fills a memo nested in them set aside while its own is kept
    /// (backlog F285), innermost last: each resumes when the memo ends.
    suspended: Vec<replay::Recording>,
    keep_next: Option<(Key, replay::Buffers)>,
    /// What each component instance kept, by its key (ADR 0060): an
    /// instance is replayed by default, so most of these are replayed
    /// every frame.
    kept_instances: rustc_hash::FxHashMap<Key, replay::Kept>,
    layout_reuse: layout_reuse::LayoutReuse,
    /// Whether this frame's nodes go through the retained-paint cache
    /// (F284): set once at `emit_frame`, so `emit_node` reads one byte
    /// instead of walking into the reuse state per node.
    paint_cache_on: bool,
    /// A replay put recyclable spec storage in the current tree
    /// (F283). Frames without such a replay never scan the journals.
    replay_storage_pending: bool,
    /// The fills being drawn right now, innermost last: what a fill's
    /// `children()` asks of, and what the host's children are built
    /// against (ADR 0060).
    fill_frames: Vec<fills::FillFrame>,
    placements: Vec<fills::Placement>,
    /// Input behind component-driven changes such as opening a modal.
    fill_inputs: Vec<(fills::Placement, DeferredInput)>,
    /// One-shot commands consumed during a provisional build.
    retry_focus: Vec<focus::RetryFocus>,
    building_memo: Option<Key>,
    retry_from: usize,
    retry_memos: replay::RetryMemos,
    retry_picker: Option<Box<select_api::RetryPicker>>,
    retry_paste: Option<Box<select_api::RetryPaste>>,
    overridden_focus: Vec<Key>,
    previous_placements: fills::PreviousPlacements,
    deliveries: Deliveries,
    /// The contribution slot the placement being made is for (ADR 0067):
    /// set by `Ui::slot` around each contribution, taken by the fill that
    /// draws it, which tells its instance.
    placing_slot: Option<Box<str>>,
    /// The key namespace of the fill in progress:
    /// while the node stack is exactly `ns_depth` deep, a child's key is
    /// derived from `ns_key` instead of from the node it is opened under,
    /// so an extension's nodes are keyed by the slot and the extension
    /// rather than by whatever the host built around them. `usize::MAX`
    /// when no fill is in progress — one compare on the auto-key path.
    ns_depth: usize,
    ns_key: Key,
    /// The fill whose labels the nodes opened right now are (backlog
    /// C134): `ns_key` inside a fill's own nodes, and the placer's inside
    /// the host's children a component places — an app names its node in
    /// a Kit panel as it names any node of its view. `key_of` and every
    /// label ask read labels in this scope.
    label_ns: Key,
    /// Between `begin_frame` and `finish_frame`: `key_labels` is partial
    /// and `key_labels_last` is the last whole frame, and `key_of` reads
    /// both; outside a build `key_labels` is the whole last frame and is
    /// the only one read.
    building: bool,
    /// Windows this frame and last declared (`declare_window`): the same
    /// edge-triggered shape as the focus pair, one level up. The session's
    /// registry diffs the union across every core at `finish_frame`; the
    /// pair here is what makes a frame that changed nothing cost nothing.
    declared_windows: Vec<WindowDecl>,
    declared_windows_last: Vec<WindowDecl>,
    /// The presses delivered to the current focus and not yet released,
    /// in press order. A `KeyUp` is routed only when its press is in here
    /// (so a sink never sees a release it did not see the press of), and
    /// focus leaving synthesizes the missing releases from it.
    keys_held: Vec<dispatch::HeldKey>,
    /// The modifiers of the `KeyDown` the next input event is the second
    /// channel of (`KeyPress::edit_event`), so the `Key` and `Text` arms
    /// ask the same chord question the raw press did. Set by a `KeyDown`, read
    /// and cleared by whatever
    /// comes next: a `Key` or `Text` with no press before it — a test
    /// driving one channel, a host's editing-key door — has no chord to
    /// agree with and falls back to what its own `Mods` say.
    pressed_mods: Option<KeyMods>,
    repeated_key: Option<KeyCode>,
    /// The modifiers the input being handled was made under: what a focus
    /// move it makes reports beside `by` (`Core::report_focus`).
    input_mods: KeyMods,
    pub(crate) tree: Tree,
    /// Whether the host asked for `finish_frame` to copy the frame into
    /// `inspected` (see `runtime/inspect.rs`, `set_inspect`); off unless
    /// it did. The panel's own need is `dt_inspect`, derived each frame
    /// and kept apart, so neither ask can turn the other
    /// off.
    inspect: bool,
    /// The devtools panel's need for the snapshot this frame: its tree
    /// tab is showing, or it is picking.
    dt_inspect: bool,
    inspected: Vec<inspect::NodeInfo>,
    /// The devtools' hold on this window's frame: the
    /// tree index of the app container the host's tree is wrapped in
    /// while the panel is docked, whether this core draws the panel's own
    /// window, and — while the panel's theme override is in force — the
    /// source the host had before it, beside the override applied, so a
    /// source the host sets *under* the override is told from it.
    dt_app: Option<usize>,
    /// The dock the frame was wrapped for at `begin_frame`, `None` when
    /// it was not: a panel turned on or re-docked mid-frame (an app's
    /// `set_devtools` from its `view`) is built next frame, which is
    /// asked for, rather than into a root laid out for something else.
    dt_dock: Option<devtools::Dock>,
    dt_window: bool,
    /// Keys `layout_of` answered `None` for while diagnostics are on,
    /// checked when the frame finishes for nodes without tracking via
    /// `track_layout` or `on_layout` (backlog F231). `layout_of` reads through `&self`.
    layout_misses: std::cell::RefCell<Vec<Key>>,
    dt_theme: Option<(ThemeSource, ThemeSource)>,
    /// The menu mode the host had before the panel's override went on —
    /// drawn or native, the bar with it — for the override's `platform`
    /// choice to put back.
    dt_menus: Option<(bool, bool)>,
    /// The panel was built at `begin_frame` (a left dock precedes the
    /// app's container in tree order), on this tab, so `finish` must not
    /// build again — and a door that moved the panel, turned it off or
    /// changed its tab since is the next frame's, which `finish` asks
    /// for.
    dt_built: Option<devtools::Shown>,
    /// The devtools tabs declared this frame, in order: what
    /// the panel's strip lists, moved into the session's state at the
    /// end of the main window's frame. Empty on a frame nobody declares
    /// one, which is what every other frame pays.
    dt_tabs: Vec<devtools::TabDecl>,
    /// The host's viewport in window coordinates: the whole window, or
    /// what the dock leaves of it while the panel is docked.
    /// What `Core::viewport` reports, what a `resize` is measured on,
    /// what the host's viewport floats resolve against, and the origin
    /// every coordinate the host is handed or hands in is relative to.
    dt_area: Rect,
    /// The previous frame's tree, kept only while a frame declares `exit`
    /// — `begin_frame` swaps the two buffers instead of clearing one, so
    /// the frame that notices a node gone still has the node. Empty (and
    /// untouched) for every frame that declares no exit.
    prev_tree: Tree,
    /// The frame's strokes, indexed by the `line` nodes' `LineId`s; the
    /// previous frame's kept alongside on the same terms as `prev_tree`.
    pub(crate) lines: crate::line::LineStore,
    /// The frame's paths, on the same terms as the strokes.
    pub(crate) paths: crate::path::PathStore,
    /// What each `path` key last declared and when its ops last changed,
    /// and whether the key is animating: one whose ops changed twice
    /// within `path::ANIMATING_WINDOW` frames, whose masks leave the atlas
    /// until it has held still for `path::SETTLED_AFTER`.
    pub(crate) path_motion: rustc_hash::FxHashMap<Key, crate::path::Motion>,
    /// The ops of each `d` string a `path` key last declared, so a string
    /// handed over every frame is parsed once.
    pub(crate) path_parsed: rustc_hash::FxHashMap<Key, crate::path::Parsed>,
    /// The masks drawn from a texture of their own rather than the atlas:
    /// too big for a page, or animating.
    pub(crate) path_textures: crate::path::PathTextures,
    /// The `svg` elements' parsed documents, file stamps and rasters.
    pub(crate) svgs: svg_node::SvgCache,
    /// Whether [`Core::output`] has been asked for since the frame was
    /// built: what says its `dropped_textures` and `dropped_fragments`
    /// reached a backend. A frame nobody read hands them to the next.
    output_read: bool,
    pub(crate) fragments: crate::fragment::FragmentList,
    /// The stock polygon fragment's handle, once a `polygon` node has
    /// asked for it this session. Forgotten by
    /// `remove_fragment` if a host removes it, so the next node registers
    /// it again rather than drawing nothing — and not re-checked per node,
    /// which was a session lock per polygon and cost more than the six
    /// segment quads a closed stroke of the same outline emits.
    pub(crate) stock_polygon: Option<crate::resources::FragmentId>,
    /// The hit shapes the frame being emitted builds beside its regions,
    /// handed to `interaction` with them at the end of
    /// emission; the previous frame's buffers, cleared, in between.
    pub(crate) hit_shapes: crate::input::HitShapes,
    /// The painted boxes that are no hit region, filled by emission and
    /// installed with the hits (backlog F233) — only once a host has
    /// asked (`host_asked`), so a window nobody asks about pays nothing.
    pub(crate) blockers: Vec<crate::input::Blocker>,
    /// A host has asked `hit` or `pointer_wants`, or armed them
    /// ([`Core::arm_host_hit`]): emission records the blockers from the
    /// next frame on. Atomic since the asks take `&self`.
    pub(crate) host_asked: std::sync::atomic::AtomicBool,
    /// The frame being emitted records blockers: `host_asked`, read once
    /// as emission starts.
    pub(crate) record_blockers: bool,
    /// A frame has recorded them, so `hit` answers in full; until then an
    /// armed core owes a frame.
    pub(crate) blockers_live: bool,
    /// Logical viewport of the installed hits, even during a resize.
    pub(crate) hit_viewport: Size,
    /// The session's scan found no font the shaper can read, so text is
    /// drawn in the last-resort face (`no-system-fonts`): read when the
    /// core joins the session.
    no_system_fonts: bool,
    pub(crate) display: DisplayList,
    pub(crate) viewport: Size,
    pub(crate) safe_area: crate::Edges,
    pub(crate) scale: f32,
    // Frame-builder state.
    stack: Vec<u32>,
    counters: Vec<u64>,
    origin: OriginId,
    /// Per-node inherited clip (logical), rebuilt each finish_frame.
    /// The access tree cuts each node's rect to it, so what a
    /// reader finds is what a pointer can hit.
    clips: Vec<Clip>,
    /// The `DisplayList::clips` index each of those became, so a node
    /// whose clip is its parent's names the entry the parent already
    /// interned instead of asking again. Parallel to `clips`.
    clip_ids: Vec<ClipId>,
    /// Per-node inherited group opacity (the product down the ancestors),
    /// rebuilt each finish_frame and only materialized when something
    /// actually fades.
    opacity: Vec<f32>,
    /// Whether a faded subtree is drawn as one picture (ADR 0056): the
    /// renderer's switch, off for a host that draws the quads itself.
    opacity_groups: bool,
    compact_sprites: bool,
    /// The paint audit's counts (ADR 0074), `None` while it is off, and
    /// the runs of quads by node the frame being emitted noted for it.
    paint_audit: Option<Box<audit::PaintAudit>>,
    audit_spans: Option<Vec<(u32, u32)>>,
    /// The groups open while the walk emits, innermost last, and the ones
    /// it closed this frame, inner before outer, for `finish_groups`.
    groups: Vec<groups::OpenGroup>,
    group_spans: Vec<groups::Span>,
    /// Per node, the layer it paints in: the index of its nearest floating
    /// ancestor-or-self, `NIL` in flow. Only filled on a frame
    /// that floats something.
    float_root: Vec<u32>,
    /// The float layers as the last frame painted them, bottom to top:
    /// each root's key and its rank among that frame's float roots in
    /// tree order. A root the next frame keeps stays where it is, one it
    /// opens goes on top, one it closes leaves — so the stack is the
    /// order the layers opened in. Bounded by the
    /// frame's own float count; nothing to evict.
    float_stack: Vec<(Key, u32)>,
    /// Scratch for `stack_floats` on a frame with a `floats_in_order`
    /// node: each float root's group — the outermost such node above it,
    /// or `NIL` — by rank in tree order. Kept so a steady frame refills
    /// it without allocating.
    float_groups: Vec<u32>,
    /// The hover hints of the nodes open right now that declared a
    /// `tooltip` (`Core::hint`), each with the stack depth it was opened
    /// at, so `close` knows whose turn it is. Only nodes that declared one
    /// are here: a frame without a tooltip pays one length check per close.
    hints: Vec<(usize, Key, crate::access::Label)>,
    /// The tree index of the last hover hint this frame floated, or
    /// `NIL`: a box whose hint would float looks for one inside itself,
    /// so the innermost `tooltip` under the pointer is the one shown
    /// (backlog F179).
    floated_hint: u32,
    /// Where the pointer and the focus were in the frame that finished,
    /// as keys from the node up to the root: the hovered node's and the
    /// pressed one's (`pointer`), and the focused one's (`focus`). What a
    /// `reveal_on_hover` node reads its anchor against when it opens
    /// (ADR 0051). Filled at `begin_frame` from the outgoing tree only
    /// when that tree declared one, so a frame with none walks nothing.
    reveal_pointer: Vec<Key>,
    reveal_focus: Vec<Key>,
    /// The keys from the node under the pointer up to the root in the
    /// frame that finished: a `hover_bg` node lights while the pointer is
    /// over it or anything inside it, as CSS `:hover` does and as a
    /// `reveal_on_hover` anchor is hovered — so a row stays lit while the
    /// pointer crosses its checkbox, its field or its buttons. Filled at
    /// `begin_frame` every frame; it is as long as the tree is deep.
    hover_chain: Vec<Key>,
    /// The context menu this window has open, the keys the stock renderer
    /// gave its rows (so their clicks can be told from the app's), and
    /// what choosing one left for the host to do.
    menu: Option<crate::menu::Menu>,
    menu_revision: u64,
    /// A choice belongs to the gesture that opened the menu, even
    /// when it comes back from a native menu or popup window.
    menu_input: Option<DeferredInput>,
    /// A host can also open a menu for a target outside this tree.
    menu_requires_target: bool,
    /// A component may open a menu on a key from the previous frame
    /// while temporarily replacing the control with a placeholder.
    menu_opener: Option<fills::Placement>,
    /// The receiving control can belong to a child of the opener.
    menu_target: Option<fills::Placement>,
    menu_actions: Vec<crate::menu::MenuAction>,
    /// The editor that held focus when the menu opened, since the menu's
    /// own rows take focus from it — what Cut, Copy and Select All act on.
    menu_editor: Option<select_api::ControlTarget>,
    spelling_menu: Option<menu_api::SpellingMenu>,
    /// The node that held focus when the menu opened, whatever it was:
    /// where a `replay` row's chord goes once the menu is gone (backlog
    /// F151), since a key goes where the keyboard was.
    menu_focus: Option<select_api::ControlTarget>,
    /// Whether the host draws menus itself (`set_native_menus`).
    native_menus: bool,
    /// The host shows a menu that does not fit the window in a popup of
    /// its own, and says where each one goes before it is drawn
    /// (`set_menu_popups`).
    menu_popups: bool,
    /// Where the open menu is drawn: here, in the host's popup, or —
    /// under `menu_popups`, until the host has said — nowhere yet.
    menu_where: menu_api::MenuWhere,
    /// This core *is* such a window (`open_menu_popup`): what it shows
    /// and what it has to say back.
    menu_popup: Option<menu_api::MenuPopup>,
    /// The submenus open in the drawn context menu and in the drawn bar's
    /// open menu (backlog F128): retained, like `menu_bar_open`, because
    /// the frame cannot derive which row the pointer last rested on.
    menu_sub: menu_api::Submenus,
    menu_bar_sub: menu_api::Submenus,
    /// The application menu this frame has in force, and a count bumped
    /// whenever it changes, so a driver diffs against one integer rather
    /// than against a tree.
    /// `None` is a declaration nobody has made; an empty `MenuBar` is one
    /// that took the bar away.
    menu_bar: Option<crate::menu::MenuBar>,
    /// The first declaration displaced during a bounded build. An
    /// initially absent bar is a saved value too.
    prior_menu_bar: Option<Option<crate::menu::MenuBar>>,
    menu_bar_rev: u64,
    /// Who declared it, and so who hears the events its items post — the
    /// host, or the extension whose view declared the bar.
    menu_bar_origin: OriginId,
    /// A native bar has no node from which to recover its placement.
    menu_bar_instance: Option<fills::Placement>,
    /// Which of the drawn bar's menus is open, and the bar's root this
    /// frame — where a menu-bar event lands. Its titles and rows are known
    /// by their origin (`OriginId::MENU_BAR`), not by key.
    menu_bar_open: Option<usize>,
    menu_bar_open_root: Option<Key>,
    menu_bar_frame: Option<u64>,
    menu_bar_root: Option<Key>,
    /// Native widgets have no drawn root. Remember the last presented
    /// declaration site to expire queued picks across scope changes.
    native_bar_site: Option<Key>,
    last_native_bar_site: Option<Key>,
    /// The select fields this frame built, each with its menu's rows
    /// (`widgets::select`); a click on one opens that menu.
    selects: Vec<(Key, Vec<crate::menu::MenuItem>)>,
    /// Whether the platform owns the menu bar (`set_native_menu_bar`), in
    /// which case the drawn one draws nothing and the driver hands the
    /// declaration over instead.
    native_menu_bar: bool,
    /// Whether the host can show a definition panel
    /// (`set_lookup_available`).
    lookup_available: bool,
    /// The window's text selection outside an editor, and what the
    /// frame resolved it to: `sel_ords` numbers the text nodes of the
    /// selection's scope in emission order (`u32::MAX` for a node
    /// outside it), and `sel_ends` is the pair of ends in reading order,
    /// `None` when this frame builds neither end.
    selection: Option<crate::select::Selection>,
    /// The window's selection when it is in a `cells` grid instead of in
    /// text. One selection per window: starting either clears the other,
    /// which `Core::set_selection` / `set_cell_selection` enforce in one
    /// place each.
    cell_selection: Option<crate::select::CellSelection>,
    /// Whether a `selectionrange` ask is outstanding.
    awaiting_selection: bool,
    /// An outstanding paste request, queued or taken by the
    /// driver and not yet answered with a `Commit`. A
    /// second ask while one is out is dropped, so a view that asks every
    /// frame until the answer lands asks once.
    pending_paste: Option<select_api::PendingPaste>,
    /// The one file-dialog ask: queued, taken by the host,
    /// or none.
    file_ask: crate::dialog::FileAsk,
    /// The answer is drained even if the requesting component has gone.
    file_input: Option<select_api::PendingPicker>,
    /// The drag a press is running through a selection scope, if any: set
    /// on the press inside a scope, cleared on release. The counterpart of
    /// `EditStore::dragging` for text nobody is editing.
    select_dragging: Option<crate::select::SelectDrag>,
    /// Where the press that began the held drag — a caret drag or a
    /// drag-select — landed (viewport, logical), for as long as the
    /// pointer has stayed inside the click slop of it: until it leaves,
    /// the press is a click and places no live end, as an `on_drag`
    /// node's press reports no `move` (backlog F170, F173).
    press_slop: Option<Vec2>,
    /// The held drag — a caret drag or a drag-select — following its
    /// scroller: the pointer's last position, the scroller found for it,
    /// and what that scroller was at when the live end was last placed.
    /// Set with either drag, cleared with both.
    drag_follow: Option<follow::DragFollow>,
    /// The frame clock's reading at the last frame, for the edge drag's
    /// rate (`follow::follow_drag`); `None` before a clock is set.
    last_frame_time: Option<f64>,
    /// The fraction of a line the last delta over an `on_scroll` grid —
    /// a wheel notch or an edge step — did not cover, with the grid it
    /// was over: the next delta on the same grid adds to it.
    line_carry: Option<(Key, f32)>,
    /// The targets the scroll gesture under way latched, per axis.
    scroll_latch: gesture::ScrollLatch,
    scroll_frame: u64,
    /// Gesture and last drawn offset for scrolls awaiting layout or gliding.
    scrolling: FxHashMap<Key, (InputStamp, Vec2)>,
    /// Input being routed, and the input awaiting a caret reveal.
    active_input: InputStamp,
    caret_input: InputStamp,
    file_drag_frame: Option<u64>,
    /// The node the pinch under way latched (backlog F256).
    pinch_latch: gesture::PinchLatch,
    pinch_frame: u64,
    /// Whether a wheel's notch glides on a scroll container (ADR 0050).
    smooth_wheel: bool,
    wheel_acceleration: bool,
    max_wheel_acceleration: f32,
    /// The current burst of wheel notches on each input axis.
    wheel_turns: [Option<gesture::WheelTurn>; 2],
    /// How a held drag scrolls a container at its edge (ADR 0029,
    /// amended 2026-10-25), clamped.
    edge_feel: crate::edge_scroll::EdgeScrollFeel,
    /// The containers an app's own drag scrolled at their edge through
    /// [`Core::edge_scroll`] this frame or the last: each one's ramp, the
    /// clock it was last stepped at and the frame it was.
    edge_ramps: Vec<(Key, crate::edge_scroll::EdgeRamp, Option<f64>, u64)>,
    sel_ords: Vec<u32>,
    sel_ends: Option<crate::select::Ends>,
    /// Per-node innermost enclosing selection scope — the key of the
    /// nearest ancestor (or the node itself) declaring `selectable`, and
    /// `None` outside every scope. Filled only on a frame that declares
    /// one at all (`Tree::any_selectable`), so an app that never selects
    /// anything pays nothing for it.
    scopes: Vec<Option<Key>>,
    /// Per-node enclosing virtualised row index, filled beside `scopes`:
    /// what places an endpoint whose own node is no longer built.
    rows: Vec<Option<u64>>,
    /// The frame's modal scope: the tree range `[i, subtree_end(i))` of the
    /// last node declaring `modal`, and its key. Everything outside it is
    /// inert and out of the Tab ring. Recomputed by `finish_frame`.
    modal: Option<(usize, usize, Key)>,
    /// The modals declared by the last finished frame, in tree order, each
    /// with the focus it displaced: a modal that stops being declared gives
    /// that focus back.
    modal_focus: Vec<focus::ModalFocus>,
    /// Input that established the current focus, including a modal
    /// return or a virtual row reached on a later frame. Reattaching
    /// an on_focus handler does not start a new gesture.
    focus_input: DeferredInput,
    /// Per-node inherited opacity while a departing subtree is replayed
    /// (`depart`), reused across ghosts and frames.
    ghost_opacity: Vec<f32>,
    /// Per-node inherited clip and painted rect while a departing subtree
    /// is replayed: the clips its own clippers establish, since a ghost
    /// draws outside every clip its ancestors held (`depart`).
    ghost_clip: Vec<Clip>,
    /// The interned index of each of those, as `clip_ids` is for `clips`.
    ghost_clip_ids: Vec<ClipId>,
    // Shared across live and departing tables, one table at a time.
    rule_scratch: emit::RuleScratch,
    ghost_rect: Vec<Rect>,
    /// A view asked for one more frame (`request_frame`); cleared by
    /// `begin_frame`, reported through `animating`.
    frame_requested: bool,
    /// The earliest frame-clock time a view or a handler asked for a frame
    /// at (`request_frame_at`, backlog F135): kept until a frame is begun
    /// at or after it, and read by a driver through `next_frame_at` as a
    /// deadline to wake for rather than a frame to draw now.
    frame_due: Option<f64>,
    timers: Vec<timers::Timer>,
    timer_changes: Vec<timers::Change>,
    /// Exits named for a removal (`set_exit`, backlog F136), by key: read
    /// by the departures of the frame that finishes next, over the exit
    /// the kept frame declared, and cleared when it finishes.
    exits_named: rustc_hash::FxHashMap<Key, crate::enter::Enter>,
    /// Why frames run: the reasons, and — traced — who held an owed one
    /// and whether a frame changed anything (`runtime/cause.rs`).
    trace: cause::Trace,
    /// The focused editor's caret or terminal's cursor cell (logical,
    /// viewport coords) as of the last finish_frame — where drivers
    /// should anchor the OS IME window.
    ime_rect: Option<Rect>,
    /// A custom editor's caret as of the last frame: the `line` under the
    /// focused sink that declares `caret`, and the offset it declares.
    /// What the blink clock is armed on when no built-in
    /// editor is focused; `None` with nothing to blink.
    sink_caret: Option<(Key, u32)>,
    /// Whether that line declared its caret `caret_solid` — a block caret
    /// in a modal editor's normal mode: still the IME's anchor and the
    /// access tree's caret, but not a caret to blink, so `has_caret`
    /// leaves it out and an idle app draws no frame for it.
    sink_caret_solid: bool,
    /// Bumped whenever `sink_caret` changes between frames — the caret
    /// moved, or focus came to or left a custom editor — so the driver
    /// re-arms the blink solid, the way `EditStore::caret_stamp` does for
    /// the built-in editor. The two are summed in `caret_stamp`.
    sink_caret_stamp: u64,
    /// Events raised by the frame driver's own reports rather than by input
    /// — a changed viewport becoming a `resize`. Drained alongside the
    /// interaction's pending queue.
    pending: Vec<UiEvent>,
    /// The captures and recordings asked for since a driver last served
    /// them (ADR 0055): `capture_to`, `record_to`, `stop_recording`.
    capture_commands: Vec<crate::captures::CaptureCommand>,
    /// Whether any frame has begun yet: the first one establishes the
    /// viewport instead of resizing it.
    framed: bool,
    /// The OS settings the last frame was begun with. A driver pushes
    /// them into `env` whenever it learns of a change, and the difference
    /// between two frames is what becomes a `system` event — the same
    /// bookkeeping `viewport` does for `resize`.
    system_seen: SystemEnv,
    /// The session's `system_fonts_rev` the last frame was begun with; the
    /// difference is what becomes a `fonts` event.
    system_fonts_seen: u64,
    /// The session's `fonts_rev` the family tokens were last picked at
    /// (ADR 0049): a font loaded or the system's fonts rescanned since
    /// re-picks them at the next frame's start.
    families_picked_rev: u64,
    /// Includes animation-only outputs, which leave build generations intact.
    output_no: u64,
    /// Builds begun so far, used to age per-key stores.
    frame_no: u64,
    /// Geometry retained for queries and change notifications.
    layouts: FxHashMap<Key, LayoutRecord>,
    /// The data rows each `on_range` node last reported, and in which
    /// frame (ADR 0065).
    ranges: FxHashMap<Key, RangeRecord>,
    /// What each node with `when` entries matched, and each range's last
    /// answer, by key (ADR 0069): what the band and `query` read.
    rule_memo: FxHashMap<Key, when::RuleMemo>,
    /// Each lazy branch's last decision and the room it was taken from.
    lazy_memo: FxHashMap<Key, when::LazyMemo>,
    /// A lazy branch's decision disagreed with this frame's layout: the
    /// runner builds the frame again before it draws it (ADR 0069,
    /// decision 15), and `Core::rerun_owed` says so.
    rerun_owed: bool,
    /// Inside build_settled, where the driver cannot see the first
    /// pass if a lazy branch needs an immediate rebuild.
    build_pass: BuildPass,
    /// This build is that second one, so a second disagreement waits for
    /// the next frame and warns.
    in_rerun: bool,
    /// The branches this build opened through `lazy_open_as`, in order,
    /// and what the last finished layout decided for each such branch.
    lazy_hosted: Vec<Key>,
    lazy_hosted_choices: Vec<Option<bool>>,
    /// One-off announcements queued since the last drain (see
    /// [`Self::announce`]). The fourth of
    /// the four drained channels, and the same shape as the other three:
    /// the core appends, a driver drains, a headless test asserts on what
    /// it drained.
    announcements: Vec<crate::access::Announcement>,
    /// The last announcement's text, the frame it was queued on and the
    /// [`Self::events_answered`] reading then: the same text on two
    /// consecutive frames with no event handed to the app between them is
    /// what an unguarded `ui.announce(...)` in a view looks like, and
    /// `announcement-repeated` says so. The event count is what tells a
    /// window that redraws only on input apart from one shouting every
    /// frame — two Copy presses in a row are two consecutive frames there.
    last_announcement: Option<(String, u64, u64)>,
    /// How many times `handle_input` handed the app at least one event.
    events_answered: u64,
    /// The `reveal(key)`s waiting for a layout to resolve against, in the
    /// order asked: the next `finish_frame` scrolls each node's scrolling
    /// ancestor to show it, then clears them. Within one container the
    /// last ask wins; asks aimed at different containers all land.
    pending_reveal: Vec<Key>,
    /// `reveal_label` and `set_scroll_label` asks, with the origin and the
    /// fill that asked: resolved when the frame finishes, where a label named before
    /// its node is declared — later in the same build, or by the next
    /// frame — has a node to find.
    pending_reveal_labels: Vec<(String, crate::tree::OriginId, Key)>,
    /// The `on_focus` nodes the focus was last reported inside, outermost
    /// first, with each one's origin and tag — what `report_focus` diffs
    /// the focus against.
    focus_reported: Vec<(Key, crate::tree::OriginId, Value)>,
    pending_scroll_labels: Vec<(String, crate::tree::OriginId, Key, Vec2)>,
    /// Type-ahead inside a composite: the
    /// characters typed so far, and the frame clock reading of the last
    /// keystroke. The buffer is cleared at the start of the first frame,
    /// or the first keystroke, more than [`TYPE_AHEAD_SECS`] after it —
    /// the keystroke's against the clock its driver stamped before the
    /// input (backlog F139), since a parked window draws no frame in
    /// between. With no
    /// clock set `type_ahead_at` is None and every keystroke starts a
    /// fresh search, which is the useful half of type-ahead.
    type_ahead: String,
    type_ahead_at: Option<f64>,
    /// The window's "Tab moves focus" toggle (backlog C99): while on, a
    /// multiline editor whose Tab would type walks the focus ring instead,
    /// as one declared `tab_moves_focus` does. Ctrl+M (Ctrl+Shift+M on
    /// macOS) in such an editor flips it, Monaco's binding; it lasts as
    /// long as the window, and an app reads it to show a status label.
    tab_moves_focus: bool,
    /// The editor an Escape armed (backlog C99): its next Tab walks the
    /// ring rather than typing, CodeMirror's escape hatch. Any other key,
    /// and focus moving, disarms it.
    tab_armed: Option<Key>,
    /// A composite step to a row a windowed list or table has not built
    /// (ADR 0070, backlog C89): landed by the frame that builds it.
    composite_reach: Option<composites::Reach>,
    /// The node a press landed on when it put focus somewhere else — on
    /// the shell sink around it, or nowhere (ADR 0011, amended
    /// 2026-10-26): where Tab goes on from while focus is off the ring,
    /// as a browser's sequential navigation starts from the click.
    ring_from: Option<Key>,
    /// The composite a `typeahead` event asked (ADR 0070): what
    /// `answer_typeahead` accepts an answer for, once.
    typeahead_asked: Option<(Key, InputStamp)>,
    /// An answer `answer_typeahead` took while a view was building (backlog
    /// C104): the composite and the row, applied when the frame ends, as a
    /// reach is landed, against the tree that frame built.
    typeahead_answer: Option<(Key, u64, InputStamp)>,
    /// Where the focused composite item sat, read off the frame it was
    /// focused in (backlog C125): the composite, the item's place among
    /// its items (a table's row's among its rows), its data index in a
    /// windowed one, and its column. When the item vanishes, the frame
    /// without it lands focus on the item now at that place.
    focus_place: Option<composites::ItemPlace>,
    /// Where the focused node last stood in a frame that had it (backlog
    /// C136): its key, the key sinks around it, nearest first, and the
    /// composite holding it. When the node goes and nothing recovers it,
    /// focus moves to the nearest of those sinks the frame still has, or
    /// is dropped.
    focus_home: Option<focus::FocusHome>,
    /// What a build keeps for a frame built from its tree (backlog C138).
    reframe: reframe::Reframe,
    /// A `focus_item` asked for since the last frame's end (backlog C125):
    /// the composite and the item's index, landed when the frame ends.
    pending_item_focus: Option<(Key, u64, DeferredInput)>,
    /// The hover group of the focused node, read off the last frame's tree
    /// as a frame begins (backlog C106): what `group_focused` and
    /// `group_focus_visible` test a node's own group against.
    focus_group: Option<u64>,
    /// A primary press that clicked an `opens_on_press` node on the way
    /// down (backlog C108): that node and where the press landed, until the
    /// release, which a `menuItem` under it then clicks.
    press_opened: Option<(Key, Vec2)>,
    /// The nodes whose exit keeps their room, and the rooms kept for the
    /// departed ones while their ghosts play (backlog C110).
    rooms: Vec<rooms::Room>,
    /// The appearance each origin's `dark` / `light` conditions read in
    /// place of the palette's (backlog C113): an add-on that holds its own
    /// look light or dark — Kit's `settings.appearance` — says so, and its
    /// rules agree with its colours. Origins not named read the palette.
    rules_appearance: Vec<(OriginId, crate::env::Appearance)>,
    /// The platform `platform` conditions and `env.platform` read (backlog
    /// C116): the build's, unless a test set another
    /// (`Core::set_platform`).
    platform: crate::rules::Platform,
    /// The data row (and, in a table, the column) focus last held in each
    /// windowed composite, by its key (ADR 0070): where Tab enters it
    /// again, unless it declares `active_index`. Pruned to the composites
    /// the frame declares.
    composite_rows: FxHashMap<Key, (u64, usize)>,
    /// Reused by the composite walks (the ring, arrow motion), so a frame
    /// with composites in it pays one allocation rather than one each.
    items_scratch: Vec<usize>,
    /// A `focus_next` / `focus_prev` waiting for a frame to walk: `true`
    /// forward. The Tab ring is the finished tree's, and a request made
    /// while a frame is being built has no tree to walk yet (`begin_frame`
    /// cleared it), so the step is held until `finish_frame` — after the
    /// modal scope is resolved, which is what scopes the ring. Last writer
    /// wins, and an applied step beats a `set_focus` from the same frame.
    pending_focus_step: Option<(bool, DeferredInput)>,
    /// The focus region in effect — the key of the node whose subtree Tab
    /// walks — or `None` for the main ring (the tree minus every region).
    /// Follows focus: `set_focus` moves it to the region enclosing the
    /// focused node, a press settles it on the region under the pointer,
    /// and it is kept across a blur so Tab re-enters where the user was.
    region: Option<Key>,
    /// Whether a press settled `region` somewhere other than the focused
    /// node's own region — dead space in the dock, focus on the root sink
    /// the press bubbled to — so the region stops following that focus
    /// until it moves (decision 3's second sentence). Cleared by any
    /// `set_focus` that changes the focus.
    region_held: bool,
    /// The focus each region last held, main (`None`) included: what
    /// `focus_region` lands on when entering it again, and what main gets
    /// back when the region in effect stops being declared.
    region_focus: Vec<(Option<Key>, Option<Key>)>,
    /// A `focus_region` waiting for the frame to finish, for the reason
    /// `pending_focus_step` waits: the ring it enters is the finished
    /// tree's, and the caller may name a node the last frame did not have.
    /// Last writer wins.
    pending_region: Option<(RegionTarget, DeferredInput)>,
    /// First child error in each active Ui::try_components scope.
    pub(crate) component_errors: Vec<Option<String>>,
    /// Silent-misconfiguration detection; see `diag`.
    diag: Diagnostics,
    /// The access tree of the last finished frame, built on demand (see
    /// `access_tree`) and stamped with the frame it was built from.
    access: crate::access::AccessTree,
    access_built: u64,
    /// The hash of the inputs `self.access` was derived from, so a frame
    /// whose access-relevant state is unchanged keeps it. `None` when the last
    /// frame could not be hashed, which
    /// forces the next derivation.
    access_inputs: Option<u64>,
    access_groups: crate::access::EditorGroups,
    access_run_hashes: crate::access::RunHashes,
    /// How many times the access tree has actually been derived, as against
    /// asked for. Tests read it to tell a cache hit from a miss; nothing in
    /// the library acts on it.
    access_rebuilds: u64,
}

/// How long a type-ahead search buffer survives without a keystroke.
/// Aged at
/// the start of a frame, so a core with no clock never ages one.
const TYPE_AHEAD_SECS: f64 = 1.0;

/// One step along a list of `len` items from `at`, wrapping or clamping.
/// None = the step ran off the end of a list that clamps.
fn step(at: usize, delta: isize, len: usize, wrap: bool) -> Option<usize> {
    let n = len as isize;
    let p = at as isize + delta;
    if (0..n).contains(&p) {
        return Some(p as usize);
    }
    wrap.then(|| (((p % n) + n) % n) as usize)
}

/// What a frame left owed, by kind: [`Core::owed`]. `any()` is what
/// [`Core::animating`] answers; `beyond_cycles()` is the same with a
/// keyframe cycle — which never ends — left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Owed {
    /// A finite transition — a leg or a spring — still mid-flight.
    pub transition: bool,
    /// A keyframe cycle running; it always is, while its node is drawn.
    pub cycle: bool,
    /// An exit animation (a ghost) still departing.
    pub depart: bool,
    /// A frame a view asked for: `request_frame`, or an `animate` row —
    /// or one the session's fonts ask for, moved under the text this
    /// window shaped through another window (a new fallback list, a
    /// rescan).
    pub requested: bool,
    /// A held drag scrolling its container.
    pub autoscroll: bool,
    /// A scroll container easing a programmatic offset change — a
    /// `reveal` or a `set_scroll` on a container with a `transition`.
    pub scroll: bool,
}

impl Owed {
    /// Anything at all: the driver's reading.
    pub fn any(self) -> bool {
        self.transition
            || self.cycle
            || self.depart
            || self.requested
            || self.autoscroll
            || self.scroll
    }

    /// Anything but a cycle: what a test waits on when the view has a
    /// cycle that will never let `any()` clear. An eased scroll is a
    /// finite leg like a transition, so it is in.
    pub fn beyond_cycles(self) -> bool {
        self.transition || self.depart || self.requested || self.autoscroll || self.scroll
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BuildPass {
    Single,
    First,
    Retry,
}

/// Layout can run twice before presentation. A pending first pass
/// must not become the baseline for its own replacement.
#[derive(Clone, Copy, Debug, Default)]
struct Report<T> {
    prior: Option<T>,
    current: Option<T>,
}

impl<T: Copy + PartialEq> Report<T> {
    fn new(previous: Option<Self>, current: Option<T>) -> Self {
        Self {
            prior: previous.and_then(|r| r.current),
            current,
        }
    }

    fn changed(self) -> bool {
        self.current != self.prior
    }

    fn retry(&mut self) {
        self.current = self.prior;
    }
}

struct RangeRecord {
    owner: Option<Placement>,
    reported: Report<(u64, u64)>,
    seen: u64,
}

struct LayoutRecord {
    owner: Option<Placement>,
    rect: Rect,
    seen: u64,
    /// A new listener must receive its first event even if a query
    /// already kept the same rect for this key.
    reported: Report<Rect>,
}

impl Core {
    /// A lazy retry can restore a node absent from its provisional
    /// pass. Its last presented report then predates that pass by one.
    fn report_is_recent(&self, seen: u64) -> bool {
        self.frame_no - seen <= 1 + u64::from(self.build_pass == BuildPass::Retry)
    }

    /// This window's palette, as of this frame.
    /// Resolved from [`Core::theme_source`] and `env.system` at the start
    /// of every frame, so it is already right by the time a view runs.
    ///
    /// Frame-stable on purpose: every widget in one frame paints from the
    /// same palette, whatever the driver does to `env` while the view
    /// runs. A host that writes `env.system` *directly* and wants the new
    /// answer before its next frame calls [`Core::refresh_theme`]; every
    /// env setter a binding exposes already does.
    ///
    /// Read inside a fill being kept (ADR 0045), the palette is one of
    /// the facts the replay is checked against: a fill that drew from it
    /// runs again when it changes (backlog F155).
    pub fn theme(&self) -> &Theme {
        self.note_read_once(replay::ONCE_THEME, || replay::Read::Theme(self.theme_gen));
        &self.theme
    }

    /// Re-resolve the palette from `env.system` now, rather than at the
    /// start of the next frame. What an env setter calls after writing.
    pub fn refresh_theme(&mut self) {
        let theme = self.theme_source.resolve(&self.env.system);
        if theme != self.theme {
            self.theme = theme;
            self.theme_gen += 1;
        }
    }

    /// Writes what the user set in the OS and re-resolves the palette from
    /// it, so a host that pushes the appearance and reads the theme back
    /// before its next frame sees the answer. The one door for
    /// a binding's env setter: writing `env.system` by hand and forgetting
    /// the refresh was a decision each of them had to remember.
    pub fn set_system(&mut self, system: SystemEnv) {
        self.env.system = system;
        self.refresh_theme();
    }

    /// The env reading's inputs (`schema::ENV_FIELDS`): the stored env and
    /// the frame's own facts — viewport, scale, focus — that ride in the
    /// same reading.
    pub fn env_facts(&self) -> crate::schema::EnvFacts {
        let facts = self.env_facts_raw();
        // A fill being kept read the frame's facts (ADR 0045).
        self.note_read(|| replay::Read::Env(facts));
        facts
    }

    pub(crate) fn env_facts_raw(&self) -> crate::schema::EnvFacts {
        crate::schema::EnvFacts {
            env: self.env,
            // The frame's viewport, as its `ENV_FIELDS` row says: what the
            // dock leaves, not the window it was begun with (backlog F43
            // — this read `self.viewport`, and an app under `KUI_DEVTOOLS`
            // sized its tiers to a window it did not have).
            viewport: self.viewport(),
            scale: self.scale,
            focus: self.focus(),
            focus_visible: self.focus_visible(),
            region: self.region(),
            tab_moves_focus: self.tab_moves_focus,
            // Read raw, not through the noting doors: the reading carries
            // both for a binding to hand out, and a kept fill compares the
            // reading less these two (`replay::env_same`); a view that
            // wants them counted reads `Ui::caret_visible` / `Ui::now`.
            caret_visible: self.edit.blink_visible(),
            now: self.anim.time().unwrap_or(0.0),
            platform: self.platform,
        }
    }

    /// Whether anyone actually *chose* the accent — the OS reported one,
    /// or the app set or pinned one — as opposed to the palette falling
    /// back to kui's own blue.
    ///
    /// The question the `accent` row asks before it repaints anything:
    /// that row has always meant "the accent colour where there is one,
    /// the `bg` I declared where there is not", so a view can name its
    /// own fallback and a host that knows nothing changes nothing. The
    /// theme widened *where* the accent comes from without widening
    /// *whether* there is one.
    pub fn has_accent(&self) -> bool {
        let chosen = self.has_accent_raw();
        self.note_read_once(replay::ONCE_ACCENT, || replay::Read::Accent(chosen));
        chosen
    }

    /// [`Self::has_accent`], not noted for a kept fill.
    pub(crate) fn has_accent_raw(&self) -> bool {
        match self.theme_source {
            ThemeSource::Derived => self.env.system.accent.is_some(),
            ThemeSource::DerivedWithAccent(_)
            | ThemeSource::Pinned(_)
            | ThemeSource::Pair { .. } => true,
        }
    }

    /// Where the palette comes from. [`ThemeSource::Derived`] by default.
    pub fn theme_source(&self) -> ThemeSource {
        self.theme_source
    }

    /// Change where the palette comes from. Takes effect on the next
    /// frame, and immediately for anything reading [`Core::theme`] after
    /// this call, so a host may set it before its first frame or in a
    /// handler and get the same answer either way.
    pub fn set_theme_source(&mut self, source: ThemeSource) {
        self.theme_source = source;
        self.refresh_theme();
    }

    /// Pin a palette: this exact [`Theme`], following neither the OS's
    /// appearance nor its accent. Shorthand for
    /// [`ThemeSource::Pinned`].
    pub fn set_theme(&mut self, theme: Theme) {
        self.set_theme_source(ThemeSource::Pinned(theme));
    }

    /// One palette for each appearance, picked from `env.system` every
    /// frame (ADR 0061): a skin's or a brand's light and dark halves,
    /// followed through the OS's changes with nothing more from the app.
    /// Shorthand for [`ThemeSource::Pair`].
    pub fn set_theme_pair(&mut self, light: Theme, dark: Theme) {
        self.set_theme_source(ThemeSource::Pair { light, dark });
    }

    /// Keep following the OS's light/dark, but paint this accent instead
    /// of the OS's. Shorthand for [`ThemeSource::DerivedWithAccent`], and
    /// what an app with a brand colour wants.
    pub fn set_accent(&mut self, accent: Color) {
        self.set_theme_source(ThemeSource::DerivedWithAccent(accent));
    }

    /// Go back to following the OS for both — the default.
    pub fn derive_theme(&mut self) {
        self.set_theme_source(ThemeSource::Derived);
    }

    /// The sizes the built-in controls are built from — the palette's other
    /// axis ([`crate::metrics`]). [`Metrics::default`](crate::metrics::Metrics::default) until
    /// the app sets one; nothing in the OS is followed. Noted for a fill
    /// being kept, as [`Self::theme`] is.
    pub fn metrics(&self) -> &crate::metrics::Metrics {
        self.note_read_once(replay::ONCE_METRICS, || {
            replay::Read::Metrics(self.metrics_gen)
        });
        &self.metrics
    }

    /// Declare the tokens the running origin references by name:
    /// the host's outside a
    /// fill, the filling extension's inside one. Replaces that origin's
    /// table whole, so an app whose lengths change with a viewport tier
    /// declares again on `resize`. A name a role owns is dropped with a
    /// `reserved-token` warning, once per name. A derived token whose
    /// source did not resolve is dropped with `unknown-token`, naming both.
    pub fn set_tokens(&mut self, mut tokens: crate::tokens::Tokens) {
        for name in tokens.reserved() {
            let message = if crate::tokens::is_role(name) {
                format!(
                    "`{name}` is a theme, metrics or number role, so the token is dropped: \
                     `${name}` always means the role's value, and an app does not shadow one"
                )
            } else {
                format!(
                    "`{name}` is a stock family, so the family token is dropped: `family` \
                     already spells it bare, and `${name}` would be a second name for it"
                )
            };
            let w = Warning {
                code: crate::diag::RESERVED_TOKEN,
                key: Key::ROOT.str(crate::diag::RESERVED_TOKEN).str(name),
                message,
            };
            self.diag.raise(w);
        }
        // A derived token whose source did not resolve (ADR 0028) is
        // dropped the same way, and the warning names both ends: the
        // token that is gone and the name that was not there for it.
        for u in tokens.unresolved() {
            let w = Warning {
                code: crate::diag::UNKNOWN_TOKEN,
                key: Key::ROOT.str(crate::diag::UNKNOWN_TOKEN).str(&u.token),
                message: format!(
                    "`${}` is dropped: it derives from `${}`, which is no colour token \n                     declared before it and no theme role",
                    u.token, u.source
                ),
            };
            self.diag.raise(w);
        }
        // The previous table's picks stand while the fonts they were made
        // against have not moved; a move re-picks every table at the next
        // frame's start anyway (`repick_families`).
        let prev = (self.session.state().fonts_rev == self.families_picked_rev)
            .then(|| self.tokens.get(&self.origin))
            .flatten();
        let missed = tokens.pick_families_over(prev, |n| self.session.register_family(n));
        self.warn_unpicked_families(missed);
        let shares = tokens.is_exported()
            || self
                .tokens
                .get(&self.origin)
                .is_some_and(|t| t.is_exported());
        self.tokens.insert(self.origin, tokens);
        if shares {
            self.share_tokens();
        }
        self.tokens_rev += 1;
    }

    /// Rebuilds the exported tables every lookup falls back to.
    fn share_tokens(&mut self) {
        let mut shared: Vec<_> = self
            .tokens
            .iter()
            .filter(|(o, t)| **o != OriginId::HOST && t.is_exported())
            .collect();
        shared.sort_by_key(|(o, _)| o.0);
        self.exported_tokens = shared.into_iter().map(|(_, t)| t.clone()).collect();
    }

    /// The token tables' revision: moves whenever one is declared or
    /// re-picked, so a binding mirroring them knows when to read again.
    pub fn tokens_rev(&self) -> u64 {
        self.tokens_rev
    }

    /// Re-picks every origin's family tokens when the session's fonts
    /// moved since they were picked: a family loaded or installed since
    /// can now win a list it lost (ADR 0049). Once a frame, at its start;
    /// a revision check when nothing moved.
    fn repick_families(&mut self) {
        let rev = self.session.state().fonts_rev;
        if rev == self.families_picked_rev {
            return;
        }
        let mut missed = Vec::new();
        for tokens in self.tokens.values_mut() {
            missed.extend(tokens.pick_families(|n| self.session.register_family(n)));
        }
        if !self.exported_tokens.is_empty() {
            self.share_tokens();
        }
        self.tokens_rev += 1;
        self.warn_unpicked_families(missed);
        // A pick that registered a family moved the revision itself; the
        // one read after the picks is what they are of.
        self.families_picked_rev = self.session.state().fonts_rev;
    }

    /// `unknown-family` for each family token whose list matched nothing,
    /// once per token: the text naming it shapes as sans.
    fn warn_unpicked_families(&mut self, missed: Vec<(String, Vec<String>)>) {
        for (name, names) in missed {
            self.diag.raise(Warning {
                code: crate::diag::UNKNOWN_FAMILY,
                key: Key::ROOT
                    .str(crate::diag::UNKNOWN_FAMILY)
                    .str("$")
                    .str(&name),
                message: format!(
                    "the family token `${name}` lists {names:?}, and none is a stock family or \
                     an installed or loaded one, so a text naming it shapes as sans; \
                     `systemFonts()` lists the names there are"
                ),
            });
        }
    }

    /// Whether `origin` has declared a table — what an extension asks
    /// before declaring the one it was loaded with, so a per-frame `view`
    /// declares once.
    pub fn tokens_declared(&self, origin: OriginId) -> bool {
        self.tokens.contains_key(&origin)
    }

    /// Adds a loaded DTCG file's tokens (ADR 0062) to the running
    /// origin's own table — a brand on top of what the app declared, a
    /// name it shares replaced — and raises `dtcg-skipped` for each token
    /// the load skipped or changed.
    pub fn add_dtcg(&mut self, loaded: &crate::dtcg::Dtcg) {
        use crate::dtcg::DtcgValue;
        let mut t = self.tokens().cloned().unwrap_or_default();
        for n in &loaded.names {
            t = match &n.value {
                DtcgValue::Color { light, dark } if light == dark => t.color(&n.name, *light),
                DtcgValue::Color { light, dark } => t.color_themed(&n.name, *light, *dark),
                DtcgValue::Length(px) => t.length(&n.name, *px),
                DtcgValue::Family(list) => t.family(&n.name, list.clone()),
            };
        }
        self.set_tokens(t);
        for w in &loaded.warnings {
            self.diag
                .raise(crate::diag::dtcg_skipped(&w.path, &w.message));
        }
    }

    /// The running origin's own table, if it declared one.
    pub fn tokens(&self) -> Option<&crate::tokens::Tokens> {
        self.tokens.get(&self.origin)
    }

    /// What a `$name` in a prop resolves to this frame: the running
    /// origin's table over the host's, the theme's and metrics' roles in
    /// front of both. What every binding lowers a reference through.
    ///
    /// A lookup can answer a theme or metrics role, and a binding bakes
    /// what it answers into the spec, so a fill being kept that looks a
    /// name up has read both (ADR 0045, backlog F155) — and the token
    /// tables themselves, which an origin may declare anew.
    pub fn token_lookup(&self) -> crate::tokens::TokenLookup<'_> {
        self.note_read_once(replay::ONCE_THEME, || replay::Read::Theme(self.theme_gen));
        self.note_read_once(replay::ONCE_METRICS, || {
            replay::Read::Metrics(self.metrics_gen)
        });
        self.note_read_once(replay::ONCE_TOKENS, || {
            replay::Read::Tokens(self.tokens_rev)
        });
        let own = self.tokens.get(&self.origin);
        let host = if self.origin == OriginId::HOST {
            None
        } else {
            self.tokens.get(&OriginId::HOST)
        };
        crate::tokens::TokenLookup {
            own,
            host,
            shared: &self.exported_tokens,
            theme: &self.theme,
            metrics: &self.metrics,
            session: Some(&self.session),
        }
    }

    /// A binding lowered a `family` that names nothing installed or
    /// loaded: raise `unknown-family`, once per name. The text
    /// shapes as sans, which is what the message says.
    pub fn warn_unknown_family(&mut self, name: &str) {
        self.diag.raise(Warning {
            code: crate::diag::UNKNOWN_FAMILY,
            key: Key::ROOT.str(crate::diag::UNKNOWN_FAMILY).str(name),
            message: format!(
                "`family` named {name:?}, and no installed or loaded font family has that name, \
                 so the text shapes as sans; `systemFonts()` lists the names there are, and \
                 `sans`, `serif` and `mono` are kui's own"
            ),
        });
        // A family a sibling prop registered in the same parse is listed
        // by the next frame's sync; nothing to do here.
    }

    /// A binding lowered a reference that did not resolve: raise
    /// `unknown-token`, once per name, saying which slot asked. The slot
    /// keeps its default, which is what the message says.
    pub fn warn_unknown_token(&mut self, err: &crate::tokens::TokenError) {
        let name = match err {
            crate::tokens::TokenError::Unknown(n)
            | crate::tokens::TokenError::Kind { name: n, .. } => n,
        };
        let w = Warning {
            code: crate::diag::UNKNOWN_TOKEN,
            key: Key::ROOT.str(crate::diag::UNKNOWN_TOKEN).str(name),
            message: err.to_string(),
        };
        self.diag.raise(w);
    }

    /// Makes `metrics` the frame's: every built-in control from the next node
    /// on is built from it, and `ui.metrics()` reads it back. Logical px,
    /// before `env.scale`; a density is the app's to choose
    /// (`Metrics::compact`, `Metrics::scaled`).
    ///
    /// `titlebar_h` is the platform's row: left at the stock number (the
    /// platform's caption height, which every stock set carries), it is
    /// the height the driver opened this window's strip at
    /// ([`Core::set_platform_titlebar_h`]), so an app that sets a density
    /// keeps the titlebar its launcher asked for. Any other number is the
    /// app's and stands.
    pub fn set_metrics(&mut self, metrics: crate::metrics::Metrics) {
        let mut metrics = metrics;
        if metrics.titlebar_h == crate::metrics::Metrics::comfortable().titlebar_h {
            metrics.titlebar_h = self.platform_titlebar_h();
        }
        if metrics != self.metrics {
            self.metrics = metrics;
            self.metrics_gen += 1;
        }
    }

    /// What the platform's caption height is for this window: `h` for a
    /// strip the driver knows is another height (backlog W22) — the
    /// runner's `Launcher::titlebar` under custom chrome off macOS, the
    /// titlebar it measured under macOS custom chrome — `None` for the
    /// platform's own. The `titlebar_h` metric follows it
    /// while it is at the stock number, now and through every later
    /// [`Core::set_metrics`]; an app that set a number of its own keeps
    /// it. A driver's call, made before the first frame.
    pub fn set_platform_titlebar_h(&mut self, h: Option<f32>) {
        let stock = self.metrics.titlebar_h == self.platform_titlebar_h();
        self.platform_titlebar_h = h.filter(|h| h.is_finite() && *h > 0.0);
        if stock {
            self.metrics.titlebar_h = self.platform_titlebar_h();
        }
    }

    /// The titlebar height that stands for "the platform's" in this
    /// window: the driver's, or the caption height of the platform the
    /// core says it runs on ([`Core::platform`], backlog F220).
    pub(crate) fn platform_titlebar_h(&self) -> f32 {
        self.platform_titlebar_h
            .unwrap_or(crate::metrics::caption_h(self.platform))
    }

    /// A core with a portable session and its own fallback font. A native
    /// host can use `kui_native::system::new_core` for installed fonts.
    pub fn new() -> Self {
        Self::new_in(&Session::new())
    }

    /// A core joining an existing session: it draws with the same fonts,
    /// images, sounds and shaping caches as every other core constructed
    /// against `session`, and plays through the same audio device.
    /// Everything else — tree, focus, scroll, viewport, and the glyph
    /// atlas, which `output` hands out beside the list it was drawn for
    /// (ADR 0004 step 1) — is this window's alone.
    pub fn new_in(session: &Session) -> Self {
        let (platform, perf_host) = {
            let state = session.state();
            (state.platform, state.perf_host.clone())
        };
        let mut core = Self {
            session: session.clone(),
            text: TextSystem::new(crate::text::hints_at(1.0, platform)),
            cells: crate::cells::CellStore::new(),
            atlas: GlyphAtlas::new(),
            resources: SharedResources::new(session),
            audio: SharedAudio::new(session),
            font_names: FxHashMap::default(),
            fonts_rev: u64::MAX,
            weights_rev: 0,
            images_rev: 0,
            interaction: Interaction::default(),
            scroll: ScrollStore::default(),
            edit: EditStore::default(),
            anim: AnimStore::default(),
            depart: DepartStore::default(),
            stats: FrameStats::default(),
            env: Env::default(),
            display_names: Vec::new(),
            theme_source: ThemeSource::Derived,
            theme: Theme::default(),
            theme_gen: 0,
            tokens: Default::default(),
            exported_tokens: Vec::new(),
            tokens_rev: 0,
            metrics: crate::metrics::Metrics {
                titlebar_h: crate::metrics::caption_h(platform),
                ..Default::default()
            },
            metrics_gen: 0,
            platform_titlebar_h: None,
            window_title: None,
            perf: perf::Recorder::with_host(perf_host),
            window_events: None,
            window_events_seen: None,
            window_events_origin: OriginId::HOST,
            window_events_seen_origin: OriginId::HOST,
            finished_any: false,
            always_on_top: false,
            secure_input: false,
            option_as_alt: crate::input::OptionAsAlt::None,
            ime_off: false,
            focus: None,
            focus_visible: false,
            declared_focus: Vec::new(),
            declared_focus_last: Vec::new(),
            autofocus: Vec::new(),
            autofocus_last: Vec::new(),
            focus_asked: false,
            key_labels: LabelIndex::default(),
            key_labels_last: LabelIndex::default(),
            label_misses: Vec::new(),
            recording: None,
            suspended: Vec::new(),
            keep_next: None,
            kept_instances: Default::default(),
            layout_reuse: Default::default(),
            paint_cache_on: false,
            replay_storage_pending: false,
            fill_frames: Vec::new(),
            placements: Vec::new(),
            fill_inputs: Vec::new(),
            retry_focus: Vec::new(),
            building_memo: None,
            retry_from: usize::MAX,
            retry_memos: Default::default(),
            retry_picker: None,
            retry_paste: None,
            overridden_focus: Vec::new(),
            previous_placements: Default::default(),
            deliveries: Default::default(),
            placing_slot: None,
            ns_depth: usize::MAX,
            ns_key: Key::ROOT,
            label_ns: Key::ROOT,
            dt_app: None,
            dt_dock: None,
            dt_window: false,
            layout_misses: Default::default(),
            dt_theme: None,
            dt_menus: None,
            dt_built: None,
            dt_tabs: Vec::new(),
            dt_area: Rect::new(0.0, 0.0, 0.0, 0.0),
            building: false,
            declared_windows: Vec::new(),
            declared_windows_last: Vec::new(),
            keys_held: Vec::new(),
            pressed_mods: None,
            repeated_key: None,
            input_mods: KeyMods::NONE,
            access: Default::default(),
            access_built: 0,
            access_inputs: None,
            access_groups: Default::default(),
            access_run_hashes: Default::default(),
            access_rebuilds: 0,
            tree: Tree::new(),
            inspect: false,
            dt_inspect: false,
            inspected: Vec::new(),
            prev_tree: Tree::new(),
            lines: Default::default(),
            paths: Default::default(),
            path_motion: Default::default(),
            path_parsed: Default::default(),
            path_textures: crate::path::PathTextures::new(session.clone()),
            svgs: Default::default(),
            output_read: true,
            fragments: Default::default(),
            stock_polygon: None,
            hit_shapes: Default::default(),
            blockers: Vec::new(),
            host_asked: Default::default(),
            record_blockers: false,
            blockers_live: false,
            hit_viewport: Size::new(0., 0.),
            no_system_fonts: session.state().system.last_resort,
            display: DisplayList::default(),
            viewport: Size::ZERO,
            safe_area: crate::Edges::default(),
            scale: 1.0,
            stack: Vec::new(),
            counters: Vec::new(),
            origin: OriginId::HOST,
            clips: Vec::new(),
            clip_ids: Vec::new(),
            opacity: Vec::new(),
            opacity_groups: false,
            compact_sprites: false,
            paint_audit: None,
            audit_spans: None,
            groups: Vec::new(),
            group_spans: Vec::new(),
            float_root: Vec::new(),
            float_stack: Vec::new(),
            float_groups: Vec::new(),
            hints: Vec::new(),
            floated_hint: crate::tree::NIL,
            reveal_pointer: Vec::new(),
            reveal_focus: Vec::new(),
            hover_chain: Vec::new(),
            menu: None,
            menu_revision: 0,
            menu_input: None,
            menu_requires_target: false,
            menu_opener: None,
            menu_target: None,
            menu_actions: Vec::new(),
            menu_editor: None,
            spelling_menu: None,
            menu_focus: None,
            native_menus: false,
            menu_popups: false,
            menu_where: Default::default(),
            menu_popup: None,
            menu_sub: Default::default(),
            menu_bar_sub: Default::default(),
            menu_bar: None,
            prior_menu_bar: None,
            menu_bar_rev: 0,
            menu_bar_origin: OriginId::HOST,
            menu_bar_instance: None,
            menu_bar_open: None,
            menu_bar_open_root: None,
            menu_bar_frame: None,
            menu_bar_root: None,
            native_bar_site: None,
            last_native_bar_site: None,
            selects: Vec::new(),
            native_menu_bar: false,
            lookup_available: false,
            selection: None,
            cell_selection: None,
            awaiting_selection: false,
            pending_paste: None,
            file_ask: Default::default(),
            file_input: None,
            select_dragging: None,
            press_slop: None,
            drag_follow: None,
            last_frame_time: None,
            line_carry: None,
            scroll_latch: Default::default(),
            scroll_frame: 0,
            scrolling: FxHashMap::default(),
            active_input: InputStamp::default(),
            caret_input: InputStamp::default(),
            file_drag_frame: None,
            pinch_latch: Default::default(),
            pinch_frame: 0,
            smooth_wheel: true,
            wheel_acceleration: false,
            max_wheel_acceleration: 2.0,
            wheel_turns: [None; 2],
            edge_feel: crate::edge_scroll::EdgeScrollFeel::STANDARD,
            edge_ramps: Vec::new(),
            sel_ords: Vec::new(),
            sel_ends: None,
            scopes: Vec::new(),
            rows: Vec::new(),
            modal: None,
            modal_focus: Vec::new(),
            focus_input: DeferredInput::default(),
            type_ahead: String::new(),
            type_ahead_at: None,
            tab_moves_focus: false,
            tab_armed: None,
            composite_reach: None,
            ring_from: None,
            typeahead_asked: None,
            typeahead_answer: None,
            focus_place: None,
            focus_home: None,
            reframe: Default::default(),
            pending_item_focus: None,
            focus_group: None,
            press_opened: None,
            rooms: Vec::new(),
            rules_appearance: Vec::new(),
            platform,
            composite_rows: FxHashMap::default(),
            items_scratch: Vec::new(),
            ghost_opacity: Vec::new(),
            ghost_clip: Vec::new(),
            ghost_clip_ids: Vec::new(),
            rule_scratch: Default::default(),
            ghost_rect: Vec::new(),
            frame_requested: false,
            frame_due: None,
            timers: Vec::new(),
            timer_changes: Vec::new(),
            exits_named: Default::default(),
            trace: cause::Trace::default(),
            pending_reveal: Vec::new(),
            pending_reveal_labels: Vec::new(),
            focus_reported: Vec::new(),
            pending_scroll_labels: Vec::new(),
            pending_focus_step: None,
            region: None,
            region_held: false,
            region_focus: Vec::new(),
            pending_region: None,
            ime_rect: None,
            sink_caret: None,
            sink_caret_solid: false,
            sink_caret_stamp: 0,
            pending: Vec::new(),
            capture_commands: Vec::new(),
            framed: false,
            system_seen: SystemEnv::default(),
            system_fonts_seen: 0,
            families_picked_rev: 0,
            output_no: 0,
            frame_no: 0,
            layouts: FxHashMap::default(),
            ranges: FxHashMap::default(),
            rule_memo: FxHashMap::default(),
            lazy_memo: FxHashMap::default(),
            rerun_owed: false,
            build_pass: BuildPass::Single,
            in_rerun: false,
            lazy_hosted: Vec::new(),
            lazy_hosted_choices: Vec::new(),
            announcements: Vec::new(),
            last_announcement: None,
            events_answered: 0,
            component_errors: Vec::new(),
            diag: Diagnostics::default(),
        };
        core.sync_font_names();
        core
    }

    // -- Measurement ----------------------------------------------------
    // The layout engine measures text every frame; these hand the same
    // numbers to the view, so it never re-derives them by hand.

    /// Measures `content` in `style` without adding a node: its unwrapped
    /// size, or with `max_w` (logical px) its size once wrapped to that
    /// width — what layout would give a text node with that content and
    /// style, `wrap` / `max_lines` / `ellipsis` included. Logical px at
    /// the scale of the current or last frame (1 before any frame).
    /// Shapes through the text cache, so measuring a string and then
    /// drawing it shapes once.
    pub fn measure_text(
        &mut self,
        content: &str,
        style: &TextStyle,
        max_w: Option<f32>,
    ) -> TextMetrics {
        self.query_text(|text, sess| {
            text.measure(content, style, &sess.resources, &mut sess.fonts, max_w)
        })
    }

    fn query_text<T>(
        &mut self,
        query: impl FnOnce(&mut TextSystem, &mut crate::session::SessionState) -> T,
    ) -> T {
        // A measurement-only host may never start a frame. It can advance
        // its cache immediately because it has no displayed text to keep.
        if !self.framed {
            self.sync_weights();
        }
        self.note_read(|| replay::Read::Measure(self.text_rev()));
        let sess = &mut *self.session.state();
        if sess.weights_rev == self.weights_rev {
            query(&mut self.text, sess)
        } else {
            // Keep the current frame and its pending redraw intact. The
            // next begin_frame will synchronize all of the window's caches.
            query(&mut self.text.fresh_for_query(), sess)
        }
    }

    /// `measure_text` for a rich-text paragraph.
    pub fn measure_rich_text(
        &mut self,
        spans: &[Span<'_>],
        base: &TextStyle,
        max_w: Option<f32>,
    ) -> TextMetrics {
        self.query_text(|text, sess| {
            text.measure_rich(spans, base, &sess.resources, &mut sess.fonts, max_w)
        })
    }

    /// Where byte `byte` of `content` in `style` lands, wrapped at `max_w`
    /// (logical px; unwrapped without one), without a node: the rect
    /// [`Self::caret_rect`] would answer for a text node with that content
    /// and style laid out at that width — zero wide, one line tall — but
    /// from the text's own top-left rather than the viewport's. A caret
    /// placed on the frame its text is new, before any node has drawn it,
    /// lands on the visual line layout will put the byte on, not on the
    /// old text's rows. `byte` past the content is the end. Shapes through
    /// the text cache, as `measure_text` does, so asking and then drawing
    /// the same text shapes once.
    pub fn caret_in_text(
        &mut self,
        content: &str,
        style: &TextStyle,
        max_w: Option<f32>,
        byte: usize,
    ) -> Option<Rect> {
        self.query_text(|text, sess| {
            text.caret_in(
                content,
                style,
                &sess.resources,
                &mut sess.fonts,
                max_w,
                byte,
            )
        })
    }

    /// `caret_in_text` for a rich-text paragraph: each span in its own
    /// face, the flow wrapped across them as `rich_text` wraps it.
    pub fn caret_in_rich_text(
        &mut self,
        spans: &[Span<'_>],
        base: &TextStyle,
        max_w: Option<f32>,
        byte: usize,
    ) -> Option<Rect> {
        self.query_text(|text, sess| {
            text.caret_in_rich(spans, base, &sess.resources, &mut sess.fonts, max_w, byte)
        })
    }

    /// Where a point lands in the text node `key` drew: a byte offset into
    /// its content and the visual row within that node — counted across
    /// every run the key covers by where the rows sit, so a `line` row of
    /// inline runs is one row and a wrapped run as many as it wrapped to;
    /// not the ordinal `line` node a pointer event names
    /// — or `None` for a key that is not a text node or was not drawn.
    /// A `role="none"` subtree under the key (a gutter) is
    /// not its text, as the access tree reads it. `point` is logical
    /// viewport px — the `x`/`y` a click or drag event carries — so a
    /// custom editor turns the event into a caret position with one call
    /// instead of measuring prefixes or assuming a cell width. Answered
    /// from the frame that finished: between frames that is the layout the
    /// pointer was over, and during a build it is the last one, since the
    /// node being declared has no layout yet. A wrapped node answers in
    /// the width it was drawn at.
    pub fn text_hit(&self, key: Key, point: Vec2) -> Option<TextHit> {
        let hit = self.text_hit_raw(key, point);
        self.note_measurement(replay::Read::TextHit(key, point, hit));
        hit
    }

    /// Whether the text under `key` — its own, or any inside it — was cut
    /// short where it was laid out: a text under a line budget (`ellipsis`,
    /// `max_lines`) that ended in its ellipsis or dropped lines past the
    /// budget. Answered from the frame that finished during a build, as
    /// `text_hit` is: what a built-in toggle reads to float its whole label
    /// as a hint (backlog F184). False for a key that drew no text.
    pub fn text_cut(&self, key: Key) -> bool {
        let cut = self.text.cut(key, self.building);
        self.note_measurement(replay::Read::TextCut(key, cut));
        cut
    }

    pub(crate) fn text_hit_raw(&self, key: Key, point: Vec2) -> Option<TextHit> {
        // The host's point is its own viewport's; the turns, like the
        // text, are the window's, so the shift comes first.
        self.text.hit_at(
            key,
            self.unturned(key, point.plus(self.dt_shift())),
            self.building,
        )
    }

    /// `p`, a window point, pulled back through every turn the node `key`
    /// was drawn under in the frame that finished (ADR 0043): where on the
    /// node's upright layout — the space its text, its caret and its
    /// content origin are in — the point falls. The point itself on a
    /// frame that turns nothing, which pays one branch, and during a
    /// build, which has no finished node to read the turn off.
    pub(crate) fn unturned(&self, key: Key, p: Vec2) -> Vec2 {
        if self.building || !self.tree.any_transform {
            return p;
        }
        self.tree
            .index_of(key)
            .map_or(p, |i| self.unturned_at(i, p))
    }

    /// [`Self::unturned`] for the node at tree index `i` of the frame that
    /// finished, for a caller that has the index.
    pub(crate) fn unturned_at(&self, i: usize, p: Vec2) -> Vec2 {
        if self.building || !self.tree.any_transform {
            return p;
        }
        match self.clips.get(i) {
            Some(c) if c.turned() => c.transform.unapply(p),
            _ => p,
        }
    }

    /// `r`, a rect in the node `key`'s upright layout, as drawn: the box
    /// it covers through the node's turns (ADR 0043), the way the access
    /// rect is a turned node's bounding box. `r` itself when nothing turns.
    pub(crate) fn turned_rect(&self, key: Key, r: Rect) -> Rect {
        if self.building || !self.tree.any_transform {
            return r;
        }
        match self.tree.index_of(key).and_then(|i| self.clips.get(i)) {
            Some(c) if c.turned() => c.transform.bounds(r),
            _ => r,
        }
    }

    /// The caret rect for byte `byte` of the text node `key` drew: logical
    /// viewport px, zero wide, one line tall — where a caret, an IME
    /// candidate window or a selection edge goes. `byte` past the content
    /// is the end. Answered from the same frame `text_hit` is.
    pub fn caret_rect(&self, key: Key, byte: usize) -> Option<Rect> {
        let shift = self.dt_shift();
        self.text
            .caret_at(key, byte, self.building)
            // Turned in the window's space, then moved into the host's.
            .map(|r| self.turned_rect(key, r))
            .map(|r| Rect::new(r.x - shift.x, r.y - shift.y, r.w, r.h))
    }

    // -- Announcements ---------------------------------------------------

    /// Says something once, with no node behind it: "Saved", "3 results".
    /// Queued for [`Self::take_announcements`], the way `play` queues an
    /// audio command — an announcement is a consequence of an event, and
    /// the frame's tree, which is a function of state, has no place to
    /// keep one.
    /// A region whose text changes on screen is the other half, and is
    /// the `live` prop instead.
    ///
    /// [`Live::Off`](crate::access::Live::Off) and an empty string are both no-ops — the first so a
    /// caller can gate politeness without an `if`, the second because
    /// every platform needs a name to say.
    pub fn announce(&mut self, text: &str, live: crate::access::Live) {
        if live == crate::access::Live::Off || text.is_empty() {
            return;
        }
        if let Some((last, frame, answered)) = &self.last_announcement
            && last == text
            && *frame + 1 >= self.frame_no
            && *answered == self.events_answered
        {
            self.diag.raise(crate::diag::announcement_repeated(text));
        }
        self.last_announcement = Some((text.to_string(), self.frame_no, self.events_answered));
        self.announcements.push(crate::access::Announcement {
            text: text.to_string(),
            live,
        });
    }

    /// Drains the announcements queued since the last drain. Windowed
    /// runners drain every frame whether or not assistive technology is
    /// attached, and discard what they cannot deliver, so a real app never
    /// accumulates and nothing is spoken minutes late; headless drivers
    /// assert on what comes back.
    pub fn take_announcements(&mut self) -> Vec<crate::access::Announcement> {
        std::mem::take(&mut self.announcements)
    }

    /// Announcements queued and not yet drained (what `pending` is for
    /// audio commands).
    pub fn pending_announcements(&self) -> &[crate::access::Announcement] {
        &self.announcements
    }

    // -- Diagnostics ----------------------------------------------------

    /// Drains the warnings raised since the last drain (see [`crate::diag`]):
    /// silent misconfigurations the core noticed while finishing frames,
    /// each distinct (code, node) pair once. Windowed runners print them;
    /// headless tests assert on them.
    pub fn take_warnings(&mut self) -> Vec<Warning> {
        // Handles of other sessions resolve where the registry can see
        // them and this core cannot (shaping, the audio backend), so the
        // registry keeps them and the core draining warnings reports them.
        for f in self.session.state().resources.take_foreign() {
            self.diag.raise(crate::diag::foreign_resource(&f));
        }
        if let Some(w) = crate::diag::size_expressions_full() {
            self.diag.raise(w);
        }
        self.diag.take()
    }

    /// Every warning this core has raised, drained or not, oldest first —
    /// for a reader that is not the driver. The runner drains
    /// [`Self::take_warnings`] after every frame and prints them, so a
    /// view that wants to *show* them (a development overlay) would
    /// otherwise never see one; this is the log the drain leaves behind.
    pub fn warnings_raised(&self) -> &[Warning] {
        self.diag.raised()
    }

    /// Raises a warning a binding built (see [`crate::diag::unknown_prop`]):
    /// a frontend sees declarations the tree walk cannot, because a prop
    /// name nothing claims never becomes part of a node. Behind the same
    /// [`Self::set_diagnostics`] gate and the same once-per-(code, key)
    /// dedup as the checks, so a binding may raise one per node per frame.
    pub fn warn(&mut self, warning: Warning) {
        // Failed placements matter to a checked subtree even when the
        // diagnostic is disabled or has already been printed.
        if matches!(
            warning.code,
            crate::diag::UNKNOWN_COMPONENT
                | crate::diag::RECURSIVE_COMPONENT
                | crate::diag::EXTENSION_VIEW_ERROR
        ) {
            for parent in &mut self.component_errors {
                parent.get_or_insert_with(|| warning.message.clone());
            }
        }
        self.diag.raise(warning);
    }

    /// Turns the diagnostic checks on or off. A bare `Core` has them on;
    /// drivers set them for the build they are in (the runner: debug on,
    /// release off; Node loops: off under `NODE_ENV=production`; a
    /// standalone C context: off until asked).
    pub fn set_diagnostics(&mut self, on: bool) {
        self.diag.enabled = on;
    }

    pub fn diagnostics(&self) -> bool {
        self.diag.enabled
    }

    /// Wheel line-deltas (e.g. winit's LineDelta) to logical px, at the
    /// legacy conversion of 40 px a line. [`Core::wheel_feel`]'s
    /// `line_px` sets the base distance for actual wheel input.
    pub fn lines_to_px(lines: f32) -> f32 {
        lines * SCROLL_LINE_PX
    }

    /// How a wheel's notch scrolls (ADR 0050): how far a line goes and
    /// how its glide eases there. [`WheelFeel::STANDARD`] by default;
    /// [`WheelFeel::preset`] names the others. The numbers are clamped
    /// into what the glide can use ([`WheelFeel::clamped`]). The app's
    /// input feel rather than a view's, so the native launcher's
    /// `wheel_feel` sets it on every window. Whether a notch glides at
    /// all is [`Core::set_smooth_wheel`]'s. [`Core::set_wheel_acceleration`]
    /// can multiply the base travel for rapid notches.
    pub fn set_wheel_feel(&mut self, feel: WheelFeel) {
        self.scroll.set_wheel_feel(feel);
    }

    /// That feel, read back as clamped.
    pub fn wheel_feel(&self) -> WheelFeel {
        self.scroll.wheel_feel()
    }

    /// How a held drag scrolls a container at its edge (ADR 0029,
    /// amended 2026-10-25): how deep the zone inside the container is,
    /// how fast at its edge and along what curve, how the speed ramps
    /// while the pointer is held there, its cap, and how far a pull back
    /// restarts the ramp. [`EdgeScrollFeel::STANDARD`] by default;
    /// [`EdgeScrollFeel::preset`] names the others. The numbers are
    /// clamped ([`EdgeScrollFeel::clamped`]). What kui's own caret drag
    /// and drag-select go by, and an app's drag through
    /// [`Core::edge_scroll`]. The app's input feel rather than a view's,
    /// so the native launcher's `edge_scroll_feel` sets it on every
    /// window.
    ///
    /// [`EdgeScrollFeel::STANDARD`]: crate::EdgeScrollFeel::STANDARD
    /// [`EdgeScrollFeel::preset`]: crate::EdgeScrollFeel::preset
    /// [`EdgeScrollFeel::clamped`]: crate::EdgeScrollFeel::clamped
    pub fn set_edge_scroll_feel(&mut self, feel: crate::EdgeScrollFeel) {
        self.edge_feel = feel.clamped();
    }

    /// That feel, read back as clamped.
    pub fn edge_scroll_feel(&self) -> crate::EdgeScrollFeel {
        self.edge_feel
    }

    /// Whether a wheel's notch glides on a scroll container
    /// ([`InputEvent::Wheel`], ADR 0050): on by default; off, a notch
    /// jumps to its target on the next frame, as pixels do. The app's input
    /// feel rather than a view's, so the native launcher's `smooth_wheel`
    /// sets it on every window. The system's reduced motion jumps
    /// whatever this says.
    pub fn set_smooth_wheel(&mut self, on: bool) {
        self.smooth_wheel = on;
    }

    /// That switch, read back. Not whether a notch glides now: the
    /// system's reduced motion overrides it.
    pub fn smooth_wheel(&self) -> bool {
        self.smooth_wheel
    }

    /// Opts in to more travel for rapid, same-direction wheel notches on
    /// a scroll container. Pixel scrolling and scroll handlers are unaffected.
    pub fn set_wheel_acceleration(&mut self, on: bool) {
        if self.wheel_acceleration != on {
            self.wheel_turns = [None; 2];
        }
        self.wheel_acceleration = on;
    }

    /// Whether wheel acceleration is enabled. Off by default.
    pub fn wheel_acceleration(&self) -> bool {
        self.wheel_acceleration
    }

    /// Cap on the travel multiplier for rapid wheel notches (default 2).
    /// One keeps all notches at their base travel. Non-finite values restore the default.
    pub fn set_max_wheel_acceleration(&mut self, limit: f32) {
        let limit = if limit.is_finite() {
            limit.max(1.0)
        } else {
            2.0
        };
        if self.max_wheel_acceleration != limit {
            self.max_wheel_acceleration = limit;
            self.wheel_turns = [None; 2];
        }
    }

    /// The maximum wheel travel multiplier.
    pub fn max_wheel_acceleration(&self) -> f32 {
        self.max_wheel_acceleration
    }

    /// Whether a notch glides now: the switch, and no reduced motion —
    /// the one animation the core starts that no view declared, so no
    /// view can honour the setting for it (ADR 0050, decision 8).
    pub(crate) fn glides_wheel(&self) -> bool {
        self.smooth_wheel && !self.env.system.motion.is_reduced()
    }

    /// Rasterizes outline glyphs as LCD subpixel coverage
    /// (`QuadKind::GlyphSubpixel`) instead of alpha masks. Drivers set it
    /// from what their renderer can blend per channel; flipping it drops
    /// the glyph atlas so every glyph re-rasterizes in the new mode.
    pub fn set_subpixel_text(&mut self, on: bool) {
        if self.text.set_subpixel(on) {
            self.atlas.clear();
        }
    }

    pub fn subpixel_text(&self) -> bool {
        self.text.subpixel()
    }

    /// Allow large streamed sprite batches to emit [`QuadKind::Sprites`]
    /// with the identity vertex shader. Enable for kui-wgpu. Off by default
    /// so hosts that draw ordinary image quads can replay the same drawings.
    pub fn set_compact_sprites(&mut self, on: bool) {
        self.compact_sprites = on;
    }

    /// Draws a faded subtree as one picture, faded once (backlog V11,
    /// ADR 0056): a node whose own `opacity` is under 1 has the quads of
    /// its subtree emitted between a [`QuadKind::GroupBegin`] and a
    /// [`QuadKind::GroupEnd`] with no fade of its own, and the end marker
    /// carries it. A label on its own fill no longer washes into the
    /// fill, and two overlapping pieces show no seam. Drivers turn it on
    /// for a renderer that draws groups — every kui-wgpu one does — and a
    /// host that draws the quads itself leaves it off and keeps the fade
    /// on every quad. Off by default.
    ///
    /// [`QuadKind::GroupBegin`]: crate::QuadKind::GroupBegin
    /// [`QuadKind::GroupEnd`]: crate::QuadKind::GroupEnd
    pub fn set_opacity_groups(&mut self, on: bool) {
        self.opacity_groups = on;
    }

    /// That switch, read back.
    pub fn opacity_groups(&self) -> bool {
        self.opacity_groups
    }

    /// The byte budget for the shaped-text cache: every
    /// text a frame draws is shaped once and kept, and past this many
    /// estimated bytes the least recently drawn entries go, down to three
    /// quarters of it, at the start of the next frame. What the last
    /// frame drew is never evicted, so a budget too small for one
    /// screenful costs re-shaping nothing — it only stops keeping what
    /// scrolled away. Default `DEFAULT_TEXT_CACHE_BYTES` (64 MB): a
    /// terminal streaming new lines lowers it, a document viewer that
    /// wants every page it showed to stay warm raises it. The clock that
    /// empties an idle cache after 300 frames is unchanged.
    pub fn set_text_cache_budget(&mut self, bytes: usize) {
        self.text.set_budget(bytes);
    }

    pub fn text_cache_budget(&self) -> usize {
        self.text.budget()
    }

    /// What the shaped-text cache holds, as the estimate the budget is
    /// charged against (a fixed floor per entry plus a per-glyph rate,
    /// calibrated against a counting allocator; see `text.rs`).
    pub fn text_cache_bytes(&self) -> usize {
        self.text.bytes()
    }

    /// How many shaped texts the cache holds (a long line's chunks each
    /// count).
    pub fn text_cache_len(&self) -> usize {
        self.text.len()
    }

    /// Lets a renderer move text-cache eviction past GPU submission, so a
    /// large sweep does not delay the frame's input-to-GPU path. Off by
    /// default. Call `finish_text_maintenance` after rendering; a missed call
    /// is completed at the next frame's start to keep retention bounded.
    pub fn set_text_maintenance_after_render(&mut self, enabled: bool) {
        self.text.maintenance_after_render(enabled);
    }

    /// Completes the pending text-cache sweep/byte-budget eviction once for
    /// the frame. Safe after submission: displayed text owns its shaped runs.
    pub fn finish_text_maintenance(&mut self) {
        let span = self.span_begin_as("text maintenance", kui_trace::Origin::Kui);
        self.text
            .finish_maintenance(&mut self.session.state().fonts);
        self.span_end(span);
    }

    /// How many long lines — no-wrap texts past `LONG_LINE_BYTES`, shaped
    /// in chunks — are held.
    pub fn long_lines(&self) -> usize {
        self.text.long_lines()
    }

    /// The frame clock for transitions: monotonic seconds, any origin.
    /// Drivers set it before every frame, and before handing the core
    /// input or the app its events (backlog F139) — the windowed runner
    /// does both — so a handler that reads [`Self::now`] after an idle
    /// stretch reads the time it runs at, not the last frame's. A driver
    /// that never sets it gets snapping instead of animation.
    pub fn set_time(&mut self, now_secs: f64) {
        self.anim.set_time(now_secs);
        self.scroll.set_time(now_secs);
    }

    /// The frame clock (backlog F134): the driver's monotonic seconds the
    /// transitions and cycles of this frame read, from whatever origin the
    /// driver chose; 0 before a driver sets one. What a view reads for
    /// "is this toast due", so that the app's deadlines and the core's
    /// easing agree, and a test that moves the clock (`Drive::advance`,
    /// Node's `advance`, `kui_set_time`) moves both. Read from an event
    /// handler it is the time the input was handled at: the windowed
    /// runner stamps the clock before input as well as before a frame
    /// (backlog F139), so a deadline set in a click handler after the
    /// window sat idle counts from the click.
    pub fn now(&self) -> f64 {
        self.note_read(|| replay::Read::Clock);
        self.anim.time().unwrap_or(0.0)
    }

    /// True when the last frame left a transition mid-flight, or a view
    /// asked for another frame — drivers schedule one without waiting for
    /// input. One bool over every source; [`owed`](Self::owed) is the
    /// same reading by kind.
    pub fn animating(&self) -> bool {
        self.owed().any()
    }

    /// What the last frame left owed, by kind. To a driver
    /// the kinds are one — it schedules the frame either way — but a
    /// test that wants to know whether the *transitions* have run out
    /// under a keyframe cycle that never will reads `cycle` apart from
    /// the rest: [`Owed::beyond_cycles`] is that wait's predicate.
    pub fn owed(&self) -> Owed {
        let (transition, cycle) = self.anim.owes();
        Owed {
            transition,
            cycle,
            depart: self.depart.animating(),
            requested: self.frame_requested
                || self.timer_owed()
                || self.tree.any_animate
                || self.fonts_moved()
                || self.submenu_waiting()
                || self.host_hit_pending(),
            autoscroll: self.autoscrolling(),
            scroll: self.scroll.animating(),
        }
    }

    /// Whether the session's fonts moved under the text this window shaped
    /// since its last frame began — a new fallback list, a rescan, a face of
    /// a registered family come or gone, through whichever window of the
    /// session — so the window owes a frame to shape it again (backlog
    /// RG118). The window that made the change asks for its own frame;
    /// this is how every other window hears, through the `animating` a
    /// driver polls for each of its windows, with no list of the session's
    /// windows to wake. A window that has not drawn has nothing to shape
    /// again. `try_state`, since a driver may ask while the session is
    /// borrowed, where it reads as nothing owed.
    fn fonts_moved(&self) -> bool {
        self.framed
            && self
                .session
                .try_state()
                .is_some_and(|sess| sess.weights_rev != self.weights_rev)
    }

    /// Asks the driver for one more frame right after this one. A view
    /// that sets up a transition by drawing a starting state (a new split
    /// drawn collapsed so it can slide open) needs the next frame to come
    /// without waiting for input — the starting state itself snaps, so
    /// nothing is mid-flight yet to request it.
    ///
    /// Traced ([`Self::set_frame_trace`]), the calling line is kept as
    /// the frame's [`cause::FrameRequest`], which is why this tracks its
    /// caller.
    #[track_caller]
    pub fn request_frame(&mut self) {
        self.taint_kept("it asked for a frame");
        self.frame_requested = true;
        self.trace_request();
    }

    /// Asks for a frame at `at` on the frame clock (`Core::now`'s seconds,
    /// backlog F135): a toast's expiry, a sequence's next beat. Not a
    /// frame now and not one every vsync — the driver wakes at that time
    /// (`next_frame_at`) and the view runs; until then nothing is owed, so
    /// `animating()` stays false. The earliest of the times asked for wins
    /// and is kept until a frame is begun at or past it, so a view need not
    /// ask again every frame (asking again is harmless). A time already
    /// past, or with no clock, is a frame now, as `request_frame` is. A
    /// time that is not a number is ignored.
    pub fn request_frame_at(&mut self, at: f64) {
        self.taint_kept("it asked for a frame at a time");
        // NaN asks for nothing, and so does a time that never comes.
        if at.is_nan() || at == f64::INFINITY {
            return;
        }
        if self.anim.time().is_none_or(|now| at <= now) {
            self.request_frame();
            return;
        }
        self.frame_due = Some(self.frame_due.map_or(at, |d| d.min(at)));
    }

    /// The exit `key` leaves by if it leaves in the frame that finishes
    /// next (backlog F136), over the `exit` the node declared: a card
    /// thrown left by a button that was resting with its exit aimed the
    /// other way. Called from a handler between frames, or from the view
    /// of the frame that stops declaring the node; cleared when that frame
    /// finishes, so a node that stays is not left with it. It aims an
    /// `exit` the node declares — a node that declares none leaves no
    /// picture to replay — with the node's own `transition`.
    pub fn set_exit(&mut self, key: Key, exit: crate::enter::Enter) {
        self.exits_named.insert(key, exit);
    }

    /// The frame-clock time a driver should next draw at for a
    /// `request_frame_at` or a timed message, `None` when nothing was asked for: what a
    /// runner folds into the deadline it sleeps to.
    pub fn next_frame_at(&self) -> Option<f64> {
        self.frame_due
            .into_iter()
            .chain(self.timer_deadline())
            .reduce(f64::min)
    }

    /// Starts a frame. Build the tree through the returned `Ui` (or the
    /// `Core` builder methods directly), then `Ui::finish` — the one door
    /// out of a frame, which runs the extension fills, the devtools panel
    /// and the open menu before layout. A driver holding a bare `Core`
    /// mid-frame finishes through `Ui::wrap(core).finish()`.
    pub fn frame(&mut self, viewport: Size, scale: f32) -> Ui<'_> {
        self.begin_frame(viewport, scale);
        Ui::new(self)
    }

    /// `frame` with something to fill the slots the view declares — the
    /// runner's extension list (`[Box<dyn Extension>]` is a `Fill`), or a
    /// test's stand-in. `Ui::slot` calls it in place, and `Ui::finish`
    /// lets it fill `"root"` and report unknown slots before layout.
    pub fn frame_with<'a>(
        &'a mut self,
        viewport: Size,
        scale: f32,
        filler: &'a mut dyn crate::slot::Fill,
    ) -> Ui<'a> {
        self.begin_frame(viewport, scale);
        Ui::with_filler(self, filler)
    }

    /// Build a view and settle a lazy branch crossing before presenting it
    /// (ADR 0069). Input preparation and event delivery belong outside this
    /// bounded retry. The view must tolerate being called twice.
    pub fn build_settled(
        &mut self,
        viewport: Size,
        scale: f32,
        mut filler: Option<&mut dyn crate::slot::Fill>,
        mut view: impl FnMut(&mut Ui<'_>),
    ) {
        // Restore driver requests before a retry. A surviving component
        // can already have consumed its one-shot command, so reapply
        // its requests as the component is placed again.
        let asked = self.focus_asked;
        let step = self.pending_focus_step.clone();
        let region = self.pending_region.clone();
        let item = self.pending_item_focus.clone();
        for pass in [BuildPass::First, BuildPass::Retry] {
            self.build_pass = pass;
            let bar = (pass == BuildPass::First).then(|| self.bar_before_layout());
            let mut ui = match &mut filler {
                Some(f) => self.frame_with(viewport, scale, *f),
                None => self.frame(viewport, scale),
            };
            if pass == BuildPass::Retry {
                ui.core().resume_commands();
            }
            view(&mut ui);
            ui.finish();
            if let Some(bar) = bar {
                self.finish_bar_layout(bar);
            }
            if !self.provisional() {
                break;
            }
            self.focus_asked = asked;
            self.pending_focus_step.clone_from(&step);
            self.pending_region.clone_from(&region);
            self.pending_item_focus.clone_from(&item);
        }
        self.retry_focus.clear();
        self.retry_from = usize::MAX;
        self.retry_memos.clear();
        self.overridden_focus.clear();
        self.build_pass = BuildPass::Single;
        self.finish_request_retry();
    }

    pub(crate) fn provisional(&self) -> bool {
        self.build_pass == BuildPass::First && self.rerun_owed
    }

    /// The session this core draws from. Pass it to [`Core::new_in`] to
    /// share fonts, images and sounds with another window. Each window
    /// keeps its own shaped-text cache and glyph atlas.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Runs an edit-store operation against the session's font system —
    /// the one the text cache shapes with, so an editor and a text node
    /// measure the same. The session borrow lasts exactly the call.
    fn edit_with_fonts<T>(
        &mut self,
        f: impl FnOnce(&mut EditStore, &mut cosmic_text::FontSystem) -> T,
    ) -> T {
        let sess = &mut *self.session.state();
        f(&mut self.edit, &mut sess.fonts)
    }

    /// Show an IME preview over an existing range selected by the host.
    /// The selection's original text stays committed until the host
    /// applies the final replacement. Blur or empty preedit restores it.
    pub fn preview_ime_replacement(
        &mut self,
        key: Key,
        text: &str,
        cursor: Option<(usize, usize)>,
    ) {
        self.edit_with_fonts(|edit, fs| edit.preview_ime_replacement(key, text, cursor, fs));
    }

    /// The viewport (logical px) the current frame was begun with — the
    /// window, less the devtools' dock while the panel is docked:
    /// what the host lays out into. Changes to it
    /// arrive as `resize` events (see `take_pending_events`), a dock
    /// coming, going or resizing among them.
    pub fn viewport(&self) -> Size {
        Size::new(self.dt_area.w, self.dt_area.h)
    }

    /// Unobstructed layout can use these edge distances within the frame's
    /// viewport. Hosts supply logical pixels after accounting for any viewport
    /// reduction (such as a keyboard). Hosts without insets default to zero.
    pub fn set_safe_area(&mut self, edges: crate::Edges) {
        self.safe_area = edges;
    }

    /// The device pixel ratio the current frame was begun with.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The origin nodes opened right now are tagged with: `OriginId::HOST`
    /// in the host's own view, the filling extension's inside a fill (see
    /// `Core::fill`).
    pub fn origin(&self) -> OriginId {
        self.origin
    }

    /// The finished frame's draw data: display list plus the glyph atlas the
    /// renderer mirrors (mutable so it can clear the dirty flag).
    pub fn output(&mut self) -> (&DisplayList, &mut GlyphAtlas) {
        self.output_read = true;
        (&self.display, &mut self.atlas)
    }

    /// Presents a layout that occupies the top portion of a larger drawable
    /// (for example, a phone surface covered by a docked keyboard). Geometry
    /// and hit testing retain the layout size. Projection uses physical pixels.
    pub fn output_for_surface(&mut self, physical: Size) -> (&DisplayList, &mut GlyphAtlas) {
        self.display.viewport = physical;
        self.output()
    }

    /// The finished frame's draw data for a reader that is not the core's
    /// renderer — a capture (backlog C55): nothing is marked read, so the
    /// handles the frame dropped still reach the renderer that draws it,
    /// and the atlas's `dirty` flag is left to that renderer. Between
    /// frames; while one builds, the list is the one `begin_frame`
    /// emptied.
    pub fn drawn(&self) -> (&DisplayList, &GlyphAtlas) {
        (&self.display, &self.atlas)
    }

    fn begin_output(&mut self) {
        self.output_no += 1;
        self.perf_frame_begun();
    }

    /// Begins a frame without handing out a [`Ui`]: what [`Core::frame`]
    /// calls first. A binding that drives the builder methods on the core
    /// directly starts here and ends with `Ui::wrap(core).finish()`.
    pub fn begin_frame(&mut self, viewport: Size, scale: f32) {
        self.edit.spelling.begin_frame();
        self.finish_spelling_menu();
        // A frame at or past the time asked for is that frame.
        if let (Some(due), Some(now)) = (self.frame_due, self.anim.time())
            && due <= now
        {
            self.frame_due = None;
        }
        // First, while the last frame's tree and every store's reading of
        // it are still whole: why this frame runs, and who held it
        // (backlog F111).
        self.trace_begin_frame();
        self.perf_frame_start();
        let prepare = self.span_begin_as("prepare frame", kui_trace::Origin::Kui);
        // Against the finished frame, before anything below clears it: a
        // held drag re-places its live end where the last layout moved
        // the text under the pointer, and steps its scroller when the
        // pointer is past the edge (ADR 0029).
        self.follow_drag();
        // A driver can defer a drain until after another build. Bind
        // layout, hover and synthetic releases while their tree is
        // still current, before a replacement can reuse any node keys.
        self.pending.append(&mut self.interaction.take_pending());
        if !self.pending.is_empty() {
            let mut pending = std::mem::take(&mut self.pending);
            self.stamp(&mut pending);
            for event in &mut pending {
                if event.queued_frame == 0 {
                    event.queued_frame = self.frame_no;
                }
            }
            self.pending = pending;
        }
        self.age_type_ahead();
        // A window that changed size is a fact the driver reports, so the
        // core turns it into data like any other: `{kind="resize", width,
        // height, scale}` on the root, pending for the driver to route
        // after the frame. The first frame establishes the viewport rather
        // than resizing it.
        // The host's viewport is what the dock leaves of the window
        // (ADR 0024), so a dock that comes, goes or is dragged is a
        // resize too.
        let area = self.devtools_area(viewport);
        if self.framed
            && (area.w != self.dt_area.w || area.h != self.dt_area.h || scale != self.scale)
        {
            self.pending.push(UiEvent::fact(
                EventKind::Resize,
                Value::map([
                    ("width", Value::Float(area.w as f64)),
                    ("height", Value::Float(area.h as f64)),
                    ("scale", Value::Float(scale as f64)),
                ]),
            ));
        }
        self.dt_area = area;
        // And what the user set in the OS — and whether assistive
        // technology is listening, which rides in the same reading. A
        // driver that learns of a change writes it into `env` and asks
        // for a redraw — which is
        // enough for a host whose view is a function the runner calls
        // every frame, and nothing at all for one that retains the tree
        // it was handed (Node, C, Lua): its `view` runs when a message
        // changes the model, so the change has to *be* a message. The
        // first frame establishes the reading rather than reporting it,
        // the way the viewport does.
        if self.framed && self.env.system != self.system_seen {
            self.pending
                .push(UiEvent::fact(EventKind::System, self.env.system.to_value()));
        }
        self.system_seen = self.env.system;
        // And the installed fonts, rescanned since the last frame and found
        // changed (`reload_system_fonts`, which the winit runner calls when
        // the OS says so): a message for the same reason as `system`, an
        // app holding `systemFonts()` in its model having nothing else to
        // re-read it on. The first frame establishes it, as above.
        let fonts_rev = self.session.state().system_fonts_rev;
        if self.framed && fonts_rev != self.system_fonts_seen {
            self.pending
                .push(UiEvent::fact(EventKind::Fonts, Value::Null));
        }
        self.system_fonts_seen = fonts_rev;
        self.repick_families();
        // The palette is a function of what the OS said and what the app
        // asked for, so it is recomputed rather than invalidated: a
        // couple of dozen float ops once a frame, against a cache that
        // would have to be poked from every writer of `env.system`.
        self.refresh_theme();
        self.framed = true;
        self.frame_no += 1;
        self.replay_begin_frame();
        self.reframe_begin();
        // A build owed by a lazy branch's crossing is this one; a second
        // crossing in it waits for the next frame (ADR 0069).
        self.in_rerun = std::mem::take(&mut self.rerun_owed);
        self.lazy_hosted.clear();
        // The layout rects a node reported, swept on the one cadence
        // every by-last-use store sweeps on (`retain::sweep_cutoff`, AR45).
        let geometry = self.span_begin_as("prepare geometry", kui_trace::Origin::Kui);
        if let Some(cutoff) = crate::retain::sweep_cutoff(self.frame_no) {
            self.layouts.retain(|_, record| record.seen >= cutoff);
            self.ranges.retain(|_, record| record.seen >= cutoff);
        }
        self.span_end(geometry);
        self.viewport = viewport;
        self.scale = scale;
        self.window_title = None;
        self.window_events = None;
        self.always_on_top = false;
        self.secure_input = false;
        self.option_as_alt = crate::input::OptionAsAlt::None;
        self.ime_off = false;
        // The drawn menu bar's root is this frame's: a view that stops
        // calling `widgets::menu_bar` leaves nothing behind for the next
        // event to land on. Re-recorded while the widget builds.
        self.menu_bar_root = None;
        self.native_bar_site = None;
        // And the select fields, re-declared by the ones the view builds.
        self.selects.clear();
        // Last frame's focus declarations are what this frame's are
        // compared against (see `set_key_focus`).
        // A declaration in a provisional branch does not consume the
        // edge that redirects focus when a modal closes.
        if self.build_pass != BuildPass::Retry {
            std::mem::swap(&mut self.declared_focus, &mut self.declared_focus_last);
            std::mem::swap(&mut self.autofocus, &mut self.autofocus_last);
        }
        self.declared_focus.clear();
        self.autofocus.clear();
        // And the labels `key_of` resolves through, the same way.
        std::mem::swap(&mut self.key_labels, &mut self.key_labels_last);
        self.key_labels.clear();
        self.label_misses.clear();
        // Slots are positions, not declarations to diff: one clear.
        self.ns_depth = usize::MAX;
        self.building = true;
        // And the window declarations, which `finish_frame` diffs the same
        // way (see `declare_window`).
        std::mem::swap(&mut self.declared_windows, &mut self.declared_windows_last);
        self.declared_windows.clear();
        // A frame that declared an `exit` may be the last one some node is
        // ever seen in, so it is kept whole: the two tree buffers swap
        // roles instead of one being cleared, which costs an allocation
        // that already existed and no copying. Nothing else keeps it — a
        // frame with no exits empties the spare, so a stale tree can never
        // be diffed against.
        // Read before the tree goes: a `reveal_on_hover` node opening in
        // this frame asks where the pointer and the focus were in it.
        self.note_reveal_anchors();
        // And the focused node's hover group, which a `group_focused` rule
        // reads as the members open (backlog C106): focus moved by input
        // since is on a node the last frame laid out.
        self.focus_group = self
            .focus
            .and_then(|k| self.tree.index_of(k))
            .and_then(|i| self.tree.specs[i].interact.as_deref())
            .and_then(|i| i.hover_group);
        let tree = self.span_begin_as("prepare tree", kui_trace::Origin::Kui);
        let keep_prev = self.tree.any_exit;
        if self.replay_storage_pending {
            self.replay_storage_pending = false;
            self.recycle_replayed_storage(keep_prev);
        }
        self.fill_inputs.clear();
        if self.build_pass == BuildPass::Retry {
            // Input still belongs to the last presented tree.
            self.placements.clear();
        } else {
            self.remember_placements(keep_prev);
        }
        if keep_prev {
            std::mem::swap(&mut self.tree, &mut self.prev_tree);
        } else {
            self.prev_tree.clear();
        }
        // Only after replay has reclaimed its own boxes and any tree
        // kept for exit animation has moved out of the way.
        crate::spec::storage::recycle(&mut self.tree.specs);
        self.tree.clear();
        // The drops a frame carried and no backend read - a frame built
        // twice before one is drawn, a window that framed and did not
        // render - ride on, or the texture a path animated out of would
        // be the backend's for good (RG112). Bounded, for a core that is
        // never read at all and so has no backend to tell.
        let unread = (!self.output_read).then(|| {
            const MOST: usize = 4096;
            let mut t = std::mem::take(&mut self.display.dropped_textures);
            let mut f = std::mem::take(&mut self.display.dropped_fragments);
            t.drain(..t.len().saturating_sub(MOST));
            f.drain(..f.len().saturating_sub(MOST));
            (t, f)
        });
        self.display.clear();
        if let Some((t, f)) = unread {
            self.display.dropped_textures = t;
            self.display.dropped_fragments = f;
        }
        self.output_read = false;
        self.span_end(tree);
        // Removed handles the backend has not heard of, and this window's
        // atlas slots for removed images (AR8); kept on the session
        // because a removal can land between frames, after the list was
        // cleared, and through a window that never draws again.
        self.sync_dropped();
        // A window moved to a scale hinted otherwise — or a core told it
        // runs on a platform that hints otherwise — draws every glyph
        // again: the atlas keys a glyph by its size, not by its hinting.
        if self
            .text
            .set_hint(crate::text::hints_at(scale, self.platform))
        {
            self.atlas.clear();
        }
        // Before anything is emitted: the one point where the atlas may
        // empty its page — one the last frame extended, or one about to
        // fill — without a quad sampling what it dropped (F99).
        self.atlas.begin_frame();
        // An image's spare buffer outlives its stream by a few frames (W20).
        self.session.state().resources.release_spares();
        // Before the text store begins its frame, as a scale change is.
        self.sync_weights();
        // The text list goes with the tree: a kept frame's text nodes carry
        // that frame's `TextId`s, and nothing else can resolve them.
        let text = self.span_begin_as("prepare text", kui_trace::Origin::Kui);
        self.text.begin_frame(
            &mut self.session.state().fonts,
            scale,
            keep_prev,
            self.frame_no,
        );
        self.span_end(text);
        let retained = self.span_begin_as("prepare retained", kui_trace::Origin::Kui);
        // And the strokes, for the same reason: a kept frame's `line`
        // nodes index that frame's list.
        self.lines.begin_frame(keep_prev);
        self.paths.begin_frame(keep_prev);
        let cutoff = self.frame_no.saturating_sub(crate::path::ANIMATING_WINDOW);
        if self.path_motion.len() > 1024 {
            self.path_motion.retain(|_, m| m.seen >= cutoff);
        }
        if self.path_parsed.len() > 1024 {
            self.path_parsed.retain(|_, p| p.seen >= cutoff);
        }
        let mut dropped = Vec::new();
        self.svgs.begin_frame(self.frame_no, &mut dropped);
        for id in dropped {
            self.remove_image(id);
        }
        self.fragments.begin_frame(keep_prev);
        self.cells.begin_frame(scale);
        self.sync_font_names();
        self.anim.begin_frame(self.frame_no);
        self.depart.begin_frame(self.frame_no);
        self.rooms_begin_frame();
        // The two stores that keep state by key across a key's absence:
        // they stamp this frame onto what it declares, and cap what it
        // does not (backlog F26).
        self.edit.begin_frame(self.frame_no);
        self.scroll.begin_frame(self.frame_no);
        self.tree.push(
            NIL,
            Key::ROOT,
            OriginId::HOST,
            NodeSpec::column().fill(),
            NodeContent::Container,
        );
        self.stack.clear();
        self.stack.push(0);
        self.counters.clear();
        self.counters.push(0);
        // A frame that ended with nodes unclosed must not leak its hints
        // into the next one.
        self.hints.clear();
        self.floated_hint = crate::tree::NIL;
        self.origin = OriginId::HOST;
        self.frame_requested = false;
        // And the lines that asked, with it: an ask the reset above
        // forgets is not one the next frame was held by.
        self.trace_forget_requests();
        self.devtools_begin_frame();
        self.span_end(retained);
        self.span_end(prepare);
        // The frame begun, in the recording, and its `build` open: from
        // here to `Ui::finish` is the host's view (ADR 0058).
        self.begin_output();
    }
}

impl Default for Core {
    fn default() -> Self {
        Self::new()
    }
}

/// A frontend that draws into the shared tree each frame — the trait the
/// runner uses to host Lua (or any other) extensions without knowing what
/// they are. Origins are assigned by the runner.
///
/// The host places named components directly or through contribution
/// slots. An extension with no named components draws its root after the
/// host's view unless the host already placed it.
pub trait Extension {
    fn name(&self) -> &str;
    /// Draws the extension's component `root` (ADR 0067): what an
    /// extension providing nothing else draws after the host's view, and
    /// what [`Self::component`] draws by default.
    fn view(&mut self, inst: &crate::slot::Instance<'_>, ui: &mut Ui<'_>) -> Result<(), String>;
    /// One of this extension's events. What it returns are its answers:
    /// each built with [`crate::slot::emit`] raises an event of the
    /// component instance the event came from, as the message whoever
    /// placed it passed (ADR 0060); anything else is dropped — there is no
    /// untyped reply (ADR 0067).
    fn on_event(&mut self, ev: &UiEvent) -> Vec<Value>;

    /// An instance disappeared from this window's declarations. Replayed
    /// instances are still placed. Closing a window retires its instances
    /// first and then passes None to release window-wide state.
    fn unmount(&mut self, _window: crate::WindowId, _key: Option<Key>) {}
    /// The components this extension provides (ADR 0060, ADR 0067): names
    /// in its own vocabulary, placed by a host as `namespace/name` any
    /// number of times. [`crate::slot::ANY_COMPONENT`] takes every name.
    /// Empty — the default — provides only `root`, which is then placed
    /// after the host's view unless the host places `namespace/root`
    /// itself.
    fn components(&self) -> &[String] {
        &[]
    }
    /// The components this extension adds to contribution slots (ADR
    /// 0067): each names a slot and one of its own components, placed
    /// wherever a host declares that slot, beside every other extension's.
    /// Read at load, then replaceable with [`crate::Extensions::set_contributions`].
    /// A component it does not provide is a load error. Empty by default.
    fn contributions(&self) -> &[crate::slot::Contribution] {
        &[]
    }
    /// A new extension sharing this one's interpreter, with its own
    /// components and initial contributions. The host registers it under
    /// its own namespace. Extensions without shared state return `None`.
    fn share(
        &self,
        _components: Vec<String>,
        _contributions: Vec<crate::slot::Contribution>,
    ) -> Option<Box<dyn Extension>> {
        None
    }
    /// Draws one component instance: `inst.name` is the component,
    /// `inst.params` the props the host passed, `inst.key` the instance's
    /// key, and `Ui::children(group)` builds the host's children where the
    /// fill wants them. The default is [`Self::view`], for an extension
    /// that tells its components apart by name.
    fn component(
        &mut self,
        inst: &crate::slot::Instance<'_>,
        ui: &mut Ui<'_>,
    ) -> Result<(), String> {
        self.view(inst, ui)
    }
    /// A second handle onto this extension, sharing its state: what the
    /// list draws one of its components with when that component is placed
    /// while this handle is still drawing — a host's Kit buttons inside a
    /// Kit toolbar, built when the toolbar asks for its children. The list
    /// asks once at load and again only when instances nest deeper than
    /// ever before, and hands the handles back when they are done. `None`
    /// (the default) leaves such a placement empty, with
    /// `recursive-component`.
    fn reentry(&mut self) -> Option<Box<dyn Extension>> {
        None
    }
    /// A revision of everything this extension's `root` view reads that
    /// the core does not see — its model, what its timers and threads
    /// leave it — moved whenever any of it may have (backlog C138).
    /// `Some` lets the core keep the root's fill while an animation of
    /// its own runs (a keyframe cycle, a transition) and replay it on a
    /// frame only that animation asks for
    /// ([`Core::reframe`]), while the revision and every fact
    /// of the frame the fill read stay put. `None`, the default, runs the
    /// root fresh every frame, as a root always was: the core cannot know
    /// what a view reads beyond its own doors.
    fn root_state(&self) -> Option<u64> {
        None
    }
}

/// A boxed extension is one: what a host that learns the kind only at run
/// time holds — `kui_ffi::open_extension` answers a Lua script or a C
/// library for one path (ADR 0059) — goes to `Launcher::extension_as` as
/// it is.
impl<E: Extension + ?Sized> Extension for Box<E> {
    fn unmount(&mut self, window: crate::WindowId, key: Option<Key>) {
        (**self).unmount(window, key)
    }
    fn name(&self) -> &str {
        (**self).name()
    }
    fn view(&mut self, slot: &crate::slot::Instance<'_>, ui: &mut Ui<'_>) -> Result<(), String> {
        (**self).view(slot, ui)
    }
    fn on_event(&mut self, ev: &UiEvent) -> Vec<Value> {
        (**self).on_event(ev)
    }
    fn components(&self) -> &[String] {
        (**self).components()
    }
    fn contributions(&self) -> &[crate::slot::Contribution] {
        (**self).contributions()
    }
    fn share(
        &self,
        components: Vec<String>,
        contributions: Vec<crate::slot::Contribution>,
    ) -> Option<Box<dyn Extension>> {
        (**self).share(components, contributions)
    }
    fn component(
        &mut self,
        inst: &crate::slot::Instance<'_>,
        ui: &mut Ui<'_>,
    ) -> Result<(), String> {
        (**self).component(inst, ui)
    }
    fn reentry(&mut self) -> Option<Box<dyn Extension>> {
        (**self).reentry()
    }
    fn root_state(&self) -> Option<u64> {
        (**self).root_state()
    }
}
