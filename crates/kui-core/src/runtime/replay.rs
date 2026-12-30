//! A component instance replayed (ADR 0060, ADR 0067): what an
//! extension's fill did last frame, pushed again without asking it.
//!
//! Every placement of a component keeps what its fill did — every node it
//! pushed, as the door it came through saw it, before hover, accent or a
//! transition's easing touched the spec; the labels and data indices
//! beside them; the components it placed inside itself, with their props;
//! and every fact of the frame it read while it ran (which node was
//! hovered, where a scroller stood, the theme and the metrics, a role or a
//! label read by name). The next placement at the same key with the same
//! props pushes the kept nodes again through the same doors (`Replayed`)
//! when nothing it read has moved, and runs the extension otherwise,
//! saying why (`FillAnswer`). An instance not placed for a frame forgets
//! what it kept.
//!
//! What a replay re-issues is the fill's *nodes*: a nested component is
//! placed again and filled or replayed by its own lights. What a replay
//! does not re-issue is anything the fill declared of the *frame* — a
//! title, a window, a frame asked for, a devtools tab — so a fill that
//! declares one is kept as not replayable, as is one that pushed a node
//! through a door the journal does not know (a `cells` grid), or whose
//! view failed. The check is by count: every node the fill pushed is
//! either in the journal, a nested fill's, or the core's own (a hover
//! hint), or the kept fill is refused whole.
//!
//! Nothing here keeps a frame: the tree is built from scratch as always,
//! laid out and emitted as always; only the extension's `view` — and a
//! binding's work between its tables and the tree — is skipped.

use std::cell::RefCell;

use super::*;
use crate::edit::EditOptions;
use crate::fragment::FragmentRef;
use crate::line::Stroke;
use crate::path::{FillRule, PathOp, Turn};
use crate::resources::{ImageId, ImageOpts};
use crate::schema::EnvFacts;
use crate::scroll::ScrollGeometry;
use crate::slot::Instance;
use crate::spec::SpecStorage;
use crate::text::Span;

/// An untouched declaration and storage reclaimed from its last replayed
/// tree node (F283). Both fit in the journal's existing allocation.
pub(crate) struct KeptSpec {
    declared: NodeSpec,
    spare: SpecStorage,
    /// The last replay's node, valid only until the next tree discard.
    at: Option<usize>,
}

impl KeptSpec {
    pub(crate) fn new(spec: &NodeSpec) -> Self {
        Self {
            declared: spec.clone(),
            spare: SpecStorage::default(),
            at: None,
        }
    }

    fn replay(&mut self, core: &mut Core, key: Key, push: impl FnOnce(&mut Core, NodeSpec)) {
        if !self.declared.has_storage() {
            push(core, self.declared.clone());
            return;
        }
        let before = core.tree.len();
        push(
            core,
            self.declared.clone_reusing(std::mem::take(&mut self.spare)),
        );
        // A kept room can precede the node and a tooltip can follow it.
        // A rejected shape pushes nothing. Never take a sibling's storage.
        self.at = core.tree.keys[before..]
            .iter()
            .position(|k| *k == key)
            .map(|i| before + i);
        core.replay_storage_pending |= self.at.is_some();
    }
}

/// How a component placement was filled: replayed from what was kept, or
/// run fresh, and why. Every answer but `Replayed` left the instance
/// filled and kept, so the next frame may replay it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillAnswer {
    /// Last frame's nodes, pushed again; the extension was not asked.
    Replayed = 0,
    /// Nothing was kept at the key: its first frame, a frame after one
    /// that did not place it, a `fresh` placement, or a `root`.
    NotKept = 1,
    /// The props differ from the kept fill's.
    Params = 2,
    /// A fact of the frame the fill read has moved since: a hover, a
    /// focus, a scroll offset, the theme or the metrics, the clock.
    Reads = 3,
    /// The kept fill cannot be replayed: it declared something of the
    /// frame beyond its nodes, pushed through a door the journal does
    /// not know, or its view failed.
    NotReplayable = 4,
    /// The component at this key changed or heard its own event since it was
    /// filled, so its extension's state may have moved with it: a wheel
    /// that zoomed a waterfall, a drag that moved a split. (Code 5 was
    /// the slot's `Moved`, gone with name-keyed slots, ADR 0067.)
    Heard = 6,
}

impl FillAnswer {
    /// Whether the extension was spared.
    pub fn replayed(self) -> bool {
        self == Self::Replayed
    }

    /// A short name, the one the bindings hand out: `replayed`,
    /// `not-kept`, `params`, `reads`, `not-replayable`, `heard`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Replayed => "replayed",
            Self::NotKept => "not-kept",
            Self::Params => "params",
            Self::Reads => "reads",
            Self::NotReplayable => "not-replayable",
            Self::Heard => "heard",
        }
    }

    /// A code for the C side: 0 replayed, then the others in order.
    pub fn code(self) -> i32 {
        self as i32
    }

    /// The inverse of [`Self::code`].
    pub fn from_code(code: i32) -> Option<Self> {
        Some(match code {
            0 => Self::Replayed,
            1 => Self::NotKept,
            2 => Self::Params,
            3 => Self::Reads,
            4 => Self::NotReplayable,
            6 => Self::Heard,
            _ => return None,
        })
    }
}

/// One thing a kept fill did to the tree, as the door saw it.
pub(crate) enum Op {
    /// A box opened; a `Close` ends it.
    Open {
        key: Key,
        spec: Box<KeptSpec>,
    },
    Close,
    Text {
        key: Key,
        content: String,
        style: TextStyle,
    },
    Rich {
        key: Key,
        /// Each span's text beside the span with its text left empty: a
        /// `Span` is `Copy` but for the borrow, and this keeps every
        /// other field it has or gains.
        spans: Vec<(String, Span<'static>)>,
        base: TextStyle,
    },
    Canvas {
        key: Key,
        layers: crate::canvas::Layers,
        spec: Box<KeptSpec>,
    },
    Image {
        key: Key,
        id: ImageId,
        opts: ImageOpts,
        spec: Box<KeptSpec>,
    },
    /// A fragment opened; a `Close` ends it.
    Fragment {
        key: Key,
        frag: FragmentRef,
        params: Vec<f32>,
        spec: Box<KeptSpec>,
    },
    Line {
        key: Key,
        points: Vec<Vec2>,
        stroke: Stroke,
        spec: Box<KeptSpec>,
    },
    Polygon {
        key: Key,
        points: Vec<Vec2>,
        spec: Box<KeptSpec>,
    },
    Path {
        key: Key,
        ops: Vec<PathOp>,
        rule: FillRule,
        stroke: Option<Stroke>,
        turn: Option<Turn>,
        spec: Box<KeptSpec>,
    },
    Edit {
        key: Key,
        label: Box<str>,
        initial: Box<str>,
        opts: Box<EditOptions>,
        spec: Box<KeptSpec>,
    },
    /// The node under `key` is named `label` for `key_of`.
    Label {
        key: Key,
        label: Box<str>,
    },
    /// The node pushed last is at data index `i`.
    Indexed(u64),
    /// The node pushed last holds this many virtual rows (a prop list's).
    RowCount(u64),
    /// The node open now holds this many virtual rows (`Core::row_count`).
    RowCountOpen(u64),
    Hint {
        key: Key,
        text: Box<str>,
    },
    KeyFocus(Key),
    /// The host's children of a group, asked for here by an instance's
    /// fill (ADR 0060): built again on replay by the host's own builder,
    /// which the frame's placement hands in.
    Children(Box<str>),
    /// A component the fill placed, with no children of its own: placed
    /// again on replay, and filled or replayed by its own lights.
    Component {
        key: Key,
        name: Box<str>,
        props: Value,
    },
    /// A contribution slot the fill placed (ADR 0067): placed again on
    /// replay, its providers asked anew.
    Slot {
        key: Key,
        name: Box<str>,
        props: Value,
    },
    /// A memo the fill built (backlog F285), kept under its own key: a
    /// replay pushes what the memo kept. The memo's reads are the fill's
    /// too, so the fill replays only while the memo would.
    Memo(Key),
}

/// A fact of the frame a kept fill read, with what it read: the replay
/// holds only while every one reads the same.
#[derive(Clone, Debug)]
pub(crate) enum Read {
    Hover(Key, bool),
    Pressed(Key, bool),
    Drop(Key, bool),
    GroupHover(u64, bool),
    GroupPressed(u64, bool),
    // A focus read can observe the memo's own command. Its output
    // belongs to this build, including the bounded retry.
    Focus(Option<Key>, Option<u64>),
    Focused(Key, bool, Option<u64>),
    AwaitingFiles(bool, Key),
    AwaitingPaste(bool, Key),
    FocusVisible(bool),
    TabMovesFocus(bool),
    Caret(bool),
    /// The frame clock: never the same twice.
    Clock,
    Mods(crate::input::KeyMods),
    Cursor(Option<Vec2>),
    Scroll(Key, Vec2),
    ScrollGeom(Key, Option<ScrollGeometry>),
    /// A node asked for by label before anything answered to it (the
    /// fill's own, not declared yet): holds while nothing does.
    LabelMissing {
        label: Box<str>,
        origin: crate::tree::OriginId,
        ns: Key,
        guest: bool,
    },
    Layout(Key, Option<Rect>),
    /// The pointer over a node (`Core::pointer_in`, backlog C119).
    PointerIn(Key, Option<Rect>),
    TextHit(Key, Vec2, Option<crate::text::TextHit>),
    /// Whether the text under a key was cut short (`Core::text_cut`).
    TextCut(Key, bool),
    EditText(Key, Option<String>),
    /// A preflight can decide whether to build a slot at all. The slot
    /// operation itself still asks for providers again on every replay.
    SlotContributors(Box<str>, usize),
    /// The env reading handed out whole, less the clock and the caret
    /// phase it carries (see [`env_same`]).
    Env(EnvFacts),
    /// Text was measured: the same while the fonts are.
    Measure(u64),
    Svg(u64),
    /// The palette, read whole (`Core::theme`, and so `Ui::theme`, C's
    /// `kui_theme`, the bindings' theme tables) or a role by name through
    /// a token lookup: a colour drawn from it is baked into the spec the
    /// journal keeps, so a palette that differs runs the fill again. Noted
    /// once a fill, as the palette's generation, which moves only when the
    /// palette comes out different — a palette set again to what it was
    /// is no change (backlog C64).
    Theme(u64),
    /// The sizes, read as the palette is (`Core::metrics`, `kui_metrics`,
    /// a length role by name).
    Metrics(u64),
    /// A token looked up by name: the tables' revision
    /// (`Core::tokens_rev`), so a fill that painted with `$kitPanel` runs
    /// again when an origin declares its tokens anew — an add-on's skin
    /// switched, a brand loaded.
    Tokens(u64),
    /// Whether anyone chose the accent (`Core::has_accent`).
    Accent(bool),
    /// A lazy branch's decision (ADR 0069): the branch kept is the one
    /// built, so a decision that moved runs the fill again.
    Lazy(
        Key,
        Option<super::Placement>,
        Box<crate::rules::LazySpec>,
        Option<bool>,
    ),
    /// Something the core does not compare (the selection's text): a
    /// fill that read it is run every frame.
    Opaque,
}

/// [`Core::note_read_once`]'s bits: the palette, the sizes, the accent's
/// being chosen.
pub(crate) const ONCE_THEME: u8 = 1;
pub(crate) const ONCE_METRICS: u8 = 2;
pub(crate) const ONCE_ACCENT: u8 = 4;
pub(crate) const ONCE_TOKENS: u8 = 8;
pub(crate) const ONCE_IMAGE_WRITE: u8 = 16;

/// Storage passed directly from an invalidated fill to its replacement.
/// Nothing is pooled across keys or held past an abandoned fill.
#[derive(Default)]
pub(crate) struct Buffers {
    params: Value,
    ops: Vec<Op>,
    reads: Vec<Read>,
}

impl Buffers {
    fn from_kept(kept: Kept) -> Self {
        let Kept {
            params,
            ops,
            mut reads,
            ..
        } = kept;
        reads.clear();
        Self { params, ops, reads }
    }
}

/// The fill being kept, while it runs.
pub(crate) struct Recording {
    lifetime: Option<std::sync::Arc<()>>,
    slot_key: Key,
    origin: OriginId,
    params: Value,
    ops: Vec<Op>,
    /// Only this prefix has been written by the current fill. The rest
    /// supplies owned storage until overwritten or discarded at finish.
    written: usize,
    /// Through `&self` doors (`is_hovered`), so a cell.
    reads: RefCell<Vec<Read>>,
    /// The reads noted once a fill, as [`ONCE_THEME`] bits: the palette
    /// and the sizes are read by every stock widget, and one note of each
    /// is all a comparison needs.
    once: std::cell::Cell<u8>,
    taint: Option<&'static str>,
    /// The tree's length when the fill began.
    first: u32,
    /// Node ops journaled.
    nodes: u32,
    /// Nodes pushed while paused: a nested fill's, a hover hint's.
    foreign: u32,
    paused: u32,
    pause_from: u32,
}

impl Recording {
    fn new(slot_key: Key, origin: OriginId, buffers: Buffers, first: usize) -> Self {
        Self {
            slot_key,
            origin,
            lifetime: None,
            params: buffers.params,
            ops: buffers.ops,
            written: 0,
            reads: RefCell::new(buffers.reads),
            once: std::cell::Cell::new(0),
            taint: None,
            first: first as u32,
            nodes: 0,
            foreign: 0,
            paused: 0,
            pause_from: 0,
        }
    }

    fn finish(mut self, end: usize, frame: u64) -> Kept {
        let pushed = (end as u32).saturating_sub(self.first);
        if self.paused > 0 {
            self.taint = Some("a pause left open");
        } else if pushed.saturating_sub(self.foreign) != self.nodes {
            self.taint = Some("a node pushed through a door the journal does not know");
        }
        // A large branch replaced by a small one may now replay forever.
        // Keep ordinary growth slack, but release a disproportionate buffer.
        fn trim<T>(v: &mut Vec<T>) {
            if v.capacity() > 64 && v.capacity() / 4 > v.len() {
                v.shrink_to(v.len() * 2);
            }
        }
        self.ops.truncate(self.written);
        trim(&mut self.ops);
        trim(self.reads.get_mut());
        Kept {
            _lifetime: self.lifetime,
            slot_key: self.slot_key,
            origin: self.origin,
            params: self.params,
            ops: self.ops,
            reads: self.reads.into_inner(),
            taint: self.taint,
            frame,
        }
    }
}

struct MemoDeclaration {
    root: Key,
    path: Key,
    key: Key,
    scope: Key,
    placer: Key,
}

struct Condition {
    scope: Key,
    read: Read,
    site: super::when::RetrySite,
}

// A memo in a child of an already recorded fill cannot keep nodes.
// Its commands still need dependency validation for the bounded retry.
#[derive(Default)]
pub(super) struct RetryMemos {
    // The root of a materialized view, its declaration path and the
    // memo's actual runtime key. Generated wrapper nodes need not match
    // the frontend's list indices.
    declarations: Vec<MemoDeclaration>,
    confirmed: Vec<Key>,
    slot_counts: RefCell<Vec<(Box<str>, usize)>>,
    // A declaration can derive explicit dependencies from measurements
    // made by its caller, before the memo starts recording.
    measurements: RefCell<Vec<(Key, Read)>>,
    conditions: RefCell<Vec<Condition>>,
    parents: Vec<(Key, Key)>,
    uncached: Vec<(Key, Value, RefCell<Vec<Read>>)>,
}

impl RetryMemos {
    pub(super) fn clear(&mut self) {
        self.measurements.get_mut().clear();
        self.conditions.get_mut().clear();
        self.declarations.clear();
        self.confirmed.clear();
        self.slot_counts.get_mut().clear();
        self.parents.clear();
        self.uncached.clear();
    }

    pub(super) fn contains(&self, ancestor: Key, mut child: Key) -> bool {
        for &(key, parent) in self.parents.iter().rev() {
            if ancestor == child {
                return true;
            }
            if child == key {
                child = parent;
            }
        }
        ancestor == child
    }
}

/// What [`Core::memo_enter`] saved for [`Core::memo_leave`].
pub(crate) struct MemoScope {
    outer_builder: Option<Key>,
    key: Key,
    depth: usize,
    counter: u64,
    ns: (usize, Key),
    nested: bool,
    kept: bool,
}

/// What a slot kept, between frames.
pub(crate) struct Kept {
    _lifetime: Option<std::sync::Arc<()>>,
    slot_key: Key,
    origin: OriginId,
    params: Value,
    ops: Vec<Op>,
    reads: Vec<Read>,
    taint: Option<&'static str>,
    /// The frame it was kept or replayed in; one a frame behind at
    /// `finish_frame` is forgotten.
    frame: u64,
}

impl Kept {
    /// The journal a replay pushes, taken while it does.
    pub(crate) fn take_ops(&mut self) -> Vec<Op> {
        std::mem::take(&mut self.ops)
    }

    pub(crate) fn put_ops(&mut self, ops: Vec<Op>) {
        self.ops = ops;
    }

    /// How many nodes a replay pushes, for a reader.
    pub(crate) fn nodes(&self) -> usize {
        self.ops.iter().filter(|op| op.is_node()).count()
    }
}

impl Op {
    fn is_node(&self) -> bool {
        matches!(
            self,
            Self::Open { .. }
                | Self::Text { .. }
                | Self::Rich { .. }
                | Self::Canvas { .. }
                | Self::Image { .. }
                | Self::Fragment { .. }
                | Self::Line { .. }
                | Self::Polygon { .. }
                | Self::Path { .. }
                | Self::Edit { .. }
        )
    }
}

fn refill_text(buf: &mut String, content: &str) {
    content.clone_into(buf);
    if buf.capacity() > 4096 && buf.capacity() / 4 > buf.len() {
        buf.shrink_to(buf.len() * 2);
    }
}

/// Whether two env readings agree on everything but the clock and the
/// caret phase. A binding that hands the reading out whole (Lua's `env`,
/// Node's `ctx.env()`) cannot say which fields the script used, and
/// comparing those two would make every fill stale every frame; a script
/// that draws from them is one its host must not replay, and the
/// explicit doors (`Ui::now`, `Ui::caret_visible`) still note the read.
fn env_same(a: &EnvFacts, b: &EnvFacts) -> bool {
    a.env == b.env
        && a.viewport == b.viewport
        && a.scale == b.scale
        && a.focus == b.focus
        && a.focus_visible == b.focus_visible
        && a.region == b.region
        && a.tab_moves_focus == b.tab_moves_focus
        && a.platform == b.platform
}

impl Core {
    /// A memo cannot append nodes to the finished tree between frames.
    pub(crate) fn memo_building(&self) -> bool {
        self.building && !self.tree.is_empty()
    }

    /// Whether a fill is being kept right now — what every door asks
    /// before it spends anything on the journal. One load.
    #[inline]
    pub(crate) fn keeping(&self) -> bool {
        self.recording.as_ref().is_some_and(|r| r.paused == 0)
    }

    /// Whether a fill is being kept and paused: a component it placed is
    /// being filled fresh, and nothing inside that can be kept.
    pub(crate) fn recording_busy(&self) -> bool {
        self.recording.is_some()
    }

    /// Journals `op` for the fill being kept, if one is and it is not
    /// paused. Cold: the hot doors branch on [`Self::keeping`] first.
    #[cold]
    #[inline(never)]
    pub(crate) fn keep_op(&mut self, op: Op) {
        self.write_op(|slot| *slot = op);
    }

    // Reusing by position saves allocation even when keys move. Only the
    // new op is counted, and the old suffix is never exposed to replay.
    fn write_op(&mut self, write: impl FnOnce(&mut Op)) {
        let Some(r) = self.recording.as_mut().filter(|r| r.paused == 0) else {
            return;
        };
        if r.written == r.ops.len() {
            r.ops.push(Op::Close);
        }
        let slot = &mut r.ops[r.written];
        write(slot);
        r.nodes += u32::from(slot.is_node());
        r.written += 1;
    }

    #[cold]
    pub(super) fn keep_open(&mut self, key: Key, spec: &NodeSpec) {
        self.write_op(|slot| {
            if let Op::Open {
                key: old,
                spec: kept,
            } = slot
            {
                *old = key;
                let storage = SpecStorage::take(&mut kept.declared);
                kept.declared = spec.clone_reusing(storage);
                kept.spare = SpecStorage::default();
                kept.at = None;
            } else {
                *slot = Op::Open {
                    key,
                    spec: Box::new(KeptSpec::new(spec)),
                };
            }
        });
    }

    #[cold]
    pub(super) fn keep_text(&mut self, key: Key, content: &str, style: TextStyle) {
        self.write_op(|slot| {
            if let Op::Text {
                key: old,
                content: buf,
                style: prev,
            } = slot
            {
                *old = key;
                *prev = style;
                refill_text(buf, content);
            } else {
                *slot = Op::Text {
                    key,
                    content: content.into(),
                    style,
                };
            }
        });
    }

    #[cold]
    pub(super) fn keep_rich(&mut self, key: Key, spans: &[Span<'_>], base: TextStyle) {
        self.write_op(|slot| {
            let mut saved = match slot {
                Op::Rich { spans, .. } => std::mem::take(spans),
                // Most cell paragraphs have one span. Start at their
                // actual size instead of reserving several spans per cell.
                _ => Vec::with_capacity(spans.len()),
            };
            saved.truncate(spans.len());
            if saved.capacity() > 64 && saved.capacity() / 4 > spans.len() {
                saved.shrink_to(spans.len() * 2);
            }
            saved.reserve(spans.len() - saved.len());
            for (i, span) in spans.iter().enumerate() {
                let attrs = Span { text: "", ..*span };
                if let Some((text, style)) = saved.get_mut(i) {
                    refill_text(text, span.text);
                    *style = attrs;
                } else {
                    saved.push((span.text.into(), attrs));
                }
            }
            *slot = Op::Rich {
                key,
                spans: saved,
                base,
            };
        });
    }

    // A fresh component has no memo recorder. Its choice of children can
    // still depend on focus or the other exclusive request slot.
    pub(super) fn note_condition(&self, read: impl FnOnce() -> Read) {
        if self.build_pass == BuildPass::First
            && self
                .fill_frames
                .last()
                .is_some_and(|f| f.key() == self.ns_key)
        {
            let fact = read();
            self.retry_memos.conditions.borrow_mut().push(Condition {
                scope: self.ns_key,
                read: fact.clone(),
                site: self.retry_site(),
            });
            self.note_read(|| fact);
        } else {
            self.note_read(read);
        }
    }

    pub(crate) fn note_slot_count(&self, name: &str, count: usize) {
        if self.build_pass == BuildPass::First {
            let mut counts = self.retry_memos.slot_counts.borrow_mut();
            if !counts.iter().any(|(slot, _)| slot.as_ref() == name) {
                counts.push((name.into(), count));
            }
        }
        self.note_condition(|| Read::SlotContributors(name.into(), count));
    }

    pub(super) fn refresh_slot_counts(&mut self, filler: &dyn crate::slot::Fill) {
        for (slot, count) in self.retry_memos.slot_counts.get_mut() {
            *count = filler.slot_contributors(slot);
        }
    }

    pub(super) fn condition_count(&self) -> usize {
        self.retry_memos.conditions.borrow().len()
    }

    pub(super) fn declaration_confirmed(&self, key: Key) -> bool {
        self.retry_memos.confirmed.contains(&key)
    }

    pub(super) fn conditions_hold(
        &self,
        ancestors: &[Key],
        until: usize,
        checking: super::select_api::Checking,
    ) -> bool {
        // Reads after this request (including its owner's busy check)
        // cannot have determined whether it was placed.
        self.retry_memos
            .conditions
            .borrow()
            .iter()
            .take(until)
            .all(|c| {
                !ancestors.contains(&c.scope)
                    || self.declaration_confirmed(c.site.path)
                    || self.reservation_read_holds(&c.read, checking)
            })
    }

    // Only repeat the empty read at the original site. Another lazy
    // branch under the same placement competes for the slot normally.
    pub(super) fn saw_empty_before(&self, until: usize, slot: impl Fn(&Read) -> bool) -> bool {
        let site = self.retry_site();
        self.retry_memos
            .conditions
            .borrow()
            .iter()
            .take(until)
            .any(|c| c.scope == self.ns_key && site.resumes(c.site) && slot(&c.read))
    }

    pub(super) fn note_measurement(&self, read: Read) {
        if self.build_pass == BuildPass::First {
            self.retry_memos
                .measurements
                .borrow_mut()
                .push((self.ns_key, read.clone()));
        }
        self.note_condition(|| read);
    }

    /// Notes a fact of the frame the fill being kept read — and, while
    /// the frame may be built again from its tree (backlog C138), a fact
    /// any part of the build read, whoever read it.
    #[inline]
    pub(crate) fn note_read(&self, read: impl FnOnce() -> Read) {
        let kept = self.recording.as_ref().filter(|r| r.paused == 0);
        if kept.is_none()
            && self.build_pass == BuildPass::First
            && self.building_memo.is_some()
            && let Some((_, _, inputs)) = self
                .retry_memos
                .uncached
                .iter()
                .rev()
                .find(|(key, _, _)| *key == self.ns_key)
        {
            let fact = read();
            if self.reframe.logging {
                self.reframe.reads.borrow_mut().push(fact.clone());
            }
            inputs.borrow_mut().push(fact);
            return;
        }
        if kept.is_none() && !self.reframe.logging {
            return;
        }
        self.note_read_slow(kept, read());
    }

    #[cold]
    #[inline(never)]
    fn note_read_slow(&self, kept: Option<&Recording>, read: Read) {
        if self.reframe.logging {
            self.reframe.reads.borrow_mut().push(read.clone());
        }
        if let Some(r) = kept {
            r.reads.borrow_mut().push(read);
        }
    }

    /// [`Self::note_read`] for a fact read whole and often — the palette,
    /// the sizes — noted the first time the fill reads it and not again:
    /// `bit` says which, one of the `ONCE_*` bits.
    #[inline]
    pub(crate) fn note_read_once(&self, bit: u8, read: impl FnOnce() -> Read) {
        if self.build_pass == BuildPass::First && self.building_memo.is_some() && !self.keeping() {
            return self.note_read(read);
        }
        let frame = self.reframe.logging && self.reframe.once.get() & bit == 0;
        let kept = self
            .recording
            .as_ref()
            .filter(|r| r.paused == 0 && r.once.get() & bit == 0);
        if !frame && kept.is_none() {
            return;
        }
        let read = read();
        if frame {
            self.reframe.once.set(self.reframe.once.get() | bit);
            self.reframe.reads.borrow_mut().push(read.clone());
        }
        if let Some(r) = kept {
            r.once.set(r.once.get() | bit);
            r.reads.borrow_mut().push(read);
        }
    }

    /// Marks the fill being kept as one that cannot be replayed, with
    /// why: it declared something of the frame beyond its nodes, or
    /// pushed through a door the journal does not know.
    pub(crate) fn taint_kept(&mut self, why: &'static str) {
        if let Some(r) = self.recording.as_mut()
            && r.taint.is_none()
        {
            r.taint = Some(why);
        }
    }

    /// Stops journaling until [`Self::resume_keeping`]: the nodes pushed
    /// between are counted as not the fill's own (a nested fill, a hover
    /// hint the core floats), so the count check at the end still
    /// balances.
    pub(crate) fn pause_keeping(&mut self) {
        let len = self.tree.len() as u32;
        if let Some(r) = self.recording.as_mut() {
            if r.paused == 0 {
                r.pause_from = len;
            }
            r.paused += 1;
        }
    }

    pub(crate) fn resume_keeping(&mut self) {
        let len = self.tree.len() as u32;
        if let Some(r) = self.recording.as_mut()
            && r.paused > 0
        {
            r.paused -= 1;
            if r.paused == 0 {
                r.foreign += len.saturating_sub(r.pause_from);
            }
        }
    }

    /// Asks that the next fill of the instance keyed `key` be kept:
    /// `fill_instance` begins the recording when it reaches that key.
    /// Nothing happens while a fill is already being kept — a kept fill's
    /// nested instances are filled plainly.
    pub(crate) fn keep_next_instance(&mut self, key: Key, buffers: Buffers) {
        if self.recording.is_some() {
            return;
        }
        self.keep_next = Some((key, buffers));
    }

    /// Nothing filled the instance asked for: the ask lapses.
    pub(crate) fn forget_next_fill(&mut self) {
        self.keep_next = None;
    }

    /// `fill_within`'s first act: the recording begins if this is the
    /// fill asked for.
    pub(crate) fn begin_keeping(&mut self, slot: &Instance<'_>, origin: OriginId) {
        let Some((key, buffers)) = self.keep_next.take_if(|(k, _)| *k == slot.key) else {
            return;
        };
        self.layout_reuse.refilled = true;
        self.recording = Some(Recording::new(key, origin, buffers, self.tree.len()));
    }

    /// `fill_within`'s last act for the fill being kept: the journal is
    /// checked against what the tree gained and kept for the next frame.
    pub(crate) fn end_keeping(&mut self, slot: &Instance<'_>) {
        let Some(r) = self.recording.as_ref() else {
            return;
        };
        if r.slot_key != slot.key {
            return;
        }
        let kept = self
            .recording
            .take()
            .expect("checked")
            .finish(self.tree.len(), self.frame_no);
        self.kept_instances.insert(kept.slot_key, kept);
    }

    /// For whole-tree reuse the driver checks the extension registry
    /// through `Extensions::roots_unchanged_for`. A component replay has
    /// its filler in hand and compares the particular slot instead.
    pub(crate) fn reads_hold(&self, reads: &[Read]) -> bool {
        reads
            .iter()
            .all(|r| matches!(r, Read::SlotContributors(..)) || self.read_holds(r, None))
    }

    /// Whether every fill kept from this frame — replayed in it or run
    /// fresh — still reads what it read (backlog C138).
    pub(crate) fn kept_reads_hold(&self) -> bool {
        self.kept_instances
            .values()
            .all(|k| k.frame != self.frame_no || self.reads_hold(&k.reads))
    }

    /// The first fact the kept fill read that reads otherwise now, as
    /// words for the recording (backlog F212): its kind and the node it
    /// is of, never what it read — an edit's text, the pointer's place
    /// (ADR 0058, decision 2). `None` while every one holds.
    fn first_moved(
        &self,
        reads: &[Read],
        filler: Option<&dyn crate::slot::Fill>,
    ) -> Option<String> {
        let r = reads.iter().find(|r| !self.read_holds(r, filler))?;
        let (what, key) = match r {
            Read::Hover(k, _) => ("hover", Some(*k)),
            Read::Pressed(k, _) => ("pressed", Some(*k)),
            Read::Drop(k, _) => ("drop target", Some(*k)),
            Read::GroupHover(..) => ("group hover", None),
            Read::GroupPressed(..) => ("group pressed", None),
            Read::Focus(..) => ("focus", None),
            Read::AwaitingFiles(..) => ("file picker", None),
            Read::AwaitingPaste(..) => ("paste", None),
            Read::Focused(k, ..) => ("focused", Some(*k)),
            Read::FocusVisible(_) => ("focus ring", None),
            Read::TabMovesFocus(_) => ("tab moves focus", None),
            Read::Caret(_) => ("caret blink", None),
            Read::Clock => ("the clock", None),
            Read::Mods(_) => ("modifiers", None),
            Read::Cursor(_) => ("the pointer", None),
            Read::Scroll(k, _) => ("scroll", Some(*k)),
            Read::ScrollGeom(k, _) => ("scroll size", Some(*k)),
            Read::LabelMissing { .. } => ("a label answered", None),
            Read::Layout(k, _) => ("layout", Some(*k)),
            Read::PointerIn(k, _) => ("pointer in", Some(*k)),
            Read::TextHit(k, ..) => ("text hit", Some(*k)),
            Read::TextCut(k, _) => ("text cut", Some(*k)),
            Read::EditText(k, _) => ("edit text", Some(*k)),
            Read::SlotContributors(..) => ("slot contributors", None),
            Read::Env(_) => ("env", None),
            Read::Measure(_) => ("fonts", None),
            Read::Svg(_) => ("SVG asset", None),
            Read::Theme(_) => ("theme", None),
            Read::Metrics(_) => ("metrics", None),
            Read::Tokens(_) => ("tokens", None),
            Read::Accent(_) => ("accent", None),
            Read::Lazy(k, ..) => ("lazy branch", Some(*k)),
            Read::Opaque => ("a read kui does not compare", None),
        };
        Some(match key {
            Some(k) => format!("{what} {:016x}", k.0),
            None => what.to_owned(),
        })
    }

    fn retry_output(&self, output: Option<u64>) -> bool {
        self.build_pass == BuildPass::Retry && output == Some(self.frame_number())
    }

    /// Whether one fact the kept fill read still reads the same.
    fn read_holds(&self, r: &Read, filler: Option<&dyn crate::slot::Fill>) -> bool {
        match r {
            Read::Hover(k, v) => self.interaction.is_hovered(*k) == *v,
            Read::Pressed(k, v) => self.interaction.is_pressed(*k) == *v,
            Read::Drop(k, v) => self.interaction.is_drop_target(*k) == *v,
            Read::GroupHover(g, v) => self.interaction.is_group_hovered(*g) == *v,
            Read::GroupPressed(g, v) => self.interaction.is_group_pressed(*g) == *v,
            Read::Focus(k, output) => self.retry_output(*output) || self.key_focus() == *k,
            Read::AwaitingFiles(v, key) => self.picker_read_matches(*key, *v, Default::default()),
            Read::AwaitingPaste(v, key) => self.paste_read_matches(*key, *v, Default::default()),
            Read::Focused(k, v, output) => {
                self.retry_output(*output) || (self.key_focus() == Some(*k)) == *v
            }
            Read::FocusVisible(v) => self.focus_visible == *v,
            Read::TabMovesFocus(v) => self.tab_moves_focus == *v,
            Read::Caret(v) => self.edit.blink_visible() == *v,
            Read::Clock => false,
            Read::Mods(m) => self.interaction.modifiers() == *m,
            Read::Cursor(p) => self.interaction.cursor().map(|c| c.minus(self.dt_shift())) == *p,
            Read::Scroll(k, v) => self.scroll.offset(*k) == *v,
            Read::ScrollGeom(k, g) => self.scroll_geometry(*k) == *g,
            Read::LabelMissing {
                label,
                origin,
                ns,
                guest,
            } => !self.label_answers(label, *origin, *ns, *guest),
            Read::Layout(k, r) => self.layout_of_raw(*k) == *r,
            Read::PointerIn(k, r) => self.pointer_in_raw(*k) == *r,
            Read::TextHit(k, p, h) => self.text_hit_raw(*k, *p) == *h,
            Read::TextCut(k, v) => self.text.cut(*k, self.building) == *v,
            Read::EditText(k, s) => self.edit.text(*k) == *s,
            Read::SlotContributors(name, count) => {
                filler.map_or(0, |f| f.slot_contributors(name)) == *count
            }
            Read::Env(f) => env_same(f, &self.env_facts_raw()),
            Read::Measure(rev) => self.text_rev() == *rev,
            Read::Svg(rev) => self.svgs.revision == *rev,
            Read::Theme(g) => *g == self.theme_gen,
            Read::Metrics(g) => *g == self.metrics_gen,
            Read::Tokens(rev) => *rev == self.tokens_rev,
            Read::Accent(a) => self.has_accent_raw() == *a,
            Read::Lazy(k, owner, spec, built) => self.lazy_decision(*k, *owner, spec) == *built,
            Read::Opaque => false,
        }
    }

    /// The fonts' and weights' revision together: what a measurement
    /// depends on beyond its string and style.
    pub(crate) fn text_rev(&self) -> u64 {
        self.fonts_rev
            .wrapping_mul(0x9E37_79B9)
            .wrapping_add(self.weights_rev)
    }

    /// Sequence number of this window's frame, for comparison with
    /// [`UiEvent::input_frame`] when a control is rearmed. Both
    /// evaluations of a bounded build share its first input boundary.
    pub fn frame_number(&self) -> u64 {
        self.frame_no - u64::from(self.build_pass == super::BuildPass::Retry)
    }

    /// A weak handle for data a binding associates with the current
    /// recording. Replaying a memo preserves it. Rebuilding or dropping
    /// that memo invalidates it, even when the same key is reused.
    pub fn recording_lifetime(&mut self) -> Option<std::sync::Weak<()>> {
        let recording = self.recording.as_mut().filter(|r| r.paused == 0)?;
        let owner = recording.lifetime.get_or_insert_with(Default::default);
        Some(std::sync::Arc::downgrade(owner))
    }

    /// Drop the recorded component views and memos for this window.
    /// Call before building the next frame after replacing view code.
    /// Placement identities and input state survive the redraw.
    pub fn invalidate_views(&mut self) {
        self.kept_instances.clear();
    }

    pub(super) fn measurements_changed(&self, scope: Key) -> bool {
        self.retry_memos
            .measurements
            .borrow()
            .iter()
            .any(|(ns, fact)| *ns == scope && !self.read_holds(fact, None))
    }

    fn discard_memo_commands(&mut self, key: Key, changed_read: bool) {
        // A focus move is ordered against earlier declarations. In the
        // unchanged prefix a one-shot may consume its own trigger flag.
        // Deferred replies, however, must always match the final inputs.
        if changed_read
            || self.tree.len() > self.retry_from
            || self.measurements_changed(self.ns_key)
            // A forwarded group lays out in a new namespace while its
            // declarations still come from the placer's view.
            || (self.ns_key != self.label_ns && self.measurements_changed(self.label_ns))
        {
            self.retry_focus.retain(|r| r.site.memo != Some(key));
        }
        self.timer_changes.retain(|r| r.site.memo != Some(key));
        self.retry_picker.take_if(|r| r.discard_memo(key));
        self.retry_paste.take_if(|r| r.discard_memo(key));
    }

    /// Associate a materialized memo declaration with its runtime key.
    /// A renderer that returns a list can validate the whole list before
    /// calling the first deferred builder on retry.
    #[doc(hidden)]
    pub fn note_memo_declaration(&mut self, root: Key, path: Key, child: Key) {
        if self.build_pass == BuildPass::First
            && (self.retry_picker.is_some() || self.retry_paste.is_some())
        {
            let key = self.memo_key(child);
            if self.reservation_in(key) {
                self.retry_memos.declarations.push(MemoDeclaration {
                    root,
                    path,
                    key,
                    scope: self.ns_key,
                    placer: self.label_ns,
                });
            }
        }
    }

    /// Inspect only already-materialized declarations, without invoking
    /// lazy builders. A missing declaration releases its slot as well.
    #[doc(hidden)]
    pub fn preview_memo_inputs<E>(
        &mut self,
        root: Key,
        inspect: impl FnOnce() -> Result<Vec<(Key, Value)>, E>,
    ) -> Result<(), E> {
        if self.build_pass != BuildPass::Retry
            || !(self.has_request_in(root)
                || self.retry_memos.declarations.iter().any(|d| d.root == root))
        {
            return Ok(());
        }
        let inputs = inspect()?;
        self.release_omitted_requests(root, &inputs);
        // This builder has returned its declarations. Changes made by a
        // sibling while lowering the table cannot alter the decision it
        // already made. Still validate nested builders as they return.
        self.retry_memos.confirmed.push(self.retry_site().path);
        for i in (0..self.retry_memos.declarations.len()).rev() {
            if self.retry_memos.declarations[i].root != root {
                continue;
            }
            let MemoDeclaration { path, key, .. } = self.retry_memos.declarations.swap_remove(i);
            let prior = self.declared_inputs(key);
            if !inputs
                .iter()
                .any(|(address, deps)| *address == path && Some(deps) == prior)
            {
                self.release_memo_reservations(key);
            }
        }
        Ok(())
    }

    fn declared_inputs(&self, key: Key) -> Option<&Value> {
        self.kept_instances
            .get(&key)
            .map(|kept| &kept.params)
            .or_else(|| {
                self.retry_memos
                    .uncached
                    .iter()
                    .find(|(id, _, _)| *id == key)
                    .map(|(_, deps, _)| deps)
            })
    }

    fn declaration_may_change(&self, declaration: &MemoDeclaration) -> bool {
        // A memo with no explicit inputs can depend only on its own
        // recorded reads. A measurement rendered beside it is irrelevant.
        let has_inputs = match self.declared_inputs(declaration.key) {
            None | Some(Value::Null) => false,
            Some(Value::List(v)) => !v.is_empty(),
            Some(Value::Map(v)) => !v.is_empty(),
            _ => true,
        };
        has_inputs
            && (self.measurements_changed(declaration.scope)
                || (declaration.placer != declaration.scope
                    && self.measurements_changed(declaration.placer)))
    }

    fn memo_reads_changed(&self, reads: &[Read], filler: Option<&dyn crate::slot::Fill>) -> bool {
        reads.iter().any(|read| {
            !matches!(read, Read::Clock | Read::Opaque) && !self.read_holds(read, filler)
        })
    }

    pub(crate) fn check_memo_inputs(
        &mut self,
        key: Key,
        deps: &Value,
        can_keep: bool,
        filler: Option<&dyn crate::slot::Fill>,
    ) {
        match self.build_pass {
            BuildPass::First => {
                if let Some(parent) = self.building_memo {
                    self.retry_memos.parents.push((key, parent));
                }
                if !can_keep {
                    self.retry_memos
                        .uncached
                        .push((key, deps.clone(), RefCell::default()));
                }
            }
            BuildPass::Retry => {
                if let Some((_, prior, reads)) =
                    self.retry_memos.uncached.iter().find(|(k, _, _)| *k == key)
                {
                    let changed = self.memo_reads_changed(&reads.borrow(), filler);
                    if changed || prior != deps {
                        self.discard_memo_commands(key, changed);
                    }
                }
            }
            BuildPass::Single => {}
        }
    }

    fn reservation_read_holds(&self, read: &Read, checking: super::select_api::Checking) -> bool {
        match read {
            Read::Clock | Read::Opaque => true,
            Read::SlotContributors(name, count) => self
                .retry_memos
                .slot_counts
                .borrow()
                .iter()
                .find(|(slot, _)| slot == name)
                .is_none_or(|(_, actual)| actual == count),
            Read::AwaitingFiles(v, k) => self.picker_read_matches(*k, *v, checking),
            Read::AwaitingPaste(v, k) => self.paste_read_matches(*k, *v, checking),
            _ => self.read_holds(read, None),
        }
    }

    // An earlier sibling can change focus or queue another request
    // during the retry. Check the reservation when it would block that
    // sibling. A parent that no longer draws the requester also frees
    // the slot, without cancelling a child that does reappear.
    pub(super) fn reservation_holds(
        &self,
        mut key: Key,
        checking: super::select_api::Checking,
    ) -> bool {
        let valid = |reads: &[Read]| {
            reads
                .iter()
                .all(|read| self.reservation_read_holds(read, checking))
        };
        let holds = |k| {
            if self.declaration_confirmed(k) {
                return true;
            }
            // A later component may not have returned its declarations
            // yet. Its measurements still describe the provisional tree.
            if self
                .retry_memos
                .declarations
                .iter()
                .any(|d| d.key == k && self.declaration_may_change(d))
            {
                return false;
            }
            self.kept_instances
                .get(&k)
                .is_none_or(|kept| valid(&kept.reads))
                && self
                    .retry_memos
                    .uncached
                    .iter()
                    .filter(|(id, _, _)| *id == k)
                    .all(|(_, _, reads)| valid(&reads.borrow()))
        };
        if !holds(key) {
            return false;
        }
        for &(child, parent) in self.retry_memos.parents.iter().rev() {
            if child == key {
                if !holds(parent) {
                    return false;
                }
                key = parent;
            }
        }
        true
    }

    /// A replay takes the journal intact. A fresh fill gets only the
    /// storage with its props updated. An event always forces a fresh fill.
    pub(crate) fn take_replayable_instance(
        &mut self,
        key: Key,
        props: &Value,
        heard: bool,
        filler: Option<&dyn crate::slot::Fill>,
    ) -> Result<Kept, (FillAnswer, Option<String>, Buffers)> {
        let Some(kept) = self.kept_instances.remove(&key) else {
            let answer = if heard {
                FillAnswer::Heard
            } else {
                FillAnswer::NotKept
            };
            let buffers = Buffers {
                params: props.clone(),
                ..Default::default()
            };
            return Err((answer, None, buffers));
        };
        if self.build_pass == BuildPass::Retry {
            let changed = self.memo_reads_changed(&kept.reads, filler);
            if changed || kept.params != *props {
                self.discard_memo_commands(key, changed);
            }
        }
        let (answer, why) = if heard {
            (FillAnswer::Heard, None)
        } else if let Some(why) = kept.taint {
            (FillAnswer::NotReplayable, Some(why.to_owned()))
        } else if kept.params != *props {
            (FillAnswer::Params, None)
        } else if let Some(moved) = self.first_moved(&kept.reads, filler) {
            (FillAnswer::Reads, Some(moved))
        } else {
            return Ok(kept);
        };
        let mut buffers = Buffers::from_kept(kept);
        buffers.params.clone_from(props);
        Err((answer, why, buffers))
    }

    /// Pushes the kept fill's nodes again as the fill of `slot`, under
    /// the origin that made them, `filler` answering the components it
    /// places inside and the host's `children` building their groups
    /// again where the kept fill asked for them; then keeps it for the
    /// frame after.
    pub(crate) fn replay_instance(
        &mut self,
        slot: &Instance<'_>,
        mut kept: Kept,
        filler: Option<&mut dyn crate::slot::Fill>,
        children: &mut dyn crate::slot::Children,
    ) {
        let start = self.tree.len();
        let origin = kept.origin;
        let mut ops = std::mem::take(&mut kept.ops);
        self.fill_instance(slot, origin, filler, children, |ui| {
            for op in &mut ops {
                replay_op(ui, op);
            }
        });
        self.note_layout_replay(start);
        kept.ops = ops;
        kept.frame = self.frame_no;
        self.kept_instances.insert(slot.key, kept);
    }

    /// At `begin_frame`: no fill is being kept yet.
    pub(crate) fn replay_begin_frame(&mut self) {
        self.layout_reuse.replayed = false;
        self.layout_reuse.candidate = None;
        self.layout_reuse.refilled = false;
        self.recording = None;
        self.suspended.clear();
        self.keep_next = None;
    }

    /// Recover only storage, never state, just before the old tree is
    /// discarded. A departure needs the tree intact, so that frame uses
    /// ordinary cloning. Clearing every index even then prevents a later
    /// frame from treating a previous tree's position as a live node.
    #[inline(never)]
    pub(super) fn recycle_replayed_storage(&mut self, preserve_tree: bool) {
        for kept in self.kept_instances.values_mut() {
            for op in &mut kept.ops {
                let (key, spec) = match op {
                    Op::Open { key, spec }
                    | Op::Canvas { key, spec, .. }
                    | Op::Image { key, spec, .. }
                    | Op::Fragment { key, spec, .. }
                    | Op::Line { key, spec, .. }
                    | Op::Polygon { key, spec, .. }
                    | Op::Path { key, spec, .. }
                    | Op::Edit { key, spec, .. } => (key, spec),
                    _ => continue,
                };
                if let Some(at) = spec.at.take()
                    && !preserve_tree
                    && self.tree.keys.get(at) == Some(key)
                {
                    spec.spare = SpecStorage::take(&mut self.tree.specs[at]);
                }
            }
        }
    }

    /// At `finish_frame`: an instance not placed this frame forgets what
    /// it kept, as its props were never retained either.
    pub(crate) fn replay_finish_frame(&mut self) {
        let now = self.frame_no;
        self.kept_instances.retain(|_, k| k.frame == now);
    }

    /// A memo's way in (backlog F285): the scope its nodes are built in -
    /// keyed under `key` as a fill's are, its sibling count left where it
    /// was - and, given buffers, its recording begun. Nested in a
    /// fill being kept, the memo is one op of it, and the fill is set
    /// aside until [`Self::memo_leave`]; inside a fill that cannot keep it
    /// (a component placed in a kept fill), it is built and not kept.
    pub(crate) fn memo_enter(&mut self, key: Key, buffers: Option<Buffers>) -> MemoScope {
        self.layout_reuse.refilled |= buffers.is_some();
        let nested = self.keeping();
        if nested {
            self.keep_op(Op::Memo(key));
            self.pause_keeping();
            let outer = self.recording.take().expect("keeping");
            self.suspended.push(outer);
        }
        let depth = self.stack.len();
        let mut scope = MemoScope {
            outer_builder: self.building_memo,
            key,
            depth,
            counter: self.counters.last().copied().unwrap_or(0),
            ns: (self.ns_depth, self.ns_key),
            nested,
            kept: false,
        };
        self.building_memo = buffers.is_some().then_some(key);
        (self.ns_depth, self.ns_key) = (depth, key);
        if self.build_pass == BuildPass::Retry {
            self.resume_commands();
        }
        if let Some(c) = self.counters.last_mut() {
            *c = 0;
        }
        if let Some(buffers) = buffers
            && self.recording.is_none()
        {
            self.recording = Some(Recording::new(key, self.origin, buffers, self.tree.len()));
            scope.kept = true;
        }
        scope
    }

    /// A memo's way out: what it left open closed (and said), its
    /// recording checked and kept - not when its body `failed` - the
    /// scope put back, and - nested - the fill around it resumed with the
    /// memo's reads and taint as its own.
    pub(crate) fn memo_leave(&mut self, scope: MemoScope, failed: bool) {
        if self.stack.len() > scope.depth {
            let open = self.stack.len() - scope.depth;
            self.diag
                .raise(crate::diag::unbalanced_memo(scope.key, open));
            self.discard_open_nodes(scope.depth);
        }
        // Take even on failure, so a partial journal cannot escape.
        if scope.kept
            && let Some(r) = self.recording.take()
            && !failed
        {
            let kept = r.finish(self.tree.len(), self.frame_no);
            self.kept_instances.insert(kept.slot_key, kept);
        }
        if let Some(c) = self.counters.last_mut() {
            *c = scope.counter;
        }
        self.building_memo = scope.outer_builder;
        (self.ns_depth, self.ns_key) = scope.ns;
        if scope.nested {
            self.recording = self.suspended.pop();
            self.resume_keeping();
            if let Some(r) = self.recording.as_mut() {
                let child = self.kept_instances.get(&scope.key);
                if let Some(k) = child {
                    r.reads.get_mut().extend_from_slice(&k.reads);
                }
                if r.taint.is_none() && child.is_none_or(|k| k.taint.is_some()) {
                    r.taint = Some("a memo inside it cannot be replayed");
                }
            }
        }
    }

    /// Takes what the memo at `key` kept, if it kept anything, whatever
    /// its deps: a fill replaying the memo's op knows its deps held.
    pub(crate) fn take_kept_memo(&mut self, key: Key) -> Option<Kept> {
        self.kept_instances.remove(&key)
    }

    /// Puts back what a replayed memo kept, for the frame after.
    pub(crate) fn keep_again(&mut self, mut kept: Kept) {
        kept.frame = self.frame_no;
        self.kept_instances.insert(kept.slot_key, kept);
    }

    /// How many nodes the instance at `key` kept, if it kept any.
    pub fn instance_kept_nodes(&self, key: Key) -> Option<usize> {
        self.kept_instances.get(&key).map(Kept::nodes)
    }
}

/// One journaled op, through the door it came in by — the node under the
/// key it had, the spec as it was declared, so hover, accent and easing
/// are resolved for this frame as a fresh fill's would be.
pub(crate) fn replay_op(ui: &mut Ui<'_>, op: &mut Op) {
    let core = ui.core();
    match op {
        Op::Open { key, spec } => {
            spec.replay(core, *key, |core, spec| core.open_with_key(*key, spec))
        }
        Op::Close => core.close(),
        Op::Text {
            key,
            content,
            style,
        } => core.text_with_key(*key, content, *style),
        Op::Rich { key, spans, base } => {
            let mut borrowed = smallvec::SmallVec::<[Span<'_>; 4]>::with_capacity(spans.len());
            borrowed.extend(spans.iter().map(|(text, s)| Span { text, ..*s }));
            core.rich_text_with_key(*key, &borrowed, *base);
        }
        Op::Canvas { key, layers, spec } => spec.replay(core, *key, |core, spec| {
            core.canvas_with_key(*key, layers.clone(), spec)
        }),
        Op::Image {
            key,
            id,
            opts,
            spec,
        } => spec.replay(core, *key, |core, spec| {
            core.image_with_key(*key, *id, *opts, spec)
        }),
        Op::Fragment {
            key,
            frag,
            params,
            spec,
        } => spec.replay(core, *key, |core, spec| {
            core.fragment_with_key(*key, *frag, params, spec)
        }),
        Op::Line {
            key,
            points,
            stroke,
            spec,
        } => spec.replay(core, *key, |core, spec| {
            core.line_with_key(*key, points, stroke, spec)
        }),
        Op::Polygon { key, points, spec } => spec.replay(core, *key, |core, spec| {
            core.polygon_with_key(*key, points, spec)
        }),
        Op::Path {
            key,
            ops,
            rule,
            stroke,
            turn,
            spec,
        } => spec.replay(core, *key, |core, spec| {
            core.path_with_key(*key, ops, *rule, *stroke, *turn, spec)
        }),
        Op::Edit {
            key,
            label,
            initial,
            opts,
            spec,
        } => spec.replay(core, *key, |core, spec| {
            core.text_edit(label, initial, opts, spec);
        }),
        Op::Label { key, label } => core.note_label(*key, label),
        Op::Indexed(i) => {
            if let Some(at) = core.tree.len().checked_sub(1) {
                core.tree.indexed.push((at as u32, *i));
            }
        }
        Op::RowCount(n) => {
            if let Some(at) = core.tree.len().checked_sub(1) {
                core.tree.row_counts.push((at as u32, *n));
            }
        }
        Op::RowCountOpen(n) => {
            let at = core.current();
            core.tree.row_counts.push((at, *n));
        }
        Op::Hint { key, text } => core.hint(*key, &**text),
        Op::KeyFocus(key) => core.set_key_focus(Some(*key)),
        Op::Children(group) => ui.children(group),
        Op::Component { key, name, props } => {
            ui.component_at(*key, name, props);
        }
        Op::Slot { key, name, props } => {
            ui.slot_at(Some(*key), name, props);
        }
        Op::Memo(key) => ui.memo_replay(*key),
    }
}

#[cfg(test)]
mod recycling_tests {
    use super::*;

    #[test]
    fn every_non_box_restores_its_own_declaration_into_the_previous_storage() {
        let mut core = Core::new();
        let image = core.resources.add_image(1, 1, vec![255; 4]);
        let fragment = core.add_fragment(
            "fn fragment(in: FragmentIn, params: array<vec4<f32>, 4>) -> vec4<f32> { return params[0]; }"
        ).unwrap();
        let path = crate::Path::new()
            .move_to(0., 0.)
            .line_to(10., 0.)
            .line_to(0., 10.)
            .close();
        let points = [Vec2::new(0., 0.), Vec2::new(10., 0.), Vec2::new(0., 10.)];
        let labels = [
            "image", "canvas", "fragment", "line", "polygon", "path", "edit",
        ];
        let body = |ui: &mut Ui<'_>| {
            let spec = |i: usize| {
                NodeSpec::row()
                    .size(20., 10.)
                    .label(labels[i])
                    .on_click(Value::Int(i as i64))
            };
            ui.image(image, spec(0));
            ui.canvas(&[], spec(1));
            ui.fragment(fragment, &[], spec(2));
            ui.line(
                points[0],
                points[1],
                Stroke::new(1., crate::Color::WHITE),
                spec(3),
            );
            ui.polygon(&points, spec(4));
            ui.path(&path, spec(5));
            ui.text_edit("field", "seed", &EditOptions::default(), spec(6));
        };
        let mut addresses = Vec::new();
        for frame in 0..4 {
            let mut ui = core.frame(Size::new(200., 200.), 1.);
            // Move the entire replay range between frames.
            if frame % 2 == 1 {
                ui.leaf(NodeSpec::row().label("sibling"));
            }
            assert_eq!(ui.memo("all", &Value::Null, body).replayed(), frame > 0);
            ui.finish();
            let start = 1 + frame % 2;
            let nodes = &mut core.tree.specs[start..];
            assert_eq!(nodes.len(), labels.len());
            for (i, spec) in nodes.iter_mut().enumerate() {
                assert_eq!(spec.access().label.as_deref(), Some(labels[i]));
                assert_eq!(spec.events().on_click(), Some(&Value::Int(i as i64)));
                let address = std::ptr::from_ref(spec.access());
                if frame == 1 {
                    addresses.push(address);
                } else if frame >= 2 {
                    assert_eq!(address, addresses[i]);
                }
                spec.access_mut().label = Some("resolved".into());
            }
        }
    }

    #[test]
    fn an_exit_keeps_the_previous_trees_event_storage_intact() {
        let mut core = Core::new();
        let body = |ui: &mut Ui<'_>| {
            ui.leaf(
                NodeSpec::row()
                    .size(40.0, 20.0)
                    .on_click(Value::map([("kind", Value::str("leave"))]))
                    .exit(crate::Enter::default()),
            );
        };
        for _ in 0..3 {
            let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
            ui.memo("exit", &Value::Null, body);
            ui.finish();
        }
        let before = core.tree.specs[1].events.as_deref().unwrap() as *const crate::spec::EventSpec;
        let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
        let prev = &ui.core().prev_tree;
        assert_eq!(
            prev.specs[1].events.as_deref().unwrap() as *const crate::spec::EventSpec,
            before
        );
        assert_eq!(ui.memo("exit", &Value::Null, body), FillAnswer::Replayed);
        ui.finish();
        assert_eq!(
            core.tree.specs[1]
                .events()
                .on_click()
                .unwrap()
                .get_str("kind"),
            Some("leave")
        );
    }
}
