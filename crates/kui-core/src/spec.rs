//! [`NodeSpec`] and [`TextStyle`]: everything a node and a text declare,
//! as plain data with a builder.
//!
//! A `NodeSpec` is the contract every frontend lowers into, whether a Rust
//! builder chain, a Lua table or a JSX element. It groups the layout
//! ([`LayoutSpec`]: sizing, direction, padding, gap, alignment, overflow),
//! the look ([`VisualStyle`]: background, border, radius, shadow, opacity)
//! and, boxed because most nodes declare none of it, the events, animation,
//! accessibility and interaction styling. Every builder method sets one of
//! those fields; the field docs below say what each means.
//!
//! ```rust
//! use kui_core::{Align, Color, NodeSpec, Sizing, TextStyle, TextWrap};
//!
//! // A card: grows across its parent, fits its content down, 12 px padding
//! // and gap, rounded, with a hover background and a click payload.
//! let card = NodeSpec::column()
//!     .width(Sizing::GROW)
//!     .pad(12.0)
//!     .gap(8.0)
//!     .bg(Color::hex(0x1e2230ff))
//!     .hover_bg(Color::hex(0x262b3aff))
//!     .radius(8.0)
//!     .on_click("open-card");
//!
//! // A toolbar row: fixed height, children centred across it.
//! let toolbar = NodeSpec::row().size(Sizing::GROW, 36.0).cross_align(Align::Center);
//!
//! // A one-line title, cut with an ellipsis when it does not fit.
//! let title = TextStyle::new(16.0).ellipsis().color(Color::WHITE);
//! let code = TextStyle::new(13.0).mono().wrap(TextWrap::Glyph);
//!
//! assert_eq!(card.layout.padding.l, 12.0);
//! assert!(card.events().on_click().is_some());
//! assert_eq!(toolbar.layout.height, Sizing::Fixed(36.0));
//! assert_eq!(title.max_lines, 0); // `ellipsis` alone means one line
//! assert!(title.ellipsis && code.wrap == TextWrap::Glyph);
//! ```

pub(crate) mod storage;

use crate::anim::{Easing, Repeat, Transition};
use crate::color::Color;
use crate::cursor::CursorShape;
use crate::enter::Enter;
use crate::geom::Edges;
use crate::input::Buttons;
use crate::keyframes::Keyframe;
use crate::value::Value;
use crate::window::{WindowButton, WindowRole};
use smallvec::SmallVec;

pub use crate::access::{Label, Live, Role};

/// How a node sizes one axis. A plain number converts to `Fixed`, so
/// `.width(120.0)` and `.width(Sizing::Fixed(120.0))` are the same.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sizing {
    /// Size to content.
    #[default]
    Fit,
    /// Share leftover space, weighted by factor.
    Grow(f32),
    /// Absolute logical pixels.
    Fixed(f32),
    /// Fraction of the parent's content box (0.0..=1.0).
    Percent(f32),
    /// A size expression resolved against the parent's content box, the
    /// box a `Percent` takes its cut of: `"clamp(400px, 80%, 1000px)"`
    /// (see [`crate::calc`]). Layout treats it as it treats a `Percent`:
    /// nothing in the fit pass, its size once the parent's is known, and
    /// a parent that overflows shrinks it as it would one.
    Calc(crate::calc::Calc),
}

/// What a `min_width` / `max_width` / `min_height` / `max_height`
/// declares: px, the node's own fit size (a min only), or a size
/// expression that layout resolves against the parent's content box when
/// it sizes the node. Until then a calc bound clamps like none, as a
/// percentage clamp does in CSS's intrinsic sizing.
///
/// A calc clamp rides in the clamp's own `f32` as a negative, the way
/// [`Min::FIT`] does (`min_w` below -1, [`Min::calc`]; `max_w` below 0,
/// [`max_calc`]), and layout writes the resolved px over it. A reader
/// after layout reads a number; one before it goes through
/// [`LayoutSpec::max_w_px`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bound {
    Px(f32),
    Fit,
    Calc(crate::calc::Calc),
}

/// A ceiling that is a size expression, as `max_w` / `max_h` hold it
/// until layout resolves it: -1 minus its number.
pub fn max_of_calc(c: crate::calc::Calc) -> f32 {
    -1.0 - c.id() as f32
}

/// A px ceiling as `max_w` / `max_h` hold it: never below zero, so a
/// negative there is only ever [`max_of_calc`]'s. A negative or `NaN`
/// ceiling is a ceiling of 0. Every binding's max clamp reaches the field
/// through [`NodeSpec::max_width`] / [`NodeSpec::max_height`], which call
/// this.
pub fn px_ceiling(px: f32) -> f32 {
    // `f32::max` takes the other operand over a `NaN`.
    px.max(0.0)
}

/// The size expression a `max_w` / `max_h` waits on, if it is one.
pub fn max_calc(v: f32) -> Option<crate::calc::Calc> {
    (v < 0.0)
        .then(|| crate::calc::Calc::from_id((-v - 1.0) as u32))
        .flatten()
}

impl From<f32> for Bound {
    fn from(px: f32) -> Self {
        Bound::Px(px)
    }
}

impl From<Min> for Bound {
    fn from(m: Min) -> Self {
        if m.is_fit() {
            Bound::Fit
        } else if let Some(c) = m.as_calc() {
            Bound::Calc(c)
        } else if m.is_auto() {
            // Undeclared stays undeclared through `min_width`.
            Bound::Px(-0.0)
        } else {
            Bound::Px(m.resolved())
        }
    }
}

/// A lower clamp on one axis: a number of logical px, or the node's own
/// fit size on that axis ([`Min::FIT`], `minWidth: "fit"` in the
/// bindings). `FIT` is what lets a `Grow` child keep a content floor, like
/// CSS's `flex: 1 0 auto`: tabs split a bar evenly while they fit and sit
/// at their label's width, scrolling, once they do not. Layout resolves it
/// to a number in the fit pass of its axis, so every later clamp reads
/// one; until then it clamps like no floor at all.
///
/// Undeclared is [`Min::AUTO`], which clamps as 0 everywhere but one
/// place: a child giving in an overflowing row that holds a share of the
/// room, where it is CSS's `min-width: auto`, the child's min-content. A
/// declared 0 (`Min::px(0.0)`) is no floor there either, as CSS's
/// `min-width: 0` is how a flex item is let go below its content.
///
/// Stored as one `f32` with `FIT` and a calc as negatives (the form the
/// C struct's `min_w` takes too), because `LayoutSpec` is copied per node
/// per frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Min(f32);

impl Default for Min {
    fn default() -> Self {
        Min::AUTO
    }
}

impl Min {
    /// The node's own fit size on this axis.
    pub const FIT: Min = Min(-1.0);

    /// No floor declared: the node's min-content where a share of the room
    /// gives in CSS's way and down a column of fit children; 0 across a
    /// run of fit children alone, across a column, where a fit node is
    /// held to the column's box, and for a node that scrolls or clips.
    /// Negative zero, so it is 0 to every clamp and to `==`, and told
    /// apart from a declared 0 by its sign alone ([`Min::is_auto`]).
    pub const AUTO: Min = Min(-0.0);

    /// A floor of `v` logical px; a negative (or `NaN`) is a floor of 0,
    /// declared — no automatic one either.
    pub fn px(v: f32) -> Min {
        Min(if v > 0.0 { v } else { 0.0 })
    }

    /// Whether no floor was declared ([`Min::AUTO`]).
    pub fn is_auto(self) -> bool {
        self.0 == 0.0 && self.0.is_sign_negative()
    }

    /// Whether this is the unresolved fit floor.
    pub fn is_fit(self) -> bool {
        self.0 == Min::FIT.0
    }

    /// A floor that is a size expression, until layout resolves it: -2
    /// minus its number, below `FIT`'s -1.
    pub fn calc(c: crate::calc::Calc) -> Min {
        Min(-2.0 - c.id() as f32)
    }

    /// The size expression this floor waits on, if it is one.
    pub fn as_calc(self) -> Option<crate::calc::Calc> {
        (self.0 <= -2.0)
            .then(|| crate::calc::Calc::from_id((-self.0 - 2.0) as u32))
            .flatten()
    }

    /// Whether layout has yet to resolve this floor — a `FIT` or a calc,
    /// the negatives — without asking the table which calc it is.
    pub(crate) fn deferred(self) -> bool {
        self.0 < 0.0
    }

    /// The clamp as a number: the px it holds, or 0 for a `FIT` or a calc
    /// layout has not resolved yet (nothing to floor at).
    pub fn resolved(self) -> f32 {
        if self.0 > 0.0 { self.0 } else { 0.0 }
    }
}

impl From<f32> for Min {
    fn from(v: f32) -> Self {
        Min::px(v)
    }
}

/// A number is that many logical px, so `.width(120.0)` is
/// `.width(Sizing::Fixed(120.0))`, the way `min_width(120.0)` already read.
impl From<f32> for Sizing {
    fn from(px: f32) -> Self {
        Sizing::Fixed(px)
    }
}

impl Sizing {
    /// `Grow(1.0)`: an equal share of the leftover space, the weight
    /// nearly every grow declares.
    pub const GROW: Sizing = Sizing::Grow(1.0);
}

impl Sizing {
    /// The sizing the way a spec spells it — `fit`, `grow(1)`, `120px`,
    /// `50%` — for a reader: the devtools' inspector and a `nodes()` row.
    pub fn describe(self) -> String {
        match self {
            Sizing::Fit => "fit".into(),
            Sizing::Grow(w) => format!("grow({w})"),
            Sizing::Fixed(px) => format!("{px}px"),
            Sizing::Percent(p) => format!("{}%", p * 100.0),
            Sizing::Calc(c) => c.describe(),
        }
    }

    /// The animatable number inside: a grow factor, a px size, a fraction.
    /// None for `Fit` and a `Calc`, which have nothing to ease.
    pub fn amount(self) -> Option<f32> {
        match self {
            Sizing::Fit | Sizing::Calc(_) => None,
            Sizing::Grow(v) | Sizing::Fixed(v) | Sizing::Percent(v) => Some(v),
        }
    }

    /// The same form with a different amount (`Fit` and a `Calc` stay).
    pub fn with_amount(self, v: f32) -> Self {
        match self {
            Sizing::Fit => Sizing::Fit,
            Sizing::Calc(c) => Sizing::Calc(c),
            Sizing::Grow(_) => Sizing::Grow(v),
            Sizing::Fixed(_) => Sizing::Fixed(v),
            Sizing::Percent(_) => Sizing::Percent(v),
        }
    }
}

/// Which way a container stacks its children.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dir {
    Row,
    #[default]
    Column,
}

impl Dir {
    /// The `dir` row's spelling.
    pub fn name(self) -> &'static str {
        match self {
            Dir::Row => "row",
            Dir::Column => "column",
        }
    }
}

/// Where children sit along an axis, and where a float attaches.
///
/// The first three apply to every axis. The rest each mean something on
/// one axis only: the three spreads on `main_align`, `Baseline` on a row's
/// `cross_align`. Anywhere else one lays out as `Start`
/// (`SpaceAround`/`SpaceEvenly` as `Center`), with an `align-ignored`
/// warning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    /// Main axis: the free space goes between the children, none at the
    /// ends — CSS's `space-between`. One child sits at the start.
    SpaceBetween,
    /// Main axis: each child gets an equal share of the free space, half
    /// on either side, so the ends get half what a gap does — CSS's
    /// `space-around`. One child is centred.
    SpaceAround,
    /// Main axis: the free space splits into equal gaps between the
    /// children and at both ends — CSS's `space-evenly`. One child is
    /// centred.
    SpaceEvenly,
    /// A row's cross axis: the first baselines of the children's text line
    /// up, so a label and a larger value on one row read as one line. A
    /// child with no text inside it aligns by its bottom edge; a `grow` or
    /// percent height fills the line and sits at its top.
    Baseline,
}

impl Align {
    /// The `align` rows' spelling (`schema::ALIGNS`).
    pub fn name(self) -> &'static str {
        crate::schema::ALIGNS[self as usize]
    }
}

/// What a floating node is positioned against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FloatAnchor {
    /// The parent node's border box.
    #[default]
    Parent,
    /// The whole viewport.
    Viewport,
    /// The border box of the node `Key` names, wherever it is in the
    /// tree, even after this one in preorder: such a float is laid out
    /// again in a sixth pass once its anchor is placed. What a devtools
    /// tab's content is: built in the app's part of the tree, shown over
    /// the panel's tab body. No binding spells it; the core builds it.
    Node(crate::key::Key),
}

/// Takes a node out of flex flow: it does not consume space in its parent,
/// sizes Grow/Percent against its anchor, and is positioned by attach
/// points. It paints as a layer of its own, above the in-flow tree and
/// every float that opened before it and under every one that opened
/// after, and takes input in the same order. One anchored to its parent
/// that does not [`FloatConfig::escape`] is its box's content: it opens
/// just above the floats the same layer holds already, not over a dialog
/// that opened before it (backlog F257).
///
/// What it paints is cut where its parent's content is (ADR 0074): one
/// anchored to its parent is held by the nearest box above it that clips
/// or scrolls, as a child is, unless it declares
/// [`FloatConfig::escape`] — a menu, a popover, a tooltip. One anchored
/// to the viewport or to another node is placed against something other
/// than its parent and leaves its ancestors' clips with it.
///
/// ```rust
/// use kui_core::{Align, FloatConfig, NodeSpec};
///
/// let tooltip = NodeSpec::column().float(FloatConfig::below().fit().escaping());
/// let toast = NodeSpec::row().float(FloatConfig::viewport().inside(Align::End, Align::End).offset(-16.0, -16.0));
/// assert!(tooltip.layout.float.unwrap().fit);
/// assert_eq!(toast.layout.float.unwrap().offset.x, -16.0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloatConfig {
    pub anchor: FloatAnchor,
    /// Attach point on the anchor rect (horizontal, vertical).
    pub anchor_point: (Align, Align),
    /// Attach point on the floating node itself.
    pub self_point: (Align, Align),
    /// Extra offset applied after attaching, logical px.
    pub offset: Vec2Offset,
    /// Keep the float on screen: if the attached placement leaves the
    /// viewport on an axis, mirror the attachment across the anchor on that
    /// axis (below ↔ above, after ↔ before) when that fits better, then
    /// clamp whatever still overflows. Tooltips/menus want this.
    ///
    /// This is the in-window approximation of an OS popup: a float costs
    /// one tree, one hit list and one draw call. What it cannot do is leave
    /// the window, so a dropdown taller than the viewport, or a menu with
    /// nowhere in-window to go, is clamped rather than placed.
    pub fit: bool,
    /// Leave every ancestor's clip (ADR 0074): what a menu, a popover or
    /// a tooltip hung off a control in a scroller says, so it shows whole
    /// past the scroller's edge and over the bar beside it. Without it a
    /// float anchored to its parent takes the clip a child of the parent
    /// takes: the parent's own rect when the parent clips or scrolls, else
    /// the clip it was given, the nearest clipping or scrolling
    /// ancestor's — so a focus ring a few px out from a mark is cut by the
    /// scroller the mark sits in and never by the mark (backlog C123), a
    /// node on a `clip` canvas panned past the canvas's edge is cut there
    /// (F90), and a chart's sliding layer is cut by its plot. The hit
    /// region is cut with the paint. Only a [`FloatAnchor::Parent`] float
    /// reads it; a viewport or node anchor leaves its ancestors' clips
    /// with it set or not. A float's paint order is unchanged either way:
    /// it is a layer of its own. A `line`, `polygon` or `path` anchored in
    /// its parent's box never escapes, and paints in the parent's layer at
    /// its place in the tree, as a child does — it opens no layer (backlog
    /// F123; `Tree::opens_layer`).
    pub escape: bool,
}

/// Plain offset pair (kept separate from geometry to stay `Copy` + FFI-flat).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2Offset {
    pub x: f32,
    pub y: f32,
}

impl Default for FloatConfig {
    fn default() -> Self {
        Self {
            anchor: FloatAnchor::Parent,
            anchor_point: (Align::Start, Align::Start),
            self_point: (Align::Start, Align::Start),
            offset: Vec2Offset::default(),
            fit: false,
            escape: false,
        }
    }
}

impl FloatConfig {
    /// Anchored to the parent's top-left corner.
    pub fn parent() -> Self {
        Self::default()
    }

    /// Anchored to the viewport's top-left corner.
    pub fn viewport() -> Self {
        Self {
            anchor: FloatAnchor::Viewport,
            ..Self::default()
        }
    }

    /// Tooltip-style: hang below the parent, centered.
    pub fn below() -> Self {
        Self {
            anchor: FloatAnchor::Parent,
            anchor_point: (Align::Center, Align::End),
            self_point: (Align::Center, Align::Start),
            offset: Vec2Offset { x: 0.0, y: 6.0 },
            ..Self::default()
        }
    }

    /// Tooltip-style: hover above the parent, centered.
    pub fn above() -> Self {
        Self {
            anchor: FloatAnchor::Parent,
            anchor_point: (Align::Center, Align::Start),
            self_point: (Align::Center, Align::End),
            offset: Vec2Offset { x: 0.0, y: -6.0 },
            ..Self::default()
        }
    }

    /// The attach point on the anchor.
    pub fn at(mut self, x: Align, y: Align) -> Self {
        self.anchor_point = (x, y);
        self
    }

    /// The attach point on the float itself.
    pub fn self_at(mut self, x: Align, y: Align) -> Self {
        self.self_point = (x, y);
        self
    }

    /// [`Self::at`] and [`Self::self_at`] at the same point: the float sits
    /// inside the anchor against that edge or corner — `(End, End)` is a
    /// toast in the viewport's bottom-right, `(Center, Center)` a dialog.
    #[inline]
    pub fn inside(self, x: Align, y: Align) -> Self {
        self.at(x, y).self_at(x, y)
    }

    /// An extra offset after attaching, logical px.
    pub fn offset(mut self, x: f32, y: f32) -> Self {
        self.offset = Vec2Offset { x, y };
        self
    }

    /// Flip across the anchor / clamp as needed to stay in the viewport;
    /// see [`FloatConfig::fit`] for where that stops being enough.
    pub fn fit(mut self) -> Self {
        self.fit = true;
        self
    }

    /// Leaves every ancestor's clip, as a menu or a tooltip does; see
    /// [`FloatConfig::escape`] for which anchors read it.
    pub fn escaping(mut self) -> Self {
        self.escape = true;
        self
    }

    /// What `clipped()` asked for before ADR 0074 is what a float
    /// anchored to its parent does now: nothing to ask.
    #[deprecated(
        note = "a float anchored to its parent is cut by its parent's clip already (ADR 0074); one that must leave it says `escaping()`"
    )]
    pub fn clipped(self) -> Self {
        self
    }

    /// Whether this float takes its parent's clip: anchored to its parent
    /// and not declaring [`FloatConfig::escape`] (ADR 0074). The one
    /// reading both paint passes, the hit regions and the paint audit
    /// share.
    pub fn clipped_by_parent(&self) -> bool {
        self.anchor == FloatAnchor::Parent && !self.escape
    }

    /// A preset by its wire index — its position in [`FLOAT_PRESETS`], which
    /// is what the binary protocol carries and what `KUI_FLOAT_*` counts
    /// from. `None` for an index no preset claims.
    pub fn preset_at(i: usize) -> Option<Self> {
        Some(match i {
            0 => Self::parent(),
            1 => Self::viewport(),
            2 => Self::below(),
            3 => Self::above(),
            _ => return None,
        })
    }

    /// A preset by name. Every binding that spells a float as a word —
    /// `float="below"`, `float = "above"`, `kui_spec_float_preset` — resolves
    /// it here, so "below" cannot mean one thing in JS and another in Lua.
    pub fn preset(name: &str) -> Option<Self> {
        Self::preset_at(FLOAT_PRESETS.iter().position(|p| *p == name)?)
    }

    /// One config from the pieces a binding can extract without deciding
    /// anything: a `base` preset (from [`FloatConfig::preset`] or
    /// [`FloatConfig::preset_at`]) and the overrides that were actually
    /// declared. `None` leaves the base's own value — that is what lets
    /// `float="below"` keep its 6px gap while `{ anchor: "below", dx: 2 }`
    /// moves it sideways without flattening the gap to zero. `fit` and
    /// `escape` are ORed in: no preset sets either. (A binding still
    /// reads the `clip` key code written before ADR 0074 declares, and
    /// drops it: it is what a parent-anchored float does now.)
    pub fn build(
        base: FloatConfig,
        anchor_at: Option<(Align, Align)>,
        self_at: Option<(Align, Align)>,
        dx: Option<f32>,
        dy: Option<f32>,
        fit: bool,
        escape: bool,
    ) -> Self {
        let mut cfg = base;
        if let Some((x, y)) = anchor_at {
            cfg.anchor_point = (x, y);
        }
        if let Some((x, y)) = self_at {
            cfg.self_point = (x, y);
        }
        if let Some(x) = dx {
            cfg.offset.x = x;
        }
        if let Some(y) = dy {
            cfg.offset.y = y;
        }
        cfg.fit |= fit;
        cfg.escape |= escape;
        cfg
    }
}

/// The float preset names, in wire order: the index of a name here is what
/// the binary protocol writes for it and what `KUI_FLOAT_*` counts from.
pub const FLOAT_PRESETS: &[&str] = &["parent", "viewport", "below", "above"];

/// `overflow` as bits: the C struct's field, the binary wire's payload and
/// what the `clip` / `scrollX` / `scrollY` booleans OR together. One set of
/// values so a binding cannot invent its own numbering.
pub const OVERFLOW_CLIP: u32 = 1 << 0;
pub const OVERFLOW_SCROLL_X: u32 = 1 << 1;
pub const OVERFLOW_SCROLL_Y: u32 = 1 << 2;

/// The `pad` shorthand family as declared — any subset of the seven names,
/// each `None` when the frontend did not see it. [`PadShorthand::resolve`]
/// decides what a missing edge falls back to; a binding only reports what
/// it found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PadShorthand {
    /// `pad`: all four edges.
    pub all: Option<f32>,
    /// `padX`: left and right.
    pub x: Option<f32>,
    /// `padY`: top and bottom.
    pub y: Option<f32>,
    pub l: Option<f32>,
    pub r: Option<f32>,
    pub t: Option<f32>,
    pub b: Option<f32>,
}

impl PadShorthand {
    /// True when the frontend saw any of the seven names.
    pub fn declared(self) -> bool {
        [self.all, self.x, self.y, self.l, self.r, self.t, self.b]
            .iter()
            .any(Option::is_some)
    }

    /// Four edges: an edge falls back to its axis, an axis to the all-round
    /// `pad`, and `pad` to zero. The specific value always wins.
    pub fn resolve(self) -> Edges {
        let all = self.all.unwrap_or(0.0);
        let (x, y) = (self.x.unwrap_or(all), self.y.unwrap_or(all));
        Edges {
            l: self.l.unwrap_or(x),
            r: self.r.unwrap_or(x),
            t: self.t.unwrap_or(y),
            b: self.b.unwrap_or(y),
        }
    }
}

/// The layout half of a [`NodeSpec`]: sizing, clamps, direction, padding,
/// gap, alignment, overflow and floating. Set through the `NodeSpec`
/// builders; read by the solver.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutSpec {
    pub width: Sizing,
    pub height: Sizing,
    /// Clamps applied after `width`/`height` resolve (Fit, Grow, Percent and
    /// Fixed alike), so "grow but at most N" and "fit but at least N" work.
    /// A min may also be [`Min::FIT`]: "grow but never below my content".
    pub min_w: Min,
    /// A ceiling in px, or, as a negative, a size expression layout has
    /// yet to resolve ([`max_of_calc`]); set it through
    /// [`NodeSpec::max_width`], which keeps a px one at or above zero
    /// ([`px_ceiling`]). `max_h` is the same.
    pub max_w: f32,
    pub min_h: Min,
    pub max_h: f32,
    pub dir: Dir,
    pub padding: Edges,
    pub gap: f32,
    /// Row children that don't fit the main-axis content box start a new
    /// line instead of overflowing (or shrinking). Rows only: breaking
    /// needs a definite main size, and the pass order gives a row one —
    /// its width is final before its height is measured — where a column
    /// would need its height first. Ignored on a column and on a
    /// `scroll_x` row, both with a warning (`diag::WRAP_IGNORED`).
    pub wrap: bool,
    /// A column whose rows' children line up in columns: the nth in-flow
    /// child of every in-flow row is a cell of column n, and
    /// a column is as wide as its widest cell — its cells' own `width`s
    /// say how the column sizes (a `Fixed` or `Fit` cell is content that
    /// sets the column's fit width, a `Grow` cell makes the column grow,
    /// a `Percent` one takes its cut of the row) and their `minWidth` /
    /// `maxWidth` clamp it. The rows are ordinary rows — a row's `gap` is
    /// the space between its cells, its `padding` its own, and it takes
    /// its background, its click and its hover as any row does — except
    /// that a row of a table never wraps (`diag::WRAP_IGNORED`). Set by
    /// [`NodeSpec::table`], which is a column; `dir` stays `Column`, and
    /// the flag is read on a column only ([`LayoutSpec::is_table`]): a
    /// `Row` carrying it — a shape only these public fields can build —
    /// is the row it says it is. The rows are the in-flow `Row` children;
    /// a column, a table or a leaf straight under the table is a child
    /// with its own width and no cells.
    pub table: bool,
    /// Space between wrap lines, across the main axis. `gap` is still the
    /// space between children along it.
    pub cross_gap: f32,
    /// Alignment of children along the main axis, the spreads
    /// (`SpaceBetween` / `SpaceAround` / `SpaceEvenly`) included.
    pub main_align: Align,
    /// Alignment of children across the main axis; `Baseline` on a row.
    pub cross_align: Align,
    /// Width over height (CSS's `aspect-ratio`); 0 = none.
    /// It sizes the axis whose sizing is `Fit`: a fit height is the final
    /// width over the ratio, and a fit width under a `Fixed` height is
    /// that height times it. With both axes declared it has nothing to set.
    /// The derived axis is neither shrunk nor fitted to the children,
    /// which overflow it — `min_h: Min::FIT` floors it at them.
    pub aspect: f32,
    /// Clip children to this node's rect.
    pub clip: bool,
    /// Overflowing content scrolls (implies clipping). Offsets are retained
    /// across frames in the core, keyed by this node's `Key`.
    pub scroll_x: bool,
    pub scroll_y: bool,
    /// Scroll anchoring (CSS's `overflow-anchor`): the
    /// first child in view keeps its place on screen when the content
    /// before it changes size — a chat that prepends history, a log that
    /// inserts above the viewport, a row whose estimate was corrected.
    /// On the scroll axis that is the container's main axis only.
    pub anchor: bool,
    /// Out-of-flow positioning; see [`FloatConfig`].
    pub float: Option<FloatConfig>,
}

impl Default for LayoutSpec {
    fn default() -> Self {
        Self {
            width: Sizing::Fit,
            height: Sizing::Fit,
            min_w: Min::AUTO,
            max_w: f32::INFINITY,
            min_h: Min::AUTO,
            max_h: f32::INFINITY,
            dir: Dir::Column,
            padding: Edges::default(),
            gap: 0.0,
            wrap: false,
            table: false,
            cross_gap: 0.0,
            main_align: Align::Start,
            cross_align: Align::Start,
            aspect: 0.0,
            clip: false,
            scroll_x: false,
            scroll_y: false,
            anchor: false,
            float: None,
        }
    }
}

impl LayoutSpec {
    /// Whether this node clips its children.
    pub fn clips(&self) -> bool {
        self.clip || self.scroll_x || self.scroll_y
    }

    /// Whether this node is a table: the flag, on a column. Every reader
    /// asks this and not the field, so a `Row` with the field set is a row
    /// everywhere.
    pub fn is_table(&self) -> bool {
        self.table && self.dir == Dir::Column
    }
}

impl LayoutSpec {
    /// The width a declared aspect ratio gives a `Fit` width: its `Fixed`
    /// height times the ratio. `None` when the ratio has no say over the
    /// width.
    pub(crate) fn aspect_width(&self) -> Option<f32> {
        match (self.width, self.height) {
            (Sizing::Fit, Sizing::Fixed(h)) if self.aspect > 0.0 => {
                Some(self.clamp_h(h) * self.aspect)
            }
            _ => None,
        }
    }

    /// Whether a declared aspect ratio sizes the height: a `Fit` height,
    /// read off the final width. `aspect_width`'s pair.
    pub(crate) fn aspect_height(&self) -> bool {
        self.aspect > 0.0 && self.height == Sizing::Fit
    }

    pub(crate) fn clamp_w(&self, w: f32) -> f32 {
        let min = self.min_w.resolved();
        w.clamp(min, self.max_w_px().max(min))
    }

    pub(crate) fn clamp_h(&self, h: f32) -> f32 {
        let min = self.min_h.resolved();
        h.clamp(min, self.max_h_px().max(min))
    }

    /// `max_w` as px: a calc layout has not resolved yet is no ceiling.
    pub fn max_w_px(&self) -> f32 {
        if self.max_w < 0.0 {
            f32::INFINITY
        } else {
            self.max_w
        }
    }

    /// `max_h` as px, as [`Self::max_w_px`].
    pub fn max_h_px(&self) -> f32 {
        if self.max_h < 0.0 {
            f32::INFINITY
        } else {
            self.max_h
        }
    }
}

/// The paint half of a [`NodeSpec`]: background, border, corner radii,
/// opacity, shadow and pixel snapping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualStyle {
    pub bg: Color,
    pub border_color: Color,
    pub border_w: f32,
    /// Corner radii (logical px), clockwise from the top-left:
    /// `[tl, tr, br, bl]`. `NodeSpec::radius` sets all four; the per-corner
    /// builders (`radius_tl`, ...) override one — later calls win, like CSS
    /// `border-radius` followed by `border-top-left-radius`.
    pub radius: [f32; 4],
    /// Group opacity, 0..=1 and 1 by default: fades this node and its
    /// subtree. With `Core::set_opacity_groups` on — a runner's window —
    /// the subtree is drawn as one picture and the picture faded once
    /// (ADR 0056), so a label on its own fill and overlapping pieces fade
    /// as one; off, it is multiplied into the alpha of every quad the
    /// subtree emits, and overlapping pieces show their seams through the
    /// fade. Nothing else changes: an
    /// invisible subtree still lays out, still takes clicks and is still
    /// read by assistive technology, exactly like CSS `opacity: 0`.
    pub opacity: f32,
    /// The drop shadow cast behind this node (see [`Shadow`]).
    pub shadow: Shadow,
    /// Paint the background, border, shadow and fragment with each edge on
    /// a whole physical pixel (`pixelSnap`). Off by default: a box is drawn where
    /// layout put it, so a gap between two boxes is there at any scale.
    /// On, its edges land where a text's backgrounds' do and where every
    /// other snapped box's do, so snapped boxes that share an edge in
    /// layout, and a snapped box beside a text's background, meet without
    /// a seam. Layout, hit-testing and the children are untouched.
    pub pixel_snap: bool,
}

impl Default for VisualStyle {
    fn default() -> Self {
        Self {
            bg: Color::TRANSPARENT,
            border_color: Color::TRANSPARENT,
            border_w: 0.0,
            radius: [0.0; 4],
            opacity: 1.0,
            shadow: Shadow::default(),
            pixel_snap: false,
        }
    }
}

/// One outer drop shadow: the node's rounded rect, moved by `dx`/`dy`,
/// grown by `spread` and its edge blurred over `blur`, painted in `color`
/// behind the node. CSS's `box-shadow` without the inset and multi-shadow
/// forms.
///
/// It draws whenever `color` is visible, so `shadowColor` alone is a hard
/// shadow sitting exactly behind the node. The node's own box is knocked
/// out of it, as CSS knocks it out: under a translucent background, or
/// through the node's group opacity, what shows is what lies under the
/// node, not its shadow.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shadow {
    pub color: Color,
    /// Offset (logical px); positive `dy` casts downward.
    pub dx: f32,
    pub dy: f32,
    /// Blur radius (logical px): the edge ramps over this distance and the
    /// shadow reaches this far past its shape. 0 = a hard edge.
    pub blur: f32,
    /// Grows (or, negative, shrinks) the shape before blurring.
    pub spread: f32,
}

impl Shadow {
    /// Whether anything would be painted.
    pub fn is_visible(&self) -> bool {
        self.color.is_visible()
    }
}

/// Corner indices into `VisualStyle::radius` / `Quad::radius`.
pub mod corner {
    pub const TL: usize = 0;
    pub const TR: usize = 1;
    pub const BR: usize = 2;
    pub const BL: usize = 3;
}

/// Everything one node declares. This, not any Rust trait, is the contract
/// every frontend (Rust builders, Lua, JSX, C) lowers into. Start from
/// [`NodeSpec::row`], [`NodeSpec::column`] or [`NodeSpec::table`] and
/// chain builders; see the [module docs](self) for an example.
#[derive(Clone, Debug, Default)]
pub struct NodeSpec {
    pub layout: LayoutSpec,
    pub style: VisualStyle,
    /// Track pointer hover for this node (`Ui::is_hovered`) without making
    /// it clickable — tooltips on passive badges. Nodes with `on_click` /
    /// `on_key` / `window` are always hover-tracked; clicks on a merely
    /// hoverable node emit nothing.
    pub hoverable: bool,
    /// Ask the driver for another frame after this one, every frame this
    /// node is declared (`animate`). What a `fragment` reading `time`
    /// needs; opt-in, because it takes the loop off input-driven.
    pub animate: bool,
    /// Paint this node's background in the theme's accent: the OS's where
    /// the host reported one, the app's where it pinned one, kui's blue
    /// otherwise. A view says *that* this node is the accented one and the
    /// palette says which colour that is. The stock button also repaints
    /// its hover, pressed shade and label from the same accent.
    pub accent: bool,
    /// Window-chrome role (drag handle / window button). A chrome node's
    /// interactions become `WindowCommand`s for the frame driver instead of
    /// `UiEvent`s; `on_click` is ignored on such nodes.
    pub window: Option<WindowRole>,
    /// Eases this node's sizing amounts, colors and radius toward what the
    /// view declares instead of snapping (see [`crate::anim`]). Keyed by
    /// node identity, so the node needs a stable key across frames.
    pub transition: Option<Transition>,
    /// With `transition`: also ease this node's laid-out *position*, moving
    /// its whole subtree — reordered siblings slide into their new slots.
    /// Opt-in because a node whose position follows an already-easing
    /// sibling (a split's second half) would lag twice.
    pub slide: bool,
    /// Paint this node and its subtree after its siblings, over any of
    /// them it overlaps: a tab that glides past its neighbour (`slide`)
    /// passes over it whichever way it moved, the active tab of a strip
    /// whose tabs overlap stays on top. Its parent still paints under
    /// it and whatever follows the parent still paints over it — the
    /// sibling order is all it changes, and the hit test reads the same
    /// order, so where it overlaps a sibling it takes the press. Two
    /// such siblings paint in tree order among themselves. Not a layer:
    /// a float still opens above it, and it keeps its parent's clip.
    pub over_siblings: bool,
    /// Paint the floats under this node in tree order, the last declared
    /// on top, recomputed every frame — as its in-flow children paint —
    /// instead of in the order they opened: a drawing canvas whose items
    /// are floats stacks them as its document does, so an item that pans
    /// into view or is added goes to its place in the order rather than
    /// over the rest, and moving an item in the tree moves it in the
    /// stack. Every float at any depth under the node takes part, a float
    /// nested in one of them still over the float it is in; as a group
    /// they keep the place the stack gives them among the floats outside
    /// the node, only their order among themselves changes. The hover
    /// hint the core floats for a `tooltip` keeps the stack's rule and
    /// goes over them. The hit test reads the same order.
    pub floats_in_order: bool,
    /// Reachable by Tab, and focused by a click or an assistive-technology
    /// request, without a click payload or a control role — a list row
    /// that opens on Enter, a card. Controls (editors, key sinks,
    /// `on_click` boxes, the control roles) are focusable already.
    pub focusable: bool,
    /// Where focus lands when the `modal` scope containing this node is
    /// entered: the first node in the modal's Tab ring declaring it,
    /// instead of simply the ring's first — a destructive confirm opening
    /// on its Cancel rather than on whichever control is declared first.
    /// Read on entry only, so a Tab press afterwards stands; a node the
    /// ring skips (disabled, decoration, not focusable) is not a
    /// candidate, and with no candidate the entry is the ring's first
    /// node as before.
    pub initial_focus: bool,
    /// Inert: keeps its hit region (so a tooltip can say why) and loses
    /// everything else — no click, drag or key sink, no hover / pressed /
    /// focus background, no place in the Tab ring; the access tree
    /// reports it disabled.
    pub disabled: bool,
    /// The pointer shape over this node (see [`crate::cursor`]). Unset,
    /// the pointer is the I-beam over an editor or a selection scope and
    /// the plain arrow over everything else — a clickable or draggable
    /// node included — so a hand over a button, a grab over a handle
    /// (`grabbing` while its drag runs), a splitter's resize arrows and a
    /// disabled control's `notAllowed` are all the view's to declare. The
    /// stock button declares `Pointer` itself.
    pub cursor: Option<CursorShape>,
    /// Not laid out and not drawn (ADR 0069): the node and its subtree
    /// take no room, paint nothing, take no input and are out of the
    /// access tree and the Tab ring, while their keys, focus history and
    /// retained state are kept, as they are for any node still declared.
    /// What a `when` entry sets to drop a node at a size or a setting.
    pub hidden: bool,
    /// Keep this node's rect for layout queries (see [`Self::track_layout()`]).
    pub track_layout: bool,

    /// See [`EventSpec`]. `None` when the node declares none of it.
    pub events: Option<Box<EventSpec>>,

    /// See [`AnimSpec`]. `None` when the node declares none of it.
    pub anim: Option<Box<AnimSpec>>,

    /// See [`AccessSpec`]. `None` when the node declares none of it.
    pub access: Option<Box<AccessSpec>>,

    /// See [`InteractSpec`]. `None` when the node declares none of it.
    pub interact: Option<Box<InteractSpec>>,
}

/// Owned boxes from a discarded node. Replaying and replacing a journal
/// both copy the declaration into these, never reuse resolved properties.
#[derive(Default)]
pub(crate) struct SpecStorage {
    events: Option<Box<EventSpec>>,
    anim: Option<Box<AnimSpec>>,
    access: Option<Box<AccessSpec>>,
    interact: Option<Box<InteractSpec>>,
}

impl SpecStorage {
    pub(crate) fn take(spec: &mut NodeSpec) -> Self {
        Self {
            events: spec.events.take(),
            anim: spec.anim.take(),
            access: spec.access.take(),
            interact: spec.interact.take(),
        }
    }
}

impl NodeSpec {
    pub(crate) fn has_storage(&self) -> bool {
        self.events.is_some()
            || self.anim.is_some()
            || self.access.is_some()
            || self.interact.is_some()
    }

    pub(crate) fn clone_reusing(&self, mut reuse: SpecStorage) -> Self {
        // Exhaustive, deliberately without `..`: a new field must be
        // accounted for here instead of silently inheriting its default.
        let Self {
            layout,
            style,
            hoverable,
            animate,
            accent,
            window,
            transition,
            slide,
            over_siblings,
            floats_in_order,
            focusable,
            initial_focus,
            disabled,
            cursor,
            hidden,
            track_layout,
            events,
            anim,
            access,
            interact,
        } = self;
        // Option<Box<T>>::clone_from reuses the outer allocation. For groups
        // with owned buffers, restore the inner storage as well.
        if let (Some(source), Some(target)) = (events, &mut reuse.events) {
            target.clone_from_reusing(source);
        } else {
            reuse.events.clone_from(events);
        }
        if let (Some(source), Some(target)) = (anim, &mut reuse.anim) {
            target.keyframes.clone_from(&source.keyframes);
            **target = AnimSpec {
                keyframes: std::mem::take(&mut target.keyframes),
                ..**source
            };
        } else {
            reuse.anim.clone_from(anim);
        }
        reuse.access.clone_from(access);
        if let (Some(source), Some(target)) = (interact, &mut reuse.interact) {
            target.transform.clone_from(&source.transform);
            target.when.clone_from(&source.when);
            **target = InteractSpec {
                transform: target.transform.take(),
                when: target.when.take(),
                gradient: source.gradient.clone(),
                ..**source
            };
        } else {
            reuse.interact.clone_from(interact);
        }
        Self {
            layout: *layout,
            style: *style,
            hoverable: *hoverable,
            animate: *animate,
            accent: *accent,
            window: *window,
            transition: *transition,
            slide: *slide,
            over_siblings: *over_siblings,
            floats_in_order: *floats_in_order,
            focusable: *focusable,
            initial_focus: *initial_focus,
            disabled: *disabled,
            cursor: *cursor,
            hidden: *hidden,
            track_layout: *track_layout,
            events: reuse.events,
            anim: reuse.anim,
            access: reuse.access,
            interact: reuse.interact,
        }
    }
}

/// A handler row a node can declare: which message an event of its kind
/// arrives as (ADR 0047). [`EventSpec`] keeps the rows a node declares and
/// reads each with the accessor named for it ([`EventSpec::on_click`], …).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Handler {
    /// The message a click on this node arrives as.
    Click,
    /// Makes this node draggable: pressing it starts a pointer-captured
    /// drag, and cursor motion until release emits `UiEvent`s as this
    /// message with `drag: {phase="start"|"move"|"end", x, y, dx, dy,
    /// parent}` in it. A drag past the click slop
    /// suppresses the node's `on_click`, so both can coexist. A press on
    /// a child that does nothing with a press itself — one that only
    /// lights up under the pointer — drags the nearest enclosing `on_drag`
    /// node; the walk stops at a clickable, a key sink, window chrome, a
    /// slider, the modal boundary and the selection scope the press is in
    /// (backlog F176).
    Drag,
    /// Marks this node as a key sink: while it holds key focus, key
    /// presses arrive as `UiEvent`s on it as this message with
    /// `key: {phase="down", code, ...}` in it. Clicking the
    /// node takes key focus. Releases are not delivered unless the sink
    /// also declares [`key_up`](EventSpec::key_up): a keymap is the common
    /// case, and a keymap that heard both halves would run every binding
    /// twice.
    Key,
    /// Asks for a context menu: a secondary-button press over this node
    /// emits this message with `contextmenu: {x, y}` in it, on this node,
    /// and does nothing else — the press moves no focus,
    /// places no caret and produces no click, so right-clicking a
    /// selection leaves it selected. `x`/`y` are the press in logical
    /// viewport coordinates, which is where the menu goes. Asked of the
    /// topmost node under the pointer; when that node offers no menu the
    /// press reaches the nearest enclosing node that does, the way an
    /// unclaimed key reaches the enclosing sink:
    /// the event carries the owner's key and message, a nested
    /// declaration wins over its ancestor's, a disabled node's own is
    /// skipped, and the walk stops at the modal boundary. Null = the
    /// behaviour with no message, the event arriving as the field alone.
    ContextMenu,
    /// Force-click events: a press that deepened past the second stage of
    /// a Force Touch trackpad over this node emits this message with
    /// `forceclick: {x, y}` in it. Routed as a secondary
    /// press is — no focus moved, no caret, no click — but asked of the
    /// topmost node only, with no walk to an enclosing declaration — and
    /// the ordinary click the press produces still follows,
    /// which is what macOS does.
    ///
    /// Text does not need this: a force click over an editor or a
    /// `selectable` scope selects the word and asks the host to look it
    /// up, which is what the gesture means on that platform. This is for
    /// what the core cannot guess — a force click on a chart, a map, a
    /// timeline.
    ForceClick,
    /// The non-primary buttons as events: a press of a
    /// button in [`buttons`](EventSpec::buttons) over this node emits
    /// this message with `button: {phase="press", button, x, y, clicks}`
    /// in it, on this node, and the button is then captured by
    /// the node — every pointer move while it is held arrives as
    /// `phase="move"` and its release as `phase="release"`, on this node
    /// wherever the pointer is. `button` is `"secondary"`, `"middle"` or,
    /// for a button past those, its [`crate::MouseButton::code`]; `x`/`y`
    /// are logical viewport coordinates, and on a `cells` grid the events
    /// carry `cell: {row, col}` as a click does. Several buttons may be
    /// held at once, each its own capture; a primary drag is untouched.
    ///
    /// Asked of the topmost node under the pointer, and when that node
    /// claims no such button the press reaches the nearest enclosing node
    /// that does, as a context menu's does: a disabled node's own is
    /// skipped and the walk stops at the modal boundary. A claimed
    /// secondary press is this event *instead of* a `contextmenu` event
    /// and the stock menu — a nearer `on_context_menu` still wins, being
    /// the nested declaration. Like every non-primary press it moves no
    /// focus, places no caret and touches no selection or scrollbar. What
    /// it is for: a terminal's middle-click paste, and the mouse reports a
    /// program in it asked for. Null = the behaviour with no message, the
    /// event arriving as the field alone.
    Button,
    /// Scroll events: the wheel over this node emits this message with
    /// `scroll: {x, y, dx, dy, lines, zoom?}` in it — the delta
    /// in logical px as the driver reported it (positive `dy` is the wheel
    /// rolling up, toward earlier content), the pointer's position, and
    /// on a `cells` grid the whole lines the delta covers (`null` on any
    /// other node), the fraction carried to the next notch. The node
    /// *takes* the wheel on the axes [`scroll_axes`](EventSpec::scroll_axes)
    /// names: a scroll gesture that starts over it is its own, and stays
    /// its own until it ends wherever the pointer goes, except on an axis
    /// it also scrolls as a container (`scroll_x`, `scroll_y`, the offset
    /// the app sets from what it hears), where it is answered by its room
    /// as a container is: at its edge, a gesture that way passes to the
    /// scroller around it; it
    /// reaches no scroll container above it, and a container inside it
    /// still takes the axes it scrolls while it can move that way,
    /// passing this node the rest: the other axis, and a gesture that
    /// begins with the container at its limit (unless it says
    /// [`Overscroll::Contain`]). The core moves nothing — a grid's
    /// `origin_line` and a canvas's zoom are the app's to change. A
    /// drag-select held past a grid's top or bottom edge arrives here
    /// too, as the lines the frame scrolled by.
    Scroll,
    /// Hover events: the pointer entering or leaving this node emits
    /// this message with `hover: {phase="enter"|"leave", by}` in it — for
    /// hover-dependent *layout* (a close button that appears)
    /// where a color swap isn't enough. Implies hover tracking.
    Hover,
    /// Drop-zone events: files dragged in from the OS over this node emit
    /// this message with `drop: {phase="enter"|"move"|"leave"|"drop",
    /// paths, x, y}` in it — `paths` the OS paths as
    /// strings, `x`/`y` the pointer in viewport coordinates (absent on
    /// `leave`). The zone under the files is the topmost *zone* by paint
    /// order: a node inside a zone resolves to it, and a node that is no
    /// zone and has none enclosing it is looked past, so an overlay shown
    /// on `enter` cannot make the zone lose the files. No `leave` follows
    /// a `drop`. Implies hover tracking.
    Drop,
    /// Layout events: the rect layout gave this node arrives as
    /// this message with `layout: {x, y, w, h, parent: {x, y, w, h},
    /// scale}` in it (logical px,
    /// viewport coordinates, after scrolling and position easing) — on the
    /// node's first frame and again whenever the rect changes, never on a
    /// frame that left it alone. The view reads the numbers layout already
    /// produced instead of re-deriving them; a transition that moves the
    /// node reports every frame it moves. Needs a stable key across frames.
    Layout,
    /// Changes, as this message with `change` in it (ADR 0047). On a
    /// node whose role is `Slider`, the core turns a press into the value
    /// under the pointer, a drag into the value under it, the arrows and
    /// assistive technology's Increment / Decrement into one
    /// `value_step`, PageUp / PageDown into ten, Home / End into the
    /// range's ends — clamped to `value_min..value_max`, snapped to the
    /// step — and proposes it as `change: {value, phase: "move"|"end"}`.
    /// Nothing moves until the view declares it as `value_now`; without
    /// it a slider does not move. On an editor — a `text_edit`, or a node
    /// with an editor role that draws its own text — every change to the
    /// text arrives as `change: {text}`, the whole text after it: typing,
    /// a paste, a composition's commit, assistive technology setting the
    /// value. Ignored on any other role.
    Change,
    /// An editor's Enter, on a single-line one: this message as declared.
    Submit,
    /// Escape letting go of a focused editor — a draft abandoned, where
    /// `on_submit` is one confirmed and a plain blur is neither: this
    /// message as declared.
    Cancel,
    /// An editing key that met the edge of an editor's text and did
    /// nothing, as this message with `boundary: {key, edge, word, doc, ctrl}`
    /// in it (backlog F145).
    Boundary,
    /// A choice from a menu opened for this node — a `select`'s, or one
    /// `open_menu` named it the target of — as this message with
    /// `menu: {role, item}` in it.
    Menu,
    /// On a `selectable` scope: a copy reached rows a virtual list has
    /// not built, as this message with `selectionrange` in it — what a
    /// list answers by building them.
    SelectionRange,
    /// Modal: while this node is declared, the Tab ring is its subtree,
    /// everything outside it is inert to the pointer, the wheel and
    /// assistive technology, and Escape or a press outside emits this
    /// message with `dismiss: {reason}` in it, on this node. The last node
    /// declaring it in tree order is the one in effect (a confirm inside a
    /// dialog). Null = modal with no message, the dismissal arriving as
    /// the field alone.
    Modal,
    /// Keyboard focus entering or leaving this node's subtree — the node
    /// itself or anything focused inside it — emits this message with
    /// `focus: {phase="in"|"out", by}` in it, where
    /// `by` is `"pointer"`, `"keyboard"`, `"assistive"` or `"program"`:
    /// what moved it. Reported once the move has settled —
    /// after the input that made it, or at the end of the frame that
    /// declared it — so a view reads a change instead of diffing
    /// `key_focus` every frame. Declares nothing interactive.
    Focus,
    /// The data rows in view (ADR 0065): on a node whose children carry
    /// data indices (`index`, a virtual list's rows), this message with
    /// `range: {first, last}` in it — the least and greatest index among
    /// its children inside its box — after the frame that first lays it
    /// out and whenever either changes. What an extension's table pages an
    /// unbounded source by, since scrolling alone tells it nothing. Needs
    /// a stable key.
    Range,
    /// The node's matched entries changed (ADR 0069): when the set of its
    /// `when` entries over its own size and the window's that match
    /// moves, or a lazy branch's decision does, this message with
    /// `query: {matched, width, height}` in it — the indices of the
    /// matched entries, 0-based, and the node's size. State and
    /// environment changes have events of their own and do not raise it.
    Query,
    /// On a `list` or `table` composite (ADR 0070): type-ahead that matched
    /// no row the frame built, as this message with `typeahead: {text}` in
    /// it — the whole search so far. A windowed list's rows past its
    /// window have no names the core can see, so the app searches its
    /// data and answers with the row's index (`Core::answer_typeahead`),
    /// which the core reaches for as it reaches for a step.
    Typeahead,
    /// On a composite container (backlog C120): a key its focused item
    /// does not claim — Delete, Backspace, Enter on an item with nothing to
    /// press, a function key; not the arrows, Home / End, the pages, Space
    /// or the type-ahead letters the composite moves with, not Tab or
    /// Escape, and not a chord, which bubbles to the sink above as before —
    /// as this message with `itemkey: {code, …, item, index, column?}` in
    /// it: the press as a sink hears it, the focused item's key, its data
    /// `index` (else its place among the items) and, in a table, its
    /// column. The container stays no Tab stop and the items keep their
    /// arrows, which a sink on either would take.
    ItemKey,
}

/// Event payloads a node declares. Boxed on `NodeSpec` because most
/// nodes declare none, and sparse inside the box: a node declares a handler
/// or two of the eighteen, so the rows are a list of the declared ones, two
/// inline, kept in [`Handler`] order so two specs compare equal whatever
/// order their rows were set in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventSpec {
    /// The declared handlers, sorted by [`Handler`], each at most once.
    handlers: SmallVec<[(Handler, Value); 2]>,
    /// With `on_key`: the sink hears releases too, as the same payload
    /// with `phase="up"` (`text` null, `repeat` false). For a held-key
    /// interaction — WASD, press-and-hold to preview, a key that arms a
    /// mode while it is down. A key only comes up where it went down: a
    /// release whose press the sink never got is dropped, and focus
    /// leaving while a key is held delivers the `up` first, so nothing is
    /// left stuck down. Without it a sink hears presses only, which is
    /// what a keymap wants.
    pub key_up: bool,
    /// With `on_key`: the modifier and lock keys themselves arrive too
    /// (Shift, Ctrl, Alt, Super, Caps Lock, Num Lock, Scroll Lock), as
    /// codes of their own with their side in `location`.
    /// Without it a modifier is only ever held — in the next key's
    /// `shift` / `ctrl` / … and the `modifiers` event — so a keymap
    /// mid-sequence does not read Shift as a key between two others. A
    /// terminal speaking kitty's keyboard protocol asks, and so does a
    /// game that binds a lone Shift.
    pub modifier_keys: bool,
    /// Which non-primary buttons [`on_button`](Self::on_button) claims:
    /// all three kinds unless the node says otherwise. A pane that wants
    /// the middle button and leaves the secondary one to its context menu
    /// says [`Buttons::MIDDLE`].
    pub buttons: Buttons,
    /// Which axes [`on_scroll`](Self::on_scroll) takes: both unless the
    /// node says otherwise. A scroll gesture on an axis
    /// the node does not take passes it by, to the scroller around it —
    /// a terminal that scrolls its history on `y` says
    /// [`ScrollAxes::Y`], and a sideways swipe that meets it goes on
    /// moving the strip it sits in. Meaningless without `on_scroll`.
    pub scroll_axes: ScrollAxes,
    /// The modifiers [`on_scroll`](Self::on_scroll) is for (backlog
    /// F122): with any named, the node hears only a scroll gesture that
    /// began with one of them held — and hears it *first*, wherever in
    /// the tree under the pointer the gesture began: ahead of every
    /// scroll container and every handler that names none, the innermost
    /// such node winning. A wheel with none of them held passes it by as
    /// if it declared no `on_scroll` — a node that is a scroll container
    /// too scrolls for it as any other does. What a Ctrl-wheel zoom is declared
    /// with, on the window's root or on the one canvas it zooms: a
    /// modified wheel is the more specific ask, and no list under the
    /// pointer scrolls for it. Its events carry `mods`, the modifiers
    /// held when the gesture began — the gesture stays this node's to
    /// its end, glide included, whatever is let go meanwhile. None named
    /// (the default): a handler like any other. Meaningless without
    /// `on_scroll`.
    pub scroll_mods: crate::input::KeyMods,
    /// A press on this node, or anywhere inside it, leaves keyboard focus
    /// where it was (`keepFocus`): a toolbar button, a tab, a divider
    /// that acts without taking the keyboard from the editor beside it.
    /// Its click, drag and hover are unchanged, and Tab
    /// and assistive technology still reach a focusable node in it — it
    /// is the pointer's press alone that stops moving focus.
    pub keep_focus: bool,
    /// A primary press within this key sink focuses the sink even when
    /// the press lands on a focusable child. Selection still follows the
    /// press. Applies only with `on_key` on this node.
    pub keep_keyboard: bool,
}

impl Drop for EventSpec {
    fn drop(&mut self) {
        // Only declarations still owned here. A handler taken for delivery
        // or an EventSpec retained for replay keeps its original payload.
        for (_, value) in &mut self.handlers {
            crate::message::storage::recycle(value);
        }
    }
}

impl EventSpec {
    /// Restore the complete declaration while reusing message buffers.
    /// Handler identities may differ after a widget or rule touched the
    /// live spec, so restore those too, not just the payloads.
    fn clone_from_reusing(&mut self, source: &Self) {
        let Self {
            handlers,
            key_up,
            modifier_keys,
            buttons,
            scroll_axes,
            scroll_mods,
            keep_focus,
            keep_keyboard,
        } = source;
        let common = self.handlers.len().min(handlers.len());
        for ((handler, value), (src_handler, src_value)) in self.handlers.iter_mut().zip(handlers) {
            *handler = *src_handler;
            value.clone_from(src_value);
        }
        self.handlers.truncate(handlers.len());
        self.handlers.extend(handlers[common..].iter().cloned());
        self.key_up = *key_up;
        self.modifier_keys = *modifier_keys;
        self.buttons = *buttons;
        self.scroll_axes = *scroll_axes;
        self.scroll_mods = *scroll_mods;
        self.keep_focus = *keep_focus;
        self.keep_keyboard = *keep_keyboard;
    }

    /// The group as a node that declares none of it — what
    /// `NodeSpec`'s accessor hands back when the box is `None`.
    pub const EMPTY: Self = Self {
        handlers: SmallVec::new_const(),
        key_up: false,
        modifier_keys: false,
        buttons: Buttons::ALL,
        scroll_axes: ScrollAxes::Both,
        scroll_mods: crate::input::KeyMods::NONE,
        keep_focus: false,
        keep_keyboard: false,
    };

    /// The message `handler` was declared with, if it was.
    #[inline]
    pub fn get(&self, handler: Handler) -> Option<&Value> {
        // Two rows inline and rarely more: a scan beats a search.
        self.handlers
            .iter()
            .find(|(h, _)| *h == handler)
            .map(|(_, v)| v)
    }

    /// Declares `handler` with `msg`, replacing what it was declared with.
    pub fn set(&mut self, handler: Handler, msg: Value) {
        match self.handlers.binary_search_by(|(h, _)| h.cmp(&handler)) {
            Ok(i) => self.handlers[i].1 = msg,
            Err(i) => self.handlers.insert(i, (handler, msg)),
        }
    }

    /// Takes `handler`'s message out, leaving it undeclared.
    pub fn take(&mut self, handler: Handler) -> Option<Value> {
        let i = self.handlers.iter().position(|(h, _)| *h == handler)?;
        Some(self.handlers.remove(i).1)
    }

    /// Declares `handler` with `msg`, or clears it when `msg` is `None`.
    pub fn put(&mut self, handler: Handler, msg: Option<Value>) {
        match msg {
            Some(msg) => self.set(handler, msg),
            None => {
                self.take(handler);
            }
        }
    }

    /// Every declared handler with its message, in [`Handler`] order.
    pub fn handlers(&self) -> impl Iterator<Item = (Handler, &Value)> {
        self.handlers.iter().map(|(h, v)| (*h, v))
    }

    /// The message for [`Handler::Click`], if declared.
    #[inline]
    pub fn on_click(&self) -> Option<&Value> {
        self.get(Handler::Click)
    }

    /// The message for [`Handler::Drag`], if declared.
    #[inline]
    pub fn on_drag(&self) -> Option<&Value> {
        self.get(Handler::Drag)
    }

    /// The message for [`Handler::Key`], if declared.
    #[inline]
    pub fn on_key(&self) -> Option<&Value> {
        self.get(Handler::Key)
    }

    /// The message for [`Handler::ContextMenu`], if declared.
    #[inline]
    pub fn on_context_menu(&self) -> Option<&Value> {
        self.get(Handler::ContextMenu)
    }

    /// The message for [`Handler::ForceClick`], if declared.
    #[inline]
    pub fn on_force_click(&self) -> Option<&Value> {
        self.get(Handler::ForceClick)
    }

    /// The message for [`Handler::Button`], if declared.
    #[inline]
    pub fn on_button(&self) -> Option<&Value> {
        self.get(Handler::Button)
    }

    /// The message for [`Handler::Scroll`], if declared.
    #[inline]
    pub fn on_scroll(&self) -> Option<&Value> {
        self.get(Handler::Scroll)
    }

    /// The message for [`Handler::Hover`], if declared.
    #[inline]
    pub fn on_hover(&self) -> Option<&Value> {
        self.get(Handler::Hover)
    }

    /// The message for [`Handler::Drop`], if declared.
    #[inline]
    pub fn on_drop(&self) -> Option<&Value> {
        self.get(Handler::Drop)
    }

    /// The message for [`Handler::Layout`], if declared.
    #[inline]
    pub fn on_layout(&self) -> Option<&Value> {
        self.get(Handler::Layout)
    }

    /// The message for [`Handler::Change`], if declared.
    #[inline]
    pub fn on_change(&self) -> Option<&Value> {
        self.get(Handler::Change)
    }

    /// The message for [`Handler::Submit`], if declared.
    #[inline]
    pub fn on_submit(&self) -> Option<&Value> {
        self.get(Handler::Submit)
    }

    /// The message for [`Handler::Cancel`], if declared.
    #[inline]
    pub fn on_cancel(&self) -> Option<&Value> {
        self.get(Handler::Cancel)
    }

    /// The message for [`Handler::Boundary`], if declared.
    #[inline]
    pub fn on_boundary(&self) -> Option<&Value> {
        self.get(Handler::Boundary)
    }

    /// The message for [`Handler::Menu`], if declared.
    #[inline]
    pub fn on_menu(&self) -> Option<&Value> {
        self.get(Handler::Menu)
    }

    /// The message for [`Handler::Range`], if declared.
    #[inline]
    pub fn on_range(&self) -> Option<&Value> {
        self.get(Handler::Range)
    }

    /// The message for [`Handler::Query`], if declared.
    #[inline]
    pub fn on_query(&self) -> Option<&Value> {
        self.get(Handler::Query)
    }

    /// The message for [`Handler::ItemKey`], if declared.
    #[inline]
    pub fn on_item_key(&self) -> Option<&Value> {
        self.get(Handler::ItemKey)
    }

    /// The message for [`Handler::Typeahead`], if declared.
    #[inline]
    pub fn on_typeahead(&self) -> Option<&Value> {
        self.get(Handler::Typeahead)
    }

    /// The message for [`Handler::SelectionRange`], if declared.
    #[inline]
    pub fn on_selection_range(&self) -> Option<&Value> {
        self.get(Handler::SelectionRange)
    }

    /// The message for [`Handler::Modal`], if declared.
    #[inline]
    pub fn modal(&self) -> Option<&Value> {
        self.get(Handler::Modal)
    }

    /// The message for [`Handler::Focus`], if declared.
    #[inline]
    pub fn on_focus(&self) -> Option<&Value> {
        self.get(Handler::Focus)
    }
}

/// Per-node animation declarations. Boxed on `NodeSpec`: `enter` and
/// `exit` are 60 bytes each and almost every node has neither.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimSpec {
    /// CSS-style stops for the animatable slots (see [`crate::keyframes`]):
    /// with a `transition`, the slots a stop names cycle through the stops
    /// over the transition's duration, in its `repeat` direction, offset by
    /// its `delay_ms` — forever, and without the view redrawing. Slots no
    /// stop names still tween toward what the view declares. Empty = none.
    pub keyframes: Vec<Keyframe>,
    /// Where this node's slots start the first frame it is seen (see
    /// [`crate::enter`]): with a `transition`, the slots it names ease in
    /// from there instead of snapping — `dx`/`dy` slide the node in from
    /// that far away, `bg` fades it in. A node that vanishes and returns
    /// enters again. None = first sight snaps.
    pub enter: Option<Enter>,
    /// Where this node's slots *end* the frame after the view stops
    /// declaring it (see [`crate::depart`]). An exit is an [`Enter`] read
    /// the other way: with a `transition`, the departing subtree is copied
    /// out of the last frame that had it and replayed — frozen where
    /// layout left it, on top, inert — while the slots this names ease
    /// from where they were toward what it declares. Needs a stable key
    /// across frames, and a `transition` with a duration; without both, a
    /// removed node vanishes at once as it always did.
    pub exit: Option<Enter>,
    /// How many times the `keyframes` cycle runs (CSS's
    /// `animation-iteration-count`, backlog F133); `None`, the default, is
    /// for ever. A finite cycle plays from the first frame its node is
    /// declared with it, holds its first stop through its `delay`, and
    /// rests where its last iteration ended once it is over, owing no
    /// frame (CSS's `animation-fill-mode: both`). A fraction of an
    /// iteration ends partway through one.
    pub iterations: Option<f32>,
    /// Whether the `keyframes` cycle is essential motion — a spinner that
    /// says work is under way — and keeps running when the user asked
    /// for reduced motion (backlog C107). Off, the default, a cycle that
    /// runs for ever holds still under reduced motion, the node showing
    /// its own props, and a finite one rests where it would have ended.
    pub essential_motion: bool,
}

impl AnimSpec {
    /// The group as a node that declares none of it — what
    /// `NodeSpec`'s accessor hands back when the box is `None`.
    pub const EMPTY: Self = Self {
        keyframes: Vec::new(),
        enter: None,
        exit: None,
        iterations: None,
        essential_motion: false,
    };
}

/// Accessibility properties a view states outright, as opposed to the
/// ones the core derives (see [`crate::access`]). Boxed on `NodeSpec`:
/// read only while an access tree is being built, and unset on nearly
/// every node.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AccessSpec {
    /// Undrawn logical lines of a virtualized custom editor.
    pub virtual_lines: Option<std::sync::Arc<[Label]>>,
    /// What this node is to assistive technology (see [`crate::access`]).
    /// Unset, the core derives one: a node with `on_click` is a button,
    /// an editor a text input, a scrolling container a scroll view, and
    /// a plain box is structure that leaves no trace. `Role::None` hides
    /// the node and its subtree from the access tree (decoration).
    pub role: Option<Role>,
    /// The accessible name. Without one a button, link, tab or heading is
    /// named by the text inside it; an image or an icon button has no
    /// name at all, and the core says so (`control-without-name`,
    /// `image-without-label` warnings).
    pub label: Option<Label>,
    /// The accessible description, read after the name — what the
    /// `description` prop sets, and what the `tooltip` prop sets on the way
    /// to drawing the same string.
    pub description: Option<Label>,
    /// The on state of a toggle, checklist item or checkable cell.
    pub checked: bool,
    /// Distinguishes an explicitly unchecked list item or cell from one
    /// that has no checkmark. Set by [`NodeSpec::checked`].
    pub checked_set: bool,
    /// For a checkbox: neither on nor off, like the select-all box over a
    /// list some of whose rows are selected. Wins over `checked`, which it
    /// leaves as it was.
    pub mixed: bool,
    /// A selected tab, list item or table row, or the current page's link.
    /// Tabs also report when unselected (see [`crate::access`]).
    pub selected: bool,
    /// The list or table allows more than one selected row.
    pub multiselectable: bool,
    /// For a node that shows and hides something: expanded, or collapsed.
    /// None = it does not expand, and says nothing about it.
    pub expanded: Option<bool>,
    /// For a slider role: the current value and its range, so assistive
    /// technology can read the position (the drawing stays the view's).
    pub value_now: Option<f32>,
    pub value_min: Option<f32>,
    pub value_max: Option<f32>,
    /// For a slider role: what the position *reads as* (ARIA's
    /// `aria-valuetext`). Without one a reader has only the three numbers
    /// above and says a percentage — 25 in [5..60] is "36 percent" — so a
    /// value whose unit matters says it here: "25 minutes". It replaces
    /// the number rather than joining it (see [`crate::access`]), and a
    /// nudge announces the new text, not the new number.
    pub value_text: Option<Label>,
    /// For a slider role: how far one arrow key moves it, and the grid a
    /// value set by the pointer snaps to. None = a hundredth of the range.
    pub value_step: Option<f32>,
    /// On a `Role::Line` of a custom editor: the caret's byte offset into
    /// the line's text, and the byte offset of the selection's other end
    /// (see [`crate::access`]).
    pub caret: Option<u32>,
    pub selection_anchor: Option<u32>,
    /// With `caret`: the caret this line declares does not blink — a
    /// block caret in a modal editor's normal mode — so a driver's blink
    /// clock is not armed on it (`Core::has_caret` leaves it out) while
    /// the offset still anchors the IME and reads to assistive
    /// technology. Without it a declared caret is a caret to blink.
    pub caret_solid: bool,
    /// Float `description` below the node while it is hovered — the
    /// `tooltip` prop's third effect, set by [`NodeSpec::tooltip`]. The core
    /// reads it as the node opens (`Core::hint`); a binding that lowers the
    /// prop onto a box floats the hint itself and leaves this off. A leaf
    /// reads it as it is pushed and floats the hint beside itself, anchored
    /// to it, since it holds no children for the hint to be the last of —
    /// which is how a binding asks it of a leaf (`PropsOut::for_leaf`,
    /// backlog RG113).
    pub tooltip: bool,
    /// This node is the hint the core floats as the last child of a
    /// hovered box (`widgets::hover_hint`: the `tooltip` prop's, a stock
    /// button's), so it fades with the box's ancestors and not with the
    /// box: a dimmed box still has a hint that can be read, as a leaf,
    /// whose hint floats beside it, always had (backlog F178) — or the
    /// one it floats beside a hovered leaf (`widgets::leaf_hint`). Either
    /// is not drawn under a node at opacity 0 or in an exit ghost
    /// (backlog RG160, RG162). Set by the core; an app's own
    /// `widgets::tooltip` is content it placed and fades with the box it
    /// is in, ghost included.
    pub hint: bool,
    /// When the text inside this node changes, a reader reads the change
    /// without being asked (ARIA's `aria-live`). Off by default; a node
    /// that declares it is semantic, so a plain box marked live is not
    /// elided.
    pub live: Live,
}

impl AccessSpec {
    /// Keep direct `checked = true` declarations working alongside
    /// `NodeSpec::checked(false)`, which also marks the state present.
    pub(crate) fn declared_checked(&self) -> Option<bool> {
        (self.checked_set || self.checked).then_some(self.checked)
    }

    /// The group as a node that declares none of it — what
    /// `NodeSpec`'s accessor hands back when the box is `None`.
    pub const EMPTY: Self = Self {
        virtual_lines: None,
        role: None,
        label: None,
        description: None,
        checked: false,
        checked_set: false,
        mixed: false,
        selected: false,
        multiselectable: false,
        expanded: None,
        value_now: None,
        value_min: None,
        value_max: None,
        value_text: None,
        value_step: None,
        caret: None,
        selection_anchor: None,
        caret_solid: false,
        tooltip: false,
        hint: false,
        live: Live::Off,
    };
}

/// Hover / pressed / focus styling and the sounds that go with them.
/// Boxed on `NodeSpec` so the common node — which declares none of it —
/// costs one null check in `resolve_hover_style` instead of reading
/// several `Option`s spread across the struct.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InteractSpec {
    /// Background while the pointer hovers this node (or any node sharing
    /// its `hover_group`). Resolved by the core when the node opens, so a
    /// data-only view gets hover styling without querying `is_hovered` —
    /// and with `transition` the swap eases. Implies hover tracking.
    pub hover_bg: Option<Color>,
    /// Background while this node (or its group) is pressed. Implies hover
    /// tracking. Without a `hover_bg`, hover keeps the plain `bg`. An
    /// `on_drag` node holds this state for the whole captured drag, even
    /// while the cursor is off it.
    pub pressed_bg: Option<Color>,
    /// Hover group: nodes sharing an id count as one for `hover_bg` /
    /// `pressed_bg` — a two-piece elbow, a split button, a row whose cells
    /// highlight together. The id is a hash of a name (`hover_group`).
    /// Implies hover tracking.
    pub hover_group: Option<u64>,
    /// A registered sound played when this node is clicked (see
    /// [`crate::audio`]); the click itself still emits `on_click` if one is
    /// declared. Implies hover tracking.
    pub click_sound: Option<crate::resources::SoundId>,
    /// A registered sound played when the pointer enters this node.
    /// Implies hover tracking.
    pub hover_sound: Option<crate::resources::SoundId>,
    /// Background while this node holds keyboard-visible focus (focus
    /// moved by Tab or by assistive technology, not by a click).
    /// Declaring one replaces the ring the core draws by default. Pressed
    /// wins over focus wins over hover; eases with `transition`.
    pub focus_bg: Option<Color>,
    /// The colour of the ring the core draws around a keyboard-visibly
    /// focused node, for this node and every node under it that declares
    /// none of its own (backlog C93): the nearest declaration on the
    /// focused node or above it wins, and with none the theme's
    /// `focus_ring` does. A colour with no alpha draws no ring — the way a
    /// surface that shows its focus itself turns the core's off without
    /// touching its background, as `focus_bg` would. What an extension
    /// that draws in its own palette sets once, at the root of what it
    /// draws, so the core's ring is in its colour; a `$token` resolves
    /// against the declaring node's origin.
    pub focus_ring: Option<Color>,
    /// The colour of the texts under this node that declare none, as a
    /// box's CSS `color` is inherited (backlog C130): the nearest
    /// declaration above a text wins, else the theme's foreground. A
    /// `when` entry may set it, so a row that recolours its label on hover
    /// or press says so once, on the row, where the text has no box of its
    /// own for a rule. A `$token` resolves against the declaring node's
    /// origin.
    pub text_color: Option<Color>,
    /// On a windowed `list` or `table` composite (ADR 0070): the data row
    /// Tab enters it on — the selected one after a reload, say — reached
    /// for when the frame has not built it. Wins over the row the
    /// composite remembers focus last held. `None`: the remembered row,
    /// else ADR 0007's entry.
    pub active_index: Option<u64>,
    /// Background while files dragged in from the OS are over this node.
    /// Wins over pressed, focus and hover — a press
    /// cannot be held while the OS holds a drag — and eases with
    /// `transition`; clears when the files leave, land or the drag is
    /// cancelled. Implies hover tracking.
    pub drop_bg: Option<Color>,
    /// Makes this node a *selection scope*: the text of every node inside
    /// it is one selectable run of text, in tree order, and a press-drag
    /// inside it selects across all of them. Declared on the container
    /// rather than on each label, because what a reader selects is a
    /// paragraph or a card, not one run of it.
    ///
    /// Scopes do not nest: the innermost one containing a run owns it, and
    /// an outer one is warned about (`nested-selection-scope`). An `edit`
    /// is already its own scope and ignores this.
    pub selectable: bool,
    /// Makes this node's subtree a *focus region*: a Tab ring of its own
    /// that the ring outside never enters, and that never leaves — a
    /// devtools dock, an inspector beside the app. Entered on purpose:
    /// `Ui::focus_region`, a press inside it, or an explicit focus on a
    /// node in it. Nothing else about the node changes — it lays out,
    /// paints, takes the pointer and appears in the access tree as before,
    /// and keys bubble through it to the sink above.
    pub focus_region: bool,
    /// Drawn only while its nearest hover-tracked ancestor — its
    /// *anchor*, the first ancestor with a hit region of its own: an
    /// `on_click` row, a `hover_bg` card, an explicit `hoverable` — is
    /// hovered (the pointer over it or anything inside it), holds a press
    /// begun inside it, or holds keyboard-visible focus inside it; and
    /// while focus of any kind is inside the node itself, so a focused
    /// control in it never vanishes (ADR 0051). Hidden is opacity 0,
    /// eased by a `transition`: the node keeps its room, its hit regions
    /// and its place in the access tree and the Tab ring, so the
    /// row's secondary actions are there for the pointer that reaches
    /// them, the keyboard that tabs to them and a screen reader, and
    /// appear for each. With no anchor it is always drawn, and warned
    /// about (`reveal-without-anchor`).
    pub reveal_on_hover: bool,
    /// The node's click arrives on the primary press, not the release,
    /// and the press carries on into what that click opens (backlog C108):
    /// released over a `menuItem` — the row of the menu the click put up —
    /// the item is clicked, as a native pop-up button's press, drag and
    /// release picks an option; released on the node itself, or before the
    /// pointer moved, nothing more happens and what it opened stays open
    /// for a second click; released anywhere else after moving, a modal
    /// that opened is dismissed as a press outside it would be. The
    /// release over the node is never a second click.
    pub opens_on_press: bool,
    /// How this node's scrollbars look, when it scrolls (see
    /// [`Scrollbar`]). Cold: read once per scroller when its layer's
    /// chrome is emitted, which is why it lives in this box rather than
    /// beside `scroll_y` on every node.
    pub scrollbar: Scrollbar,
    /// Whether a scroll gesture that starts over this scroller while it
    /// is at its limit that way goes on to the scroller around it (see
    /// [`Overscroll`]). Cold like `scrollbar`: read once
    /// per scroller a gesture starts over.
    pub overscroll: Overscroll,
    /// What a host's hit query counts this box as (see [`HostHit`]):
    /// derived, a blocker, or a box the pointer passes through to the
    /// world under the UI. Cold: read once per painted box per frame, and
    /// only off the default.
    pub host_hit: HostHit,
    /// On a table: lines of this colour between its columns and between
    /// its rows, drawn with the table's own box, under its cells, down the
    /// middle of each gap, so a table with a `gap` of at least `rule_w`
    /// gets a grid with no rule cells. The
    /// columns come from the row with the most cells; the lines run the
    /// table's content box. Ignored on anything that is not a table.
    pub rules: Option<Color>,
    /// The rules' width in logical px; 0 is 1.
    pub rule_w: f32,
    /// A gradient painted over the node's `bg` and under its border and
    /// its children (`docs/adr/0042-a-gradient-is-an-image-the-core-paints.md`):
    /// one image quad from the atlas, rounded by the node's radius. It
    /// does not tween, and the state backgrounds replace `bg`, not it.
    pub gradient: Option<crate::gradient::Gradient>,
    /// Blur what the app drew beneath this node, inside its rounded rect,
    /// by this radius in logical px — CSS's `backdrop-filter: blur()`
    /// (backlog F129). The blurred pixels are what was painted before the
    /// node (earlier siblings, ancestors, the window's backdrop), never
    /// the node's own `bg` or children, which paint over them; give it a
    /// translucent `bg` for frosted glass. Clipped as the node is; faded
    /// by its group opacity. 0 is none. A renderer with no way to read
    /// back its frame (the CPU raster) draws the node unblurred.
    pub backdrop_blur: f32,
    /// A turn and a uniform scale about a pivot, applied to everything
    /// the node and its subtree draw, after layout (ADR 0043): `None`
    /// when the node declares none of `rotate`, `scale` and `pivot`.
    /// Boxed, as the group is: inline, its twenty bytes moved every node
    /// that declares any interaction — a gradient, a hover — into a larger
    /// allocation class (`frame_10k_rects_with_gradient` +2%).
    pub transform: Option<Box<TransformSpec>>,
    /// The node's `when` list, `min_column` and lazy ask (ADR 0069; see
    /// [`crate::rules::RulesSpec`]): `None` when it declares none of it.
    /// Boxed inside this box rather than beside it on `NodeSpec`, where
    /// its pointer took the spec past 256 bytes and every frame of a tree
    /// with no rules paid for the copy (`frame_10k_rects` +14%).
    pub when: Option<Box<crate::rules::RulesSpec>>,
}

/// A node's `rotate`, `scale` and `pivot` (ADR 0043): paint-only, so the
/// node takes the room its upright self takes and everything after layout
/// — its quads, its clip, its hit region, its access rect — is drawn, cut,
/// hit and read through the turn. Nests by composition; tweens with
/// `transition` as one slot; an entrance, an exit and a keyframe stop name
/// `rotate` and `scale`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformSpec {
    /// Turns, clockwise with y down; 0 is none.
    pub rotate: f32,
    /// The uniform factor; 1 is none.
    pub scale: f32,
    /// The stretch across and down along the node's own axes, before its
    /// turn, multiplying `scale` (`scaleX` / `scaleY`, ADR 0043's
    /// 2026-10-28 amendment); `(1, 1)` is none. What a chart's plot
    /// glides on when its range changes: a box half as tall is the same
    /// lines drawn over twice the range.
    pub stretch: crate::geom::Vec2,
    /// The point the turn and the scale are about, as fractions of the
    /// node's box: `(0.5, 0.5)` is the centre.
    pub pivot: crate::geom::Vec2,
    /// How far the node and its subtree are moved from where layout put
    /// them, logical px (`dx` / `dy`, backlog C105): applied to their
    /// places after layout, as a keyframe's position stop is, so it is
    /// drawn, hit and read there on whole pixels while the room it takes
    /// is its place's. Not a turn: [`Self::active`] does not count it.
    /// Tweens with `transition` in the transform slot's two spare lanes.
    pub translate: crate::geom::Vec2,
}

impl Default for TransformSpec {
    fn default() -> Self {
        Self::NONE
    }
}

impl TransformSpec {
    /// No turn and no scale, about the centre.
    pub const NONE: Self = Self {
        rotate: 0.0,
        scale: 1.0,
        stretch: crate::geom::Vec2 { x: 1.0, y: 1.0 },
        pivot: crate::geom::Vec2 { x: 0.5, y: 0.5 },
        translate: crate::geom::Vec2 { x: 0.0, y: 0.0 },
    };

    /// The move from the node's laid place (`dx` / `dy`), when there is
    /// one: a lane that is not a finite number is none.
    #[inline]
    pub fn offset(&self) -> Option<crate::geom::Vec2> {
        let d = crate::geom::Vec2::new(
            crate::geom::finite_or(self.translate.x, 0.0),
            crate::geom::finite_or(self.translate.y, 0.0),
        );
        (d.x != 0.0 || d.y != 0.0).then_some(d)
    }

    /// Whether this moves anything: a turn, or a scale or a stretch that
    /// is not 1. A turn or a factor that is not a finite number is none.
    #[inline]
    pub fn active(&self) -> bool {
        (self.rotate != 0.0 && self.rotate.is_finite())
            || (self.scale != 1.0 && self.scale.is_finite())
            || self.stretched()
    }

    /// Whether `scaleX` or `scaleY` stretches the node: a factor other
    /// than 1 that is a finite number.
    #[inline]
    pub fn stretched(&self) -> bool {
        (self.stretch.x != 1.0 && self.stretch.x.is_finite())
            || (self.stretch.y != 1.0 && self.stretch.y.is_finite())
    }

    /// The transform for a node laid out at `rect` (logical px, in the
    /// space its parent paints in).
    pub fn at(&self, rect: crate::geom::Rect) -> crate::geom::Transform {
        let pivot = crate::geom::Vec2::new(
            rect.x + rect.w * self.pivot.x,
            rect.y + rect.h * self.pivot.y,
        );
        crate::geom::Transform::about_stretched(
            pivot,
            crate::geom::finite_or(self.rotate, 0.0),
            crate::geom::finite_or(self.scale, 1.0),
            crate::geom::finite_or(self.stretch.x, 1.0),
            crate::geom::finite_or(self.stretch.y, 1.0),
        )
    }
}

/// A scrolling node's bars, per node. Every field's default is the stock
/// bar — the theme's `scrollbar` / `scrollbar_active` colours, 4 px at
/// rest and 6 px under the pointer, always drawn while the content
/// overflows — so a binding that sets none of the four rows gets exactly
/// what it always had. The bars are overlays and take no layout space
/// whatever their width; the grabbable track is at least as wide as the
/// active thumb plus its inset.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scrollbar {
    /// Whether the bars are drawn at all, and when (see [`ScrollbarMode`]).
    pub mode: ScrollbarMode,
    /// The thumb's width at rest, logical px; under the pointer or dragged
    /// it is 2 px wider. `None` is the stock 4.
    pub width: Option<f32>,
    /// The thumb at rest; `None` is `theme.scrollbar`.
    pub color: Option<Color>,
    /// The thumb under the pointer or dragged; `None` is
    /// `theme.scrollbar_active`.
    pub active_color: Option<Color>,
}

impl Scrollbar {
    /// The stock bar: visible, 4 px, in the theme's colours.
    pub const DEFAULT: Self = Self {
        mode: ScrollbarMode::Visible,
        width: None,
        color: None,
        active_color: None,
    };
}

/// When a scrolling node's bars are drawn. Spelled by the `scrollbar` row
/// (`crate::schema::SCROLLBARS`, in this order).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollbarMode {
    /// The stock bar: drawn whenever the content overflows.
    #[default]
    Visible,
    /// No thumb is drawn and no track takes the press. The wheel, the
    /// keyboard, `reveal` and the caret still scroll the node — a list
    /// drawing its own indicator, or one whose bar would sit on a border.
    Hidden,
    /// The bar shows while the scroll state is changing — the offset or
    /// the content's extent moved since the last frame, the pointer is on
    /// its track, or a thumb is being dragged — and for a second after,
    /// then fades out over a quarter of one. A node first seen shows its
    /// bar the same second. What an overlay bar does on macOS. Needs the
    /// driver's clock (`Core::set_time`); without one it is `Visible`,
    /// since a fade with no clock could never end.
    Auto,
}

impl ScrollbarMode {
    /// Every mode, in the `scrollbar` row's order: what a binding that
    /// spells modes as numbers indexes (C's `KUI_SCROLLBAR_*` are these
    /// plus one).
    pub const ALL: [ScrollbarMode; 3] = [
        ScrollbarMode::Visible,
        ScrollbarMode::Hidden,
        ScrollbarMode::Auto,
    ];
}

/// What a scroll gesture that starts over a scroller already at its limit
/// does: CSS's `overscroll-behavior`, spelled by the `overscroll` row.
///
/// A gesture picks its target when it starts: the innermost scroller
/// under the pointer that can still move the way it goes. One at its
/// limit is passed by, to the scroller around it — *chaining* — and
/// `Contain` stops that: the gesture is this scroller's, and moves
/// nothing until it turns back. Only on the axes the node scrolls, so a
/// `scroll_y` list that contains still passes a sideways swipe to the
/// strip it sits in, where CSS would stop that too. Decided at
/// the start only: a gesture that reaches a limit midway stops there
/// whatever this says, as a browser's does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Overscroll {
    /// The gesture goes on to the scroller around this one when this one
    /// is at its limit that way.
    #[default]
    Auto,
    /// A gesture that starts here stays here: a panel, a popup's list or
    /// a sheet whose scrolling must never move the page behind it.
    Contain,
}

impl Overscroll {
    /// Every value, in the `overscroll` row's order (C's
    /// `KUI_OVERSCROLL_*` are these plus one).
    pub const ALL: [Overscroll; 2] = [Overscroll::Auto, Overscroll::Contain];
}

/// What a host that draws the UI over a world of its own — a game, a map,
/// a 3D view — counts a box as when it asks whether the pointer is over
/// the UI (`Core::hit`, `Core::pointer_wants`, backlog F233). kui's own
/// hit testing is unchanged by it: this answers the host's question
/// only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HostHit {
    /// A node kui takes the pointer on (a hit region: a click, a hover, a
    /// drag, an editor) or one that paints a box — a background, a border,
    /// an image — blocks; bare text and a box that paints nothing do not.
    #[default]
    Auto,
    /// Blocks wherever its box is, painted or not: a transparent catcher
    /// over a minimap, a panel whose background is a shader the host draws.
    Block,
    /// A painted box the pointer passes through to the world: a damage
    /// flash, a vignette, a fog over the whole window. A node kui takes
    /// the pointer on still blocks, so a click is never both kui's and the
    /// world's.
    Pass,
}

impl HostHit {
    /// Every value, in the `hostHit` row's order (C's `KUI_HOST_HIT_*`
    /// are these plus one).
    pub const ALL: [HostHit; 3] = [HostHit::Auto, HostHit::Block, HostHit::Pass];
}

/// Which axes an `on_scroll` node takes, spelled by the `scrollAxes` row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollAxes {
    /// Both: the node hears every scroll gesture that starts over it.
    #[default]
    Both,
    /// Only sideways; a vertical gesture passes it by.
    X,
    /// Only vertical; a sideways gesture passes it by — a terminal's
    /// history, a log.
    Y,
}

impl ScrollAxes {
    /// Every value, in the `scrollAxes` row's order (C's
    /// `KUI_SCROLL_AXES_*` are these plus one).
    pub const ALL: [ScrollAxes; 3] = [ScrollAxes::Both, ScrollAxes::X, ScrollAxes::Y];

    /// Whether the node takes `x` (true) or `y` (false).
    pub fn takes(self, x: bool) -> bool {
        match self {
            ScrollAxes::Both => true,
            ScrollAxes::X => x,
            ScrollAxes::Y => !x,
        }
    }
}

impl InteractSpec {
    /// The group as a node that declares none of it — what
    /// `NodeSpec`'s accessor hands back when the box is `None`.
    pub const EMPTY: Self = Self {
        hover_bg: None,
        pressed_bg: None,
        hover_group: None,
        click_sound: None,
        hover_sound: None,
        focus_bg: None,
        focus_ring: None,
        text_color: None,
        active_index: None,
        drop_bg: None,
        selectable: false,
        focus_region: false,
        reveal_on_hover: false,
        opens_on_press: false,
        scrollbar: Scrollbar::DEFAULT,
        overscroll: Overscroll::Auto,
        host_hit: HostHit::Auto,
        rules: None,
        rule_w: 0.0,
        gradient: None,
        backdrop_blur: 0.0,
        transform: None,
        when: None,
    };
}

impl NodeSpec {
    // -- Boxed groups ------------------------------------------------------
    // The four cold groups are behind a pointer each: a node that
    // declares none of a group pays 8 bytes for it rather than its full
    // width. Reads go through the `&` accessor, which hands back a shared
    // empty group instead of allocating, so a caller reads
    // `spec.events().on_click()` whether or not the node declared any.
    // Writes go through the `_mut` accessor, which allocates on first use.

    /// Event payloads this node declares, empty if it declares none.
    #[inline]
    pub fn events(&self) -> &EventSpec {
        static EMPTY: EventSpec = EventSpec::EMPTY;
        self.events.as_deref().unwrap_or(&EMPTY)
    }

    /// Takes a cleared group on first write, allocating one if needed.
    #[inline]
    pub fn events_mut(&mut self) -> &mut EventSpec {
        self.events
            .get_or_insert_with(|| storage::take(|s| s.events.pop()))
    }

    /// Animation declarations, empty if this node has none.
    #[inline]
    pub fn anim(&self) -> &AnimSpec {
        static EMPTY: AnimSpec = AnimSpec::EMPTY;
        self.anim.as_deref().unwrap_or(&EMPTY)
    }

    /// Takes a cleared group on first write, allocating one if needed.
    #[inline]
    pub fn anim_mut(&mut self) -> &mut AnimSpec {
        self.anim
            .get_or_insert_with(|| storage::take(|s| s.anim.pop()))
    }

    /// Declared accessibility properties, empty if this node declares none.
    #[inline]
    pub fn access(&self) -> &AccessSpec {
        static EMPTY: AccessSpec = AccessSpec::EMPTY;
        self.access.as_deref().unwrap_or(&EMPTY)
    }

    /// Takes a cleared group on first write, allocating one if needed.
    #[inline]
    pub fn access_mut(&mut self) -> &mut AccessSpec {
        self.access
            .get_or_insert_with(|| storage::take(|s| s.access.pop()))
    }

    /// The node's rules (ADR 0069), empty if it declares none.
    #[inline]
    pub fn rules_spec(&self) -> &crate::rules::RulesSpec {
        static EMPTY: std::sync::LazyLock<crate::rules::RulesSpec> =
            std::sync::LazyLock::new(crate::rules::RulesSpec::default);
        self.rules_ref().unwrap_or(&EMPTY)
    }

    /// Allocates the group on first write.
    #[inline]
    pub fn rules_mut(&mut self) -> &mut crate::rules::RulesSpec {
        self.interact_mut().when.get_or_insert_with(Box::default)
    }

    /// The node's rules, if it declares any (ADR 0069).
    #[inline]
    pub fn rules_ref(&self) -> Option<&crate::rules::RulesSpec> {
        self.interact.as_deref().and_then(|i| i.when.as_deref())
    }

    /// The same, to write.
    #[inline]
    pub(crate) fn rules_ref_mut(&mut self) -> Option<&mut crate::rules::RulesSpec> {
        self.interact
            .as_deref_mut()
            .and_then(|i| i.when.as_deref_mut())
    }

    /// The rules taken out, for a caller that writes the rest of the spec
    /// from them ([`Self::put_rules`] puts them back).
    #[inline]
    pub(crate) fn take_rules(&mut self) -> Option<Box<crate::rules::RulesSpec>> {
        self.interact.as_deref_mut().and_then(|i| i.when.take())
    }

    /// Puts back what [`Self::take_rules`] took.
    #[inline]
    pub(crate) fn put_rules(&mut self, rules: Box<crate::rules::RulesSpec>) {
        self.interact_mut().when = Some(rules);
    }

    /// Hover / pressed / focus styling, empty if this node declares none.
    #[inline]
    pub fn interact(&self) -> &InteractSpec {
        static EMPTY: InteractSpec = InteractSpec::EMPTY;
        self.interact.as_deref().unwrap_or(&EMPTY)
    }

    /// Takes a cleared group on first write, allocating one if needed.
    #[inline]
    pub fn interact_mut(&mut self) -> &mut InteractSpec {
        self.interact
            .get_or_insert_with(|| storage::take(|s| s.interact.pop()))
    }

    /// Whether the core registers a hit region for this node (any of the
    /// interaction props, or an explicit `hoverable`).
    pub fn hover_tracked(&self) -> bool {
        // Asked of every node at emission; the inline flags first, then
        // each boxed group once — a node that declares neither group is
        // answered by two null checks rather than a read per field.
        self.hoverable
            || self.focusable
            || self.window.is_some()
            // A `cursor` override has to be found under the pointer to be
            // read, even on an otherwise inert box.
            || self.cursor.is_some()
            || self.events.as_deref().is_some_and(|e| {
                // A modal's own background is not "outside" it: a press
                // there must find a region.
                e.modal().is_some()
                    || e.on_click().is_some()
                    || e.on_drag().is_some()
                    || e.on_key().is_some()
                    || e.on_context_menu().is_some()
                    || e.on_force_click().is_some()
                    || e.on_button().is_some()
                    || e.on_hover().is_some()
                    || e.on_drop().is_some()
                    || e.on_change().is_some()
            })
            || self.interact.as_deref().is_some_and(|i| {
                i.hover_bg.is_some()
                    || i.pressed_bg.is_some()
                    || i.drop_bg.is_some()
                    || i.hover_group.is_some()
                    || i.click_sound.is_some()
                    || i.hover_sound.is_some()
                    // A selection scope has to be found under the pointer:
                    // the press that starts a drag-select lands on it.
                    || i.selectable
                    // So does a focus region: a press on its dead space
                    // settles the ring there.
                    || i.focus_region
                    // An entry that reads the pointer has to be found
                    // under it.
                    || i.when.as_deref().is_some_and(|r| r.tracks_hover)
            })
    }

    /// The group id `hover_group(name)` assigns — reproducible from any
    /// binding (the same FNV mix as `Key`).
    pub fn hover_group_id(name: &str) -> u64 {
        crate::key::Key::ROOT.str(name).0
    }

    /// A container that lays its children out left to right.
    pub fn row() -> Self {
        Self {
            layout: LayoutSpec {
                dir: Dir::Row,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// A container that lays its children out top to bottom (the default).
    pub fn column() -> Self {
        Self {
            layout: LayoutSpec {
                dir: Dir::Column,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// A table: a column whose rows' children line up in columns. Its
    /// in-flow `Row` children are the rows and each row's in-flow children
    /// its cells; the nth cell of every row is column n, and a column is
    /// as wide as its widest cell, so a label column sits at its longest
    /// label with no width picked by hand.
    ///
    /// A cell's `width` says how its column sizes: `Fit` (the default) and
    /// `Fixed` are content the column's fit width is the max of, `Grow`
    /// makes the whole column grow with the table, and a column's
    /// `min_width` / `max_width` are the strictest its cells declared.
    /// Give the rows `width: grow` for the columns to grow into; a `Fit`
    /// row sits at the columns' fit width. Rows keep their own `gap`,
    /// padding, background, click and hover, and never wrap. A bare text
    /// or image straight inside a row is a cell too. A text, a column or a
    /// table straight under the table is a child with its own width and no
    /// cells. Everything else is a column's: `gap` is the space between
    /// rows, `scroll_y` scrolls them.
    ///
    /// ```rust
    /// use kui_core::{NodeSpec, Sizing};
    /// let table = NodeSpec::table().gap(4.0).rules(kui_core::Color::hex(0x80808080));
    /// let row = NodeSpec::row().width(Sizing::GROW).gap(12.0);
    /// assert!(table.layout.is_table() && !row.layout.is_table());
    /// ```
    pub fn table() -> Self {
        Self {
            layout: LayoutSpec {
                dir: Dir::Column,
                table: true,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// A [`Sizing`], or a number of px (`.width(120.0)`).
    #[inline]
    pub fn width(mut self, s: impl Into<Sizing>) -> Self {
        self.layout.width = s.into();
        self
    }

    /// A [`Sizing`], or a number of px (`.height(24.0)`).
    #[inline]
    pub fn height(mut self, s: impl Into<Sizing>) -> Self {
        self.layout.height = s.into();
        self
    }

    /// Both axes at once: `.size(20.0, 20.0)` for a fixed box,
    /// `.size(Sizing::GROW, 24.0)` for a strip.
    #[inline]
    pub fn size(self, w: impl Into<Sizing>, h: impl Into<Sizing>) -> Self {
        self.width(w).height(h)
    }

    /// An equal share of the leftover width: `.width(Sizing::GROW)`.
    #[inline]
    pub fn grow_width(self) -> Self {
        self.width(Sizing::GROW)
    }

    /// An equal share of the leftover height: `.height(Sizing::GROW)`.
    #[inline]
    pub fn grow_height(self) -> Self {
        self.height(Sizing::GROW)
    }

    /// Grow along both axes.
    #[inline]
    pub fn fill(self) -> Self {
        self.grow_width().grow_height()
    }

    /// A number of px, [`Min::FIT`] for the node's own fit width, or a
    /// [`Bound::Calc`].
    pub fn min_width(mut self, v: impl Into<Bound>) -> Self {
        self.layout.min_w = match v.into() {
            Bound::Px(px) if px == 0.0 && px.is_sign_negative() => Min::AUTO,
            Bound::Px(px) => Min::px(px),
            Bound::Fit => Min::FIT,
            Bound::Calc(c) => Min::calc(c),
        };
        self
    }

    /// A number of px, or a [`Bound::Calc`]; a max has no fit size, so
    /// [`Bound::Fit`] is no clamp. A px ceiling below zero, or `NaN`, is
    /// a ceiling of 0 ([`px_ceiling`]).
    pub fn max_width(mut self, v: impl Into<Bound>) -> Self {
        self.layout.max_w = match v.into() {
            Bound::Px(px) => px_ceiling(px),
            Bound::Fit => f32::INFINITY,
            Bound::Calc(c) => max_of_calc(c),
        };
        self
    }

    /// A number of px, [`Min::FIT`] for the node's own fit height, or a
    /// [`Bound::Calc`].
    pub fn min_height(mut self, v: impl Into<Bound>) -> Self {
        self.layout.min_h = match v.into() {
            Bound::Px(px) if px == 0.0 && px.is_sign_negative() => Min::AUTO,
            Bound::Px(px) => Min::px(px),
            Bound::Fit => Min::FIT,
            Bound::Calc(c) => Min::calc(c),
        };
        self
    }

    /// The four clamps where each is given, a transport's shape (C's
    /// `*_size` fields): `None` leaves that clamp as it is.
    pub fn with_bounds(
        self,
        min_w: Option<Bound>,
        max_w: Option<Bound>,
        min_h: Option<Bound>,
        max_h: Option<Bound>,
    ) -> Self {
        let mut s = self;
        if let Some(b) = min_w {
            s = s.min_width(b);
        }
        if let Some(b) = max_w {
            s = s.max_width(b);
        }
        if let Some(b) = min_h {
            s = s.min_height(b);
        }
        if let Some(b) = max_h {
            s = s.max_height(b);
        }
        s
    }

    /// Clip children to this node's rect without scrolling. A `radius` on
    /// the same node rounds the clip, so children stay inside its corners
    /// (see `display::Clip`).
    pub fn clip(mut self) -> Self {
        self.layout.clip = true;
        self
    }

    /// Vertical scrolling (and clipping) for overflowing content.
    pub fn scroll_y(mut self) -> Self {
        self.layout.scroll_y = true;
        self
    }

    /// Horizontal scrolling (and clipping) for overflowing content.
    pub fn scroll_x(mut self) -> Self {
        self.layout.scroll_x = true;
        self
    }

    /// Scroll anchoring on this container (see [`LayoutSpec::anchor`]):
    /// the first child in view stays where it is on screen when the
    /// content before it changes size. Needs `scroll_y` on a column or
    /// `scroll_x` on a row.
    pub fn anchor(mut self) -> Self {
        self.layout.anchor = true;
        self
    }

    /// Take this node out of flex flow; see [`FloatConfig`].
    pub fn float(mut self, cfg: FloatConfig) -> Self {
        self.layout.float = Some(cfg);
        self
    }

    /// Apply the overflow bits ([`OVERFLOW_CLIP`] and friends). What a bit
    /// means is decided here: a binding ORs together whatever its own
    /// surface spells (`clip`, `scrollX`, `overflow`) and hands the number
    /// over, rather than each one re-deciding that scrolling clips too.
    pub fn overflow_bits(mut self, bits: u32) -> Self {
        if bits & OVERFLOW_CLIP != 0 {
            self = self.clip();
        }
        if bits & OVERFLOW_SCROLL_X != 0 {
            self = self.scroll_x();
        }
        if bits & OVERFLOW_SCROLL_Y != 0 {
            self = self.scroll_y();
        }
        self
    }

    /// A tooltip: the node tracks hover, `hint` is its accessible
    /// description, and the core floats the hint below it while the
    /// pointer is over it or over anything inside it, a child that tracks
    /// the pointer included; with tooltips nested, the innermost one under
    /// the pointer is the one shown (backlog F179) — but not over a
    /// descendant floated against the viewport or another node, a dialog,
    /// which is placed somewhere else (backlog RG160). On a box or a
    /// fragment the float is the node's last child;
    /// on a leaf — an image, an editor, a cells grid, a line, a polygon, a
    /// path — which holds no children, it floats beside the leaf, anchored
    /// to it ([`FloatAnchor::Node`]), and lands below the leaf's box all
    /// the same (backlog RG113).
    #[inline]
    pub fn tooltip(self, hint: &str) -> Self {
        let mut spec = self.apply_tooltip(hint);
        spec.access_mut().tooltip = true;
        spec
    }

    /// The spec half of the `tooltip` prop: the hint is hover-gated, so the
    /// node tracks hover, and it is what assistive technology should say, so
    /// it is the accessible description too — and nothing floats. For a
    /// caller that floats the hint itself: [`crate::schema::PropsOut::apply_tooltip`]
    /// for the parsers, `kui_close` for C, a widget that draws its own. A
    /// Rust view wants [`Self::tooltip`], which is all three.
    pub fn apply_tooltip(self, hint: &str) -> Self {
        self.hoverable().description(hint)
    }

    /// A number of px, or a [`Bound::Calc`]; [`Bound::Fit`] is no clamp.
    /// A px ceiling below zero, or `NaN`, is a ceiling of 0.
    pub fn max_height(mut self, v: impl Into<Bound>) -> Self {
        self.layout.max_h = match v.into() {
            Bound::Px(px) => px_ceiling(px),
            Bound::Fit => f32::INFINITY,
            Bound::Calc(c) => max_of_calc(c),
        };
        self
    }

    /// The same padding on all four edges, logical px.
    pub fn pad(mut self, v: f32) -> Self {
        self.layout.padding = Edges::all(v);
        self
    }

    /// Padding `x` on the left and right, `y` on the top and bottom.
    pub fn pad_xy(mut self, x: f32, y: f32) -> Self {
        self.layout.padding = Edges::xy(x, y);
        self
    }

    /// Padding per edge.
    pub fn padding(mut self, e: Edges) -> Self {
        self.layout.padding = e;
        self
    }

    /// Space between children along the main axis, logical px.
    pub fn gap(mut self, v: f32) -> Self {
        self.layout.gap = v;
        self
    }

    /// Wrap overflowing children onto more lines; see [`LayoutSpec::wrap`].
    pub fn wrap(mut self) -> Self {
        self.layout.wrap = true;
        self
    }

    /// Space between wrap lines (across the main axis).
    pub fn cross_gap(mut self, v: f32) -> Self {
        self.layout.cross_gap = v;
        self
    }

    /// Where children sit along the main axis; the spreads are allowed.
    pub fn main_align(mut self, a: Align) -> Self {
        self.layout.main_align = a;
        self
    }

    /// Where children sit across the main axis; `Baseline` on a row.
    pub fn cross_align(mut self, a: Align) -> Self {
        self.layout.cross_align = a;
        self
    }

    /// Width over height (CSS's `aspect-ratio`): see
    /// [`LayoutSpec::aspect`]. `16.0 / 9.0` for a video, `1.0` for a
    /// square. A ratio that is not positive and finite clears it.
    pub fn aspect_ratio(mut self, ratio: f32) -> Self {
        self.layout.aspect = if ratio.is_finite() && ratio > 0.0 {
            ratio
        } else {
            0.0
        };
        self
    }

    /// Center children on both axes.
    pub fn center(self) -> Self {
        self.main_align(Align::Center).cross_align(Align::Center)
    }

    /// The background colour.
    pub fn bg(mut self, c: Color) -> Self {
        self.style.bg = c;
        self
    }

    /// Rounds all four corners by `r`. On a node that also clips or
    /// scrolls it rounds the clip too, so its children are cut to the same
    /// corners rather than poking square out of them.
    pub fn radius(mut self, r: f32) -> Self {
        self.style.radius = [r; 4];
        self
    }

    /// Per-corner radii, clockwise from the top-left.
    pub fn radii(mut self, tl: f32, tr: f32, br: f32, bl: f32) -> Self {
        self.style.radius = [tl, tr, br, bl];
        self
    }

    pub fn radius_tl(mut self, r: f32) -> Self {
        self.style.radius[corner::TL] = r;
        self
    }

    pub fn radius_tr(mut self, r: f32) -> Self {
        self.style.radius[corner::TR] = r;
        self
    }

    pub fn radius_br(mut self, r: f32) -> Self {
        self.style.radius[corner::BR] = r;
        self
    }

    pub fn radius_bl(mut self, r: f32) -> Self {
        self.style.radius[corner::BL] = r;
        self
    }

    /// Rounds the two top corners (tabs, headers).
    pub fn radius_top(self, r: f32) -> Self {
        self.radius_tl(r).radius_tr(r)
    }

    /// Rounds the two bottom corners.
    pub fn radius_bottom(self, r: f32) -> Self {
        self.radius_br(r).radius_bl(r)
    }

    /// A border `w` px wide in `c`, inside the node's box.
    pub fn border(mut self, w: f32, c: Color) -> Self {
        self.style.border_w = w;
        self.style.border_color = c;
        self
    }

    /// Paints this node's background, border, shadow and fragment on whole pixels
    /// (see `VisualStyle::pixel_snap`).
    pub fn pixel_snap(mut self) -> Self {
        self.style.pixel_snap = true;
        self
    }

    /// Fades this node and everything under it (see `VisualStyle::opacity`);
    /// clamped to 0..=1.
    pub fn opacity(mut self, o: f32) -> Self {
        self.style.opacity = o.clamp(0.0, 1.0);
        self
    }

    /// The whole drop shadow at once: color, offset, blur, spread.
    pub fn shadow(mut self, shadow: Shadow) -> Self {
        self.style.shadow = shadow;
        self
    }

    /// The shadow's color — on its own, a hard shadow exactly behind the
    /// node. Nothing else about a shadow draws without it.
    pub fn shadow_color(mut self, c: Color) -> Self {
        self.style.shadow.color = c;
        self
    }

    pub fn shadow_blur(mut self, blur: f32) -> Self {
        self.style.shadow.blur = blur;
        self
    }

    pub fn shadow_offset(mut self, dx: f32, dy: f32) -> Self {
        self.style.shadow.dx = dx;
        self.style.shadow.dy = dy;
        self
    }

    pub fn shadow_x(mut self, dx: f32) -> Self {
        self.style.shadow.dx = dx;
        self
    }

    pub fn shadow_y(mut self, dy: f32) -> Self {
        self.style.shadow.dy = dy;
        self
    }

    pub fn shadow_spread(mut self, spread: f32) -> Self {
        self.style.shadow.spread = spread;
        self
    }

    /// Hover-track this node without making it clickable; see the
    /// `hoverable` field.
    pub fn hoverable(mut self) -> Self {
        self.hoverable = true;
        self
    }

    /// Ask for another frame after this one, for as long as this node is
    /// declared. See the `animate` prop.
    pub fn animate(mut self) -> Self {
        self.animate = true;
        self
    }

    /// Background from the OS accent colour where the host knows it; see
    /// the field.
    pub fn accent(mut self) -> Self {
        self.accent = true;
        self
    }

    /// Makes this node clickable: a click emits `payload` as a
    /// [`UiEvent`](crate::input::UiEvent), and the node joins the Tab ring
    /// and reads as a button to assistive technology.
    pub fn on_click(mut self, payload: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Click, payload.into());
        self
    }

    /// Background while hovered (see the `hover_bg` field).
    pub fn hover_bg(mut self, c: Color) -> Self {
        self.interact_mut().hover_bg = Some(c);
        self
    }

    /// Background while dragged files are over this node (see the
    /// `drop_bg` field).
    pub fn drop_bg(mut self, c: Color) -> Self {
        self.interact_mut().drop_bg = Some(c);
        self
    }

    /// Paints `gradient` over this node's `bg`, under its border and
    /// its children (see the `gradient` field).
    pub fn gradient(mut self, gradient: crate::gradient::Gradient) -> Self {
        self.interact_mut().gradient = Some(gradient);
        self
    }

    /// Blurs what was drawn beneath this node, inside its rounded rect,
    /// by `radius` logical px (see the `backdrop_blur` field). A
    /// translucent `bg` over it makes frosted glass:
    ///
    /// ```
    /// # use kui_core::{Color, NodeSpec};
    /// let bar = NodeSpec::row().backdrop_blur(16.0).bg(Color::hex(0xffffff40));
    /// assert_eq!(bar.interact().backdrop_blur, 16.0);
    /// ```
    pub fn backdrop_blur(mut self, radius: f32) -> Self {
        self.interact_mut().backdrop_blur = radius.max(0.0);
        self
    }

    /// Turns this node and everything under it by `turns`, clockwise,
    /// about its pivot (the centre unless `pivot` says), after layout
    /// (see [`TransformSpec`], ADR 0043). Tweens with `transition`:
    ///
    /// ```
    /// # use kui_core::NodeSpec;
    /// let card = NodeSpec::column().rotate(0.02).transition(300.0);
    /// assert_eq!(card.transform_spec().unwrap().rotate, 0.02);
    /// ```
    pub fn rotate(mut self, turns: f32) -> Self {
        self.transform_mut().rotate = turns;
        self
    }

    /// Scales this node and everything under it by `scale` about its
    /// pivot, after layout (see [`TransformSpec`]); 1 is none.
    pub fn scale(mut self, scale: f32) -> Self {
        self.transform_mut().scale = scale;
        self
    }

    /// Stretches this node and everything under it by `sx` across, along
    /// its own axes before its turn, about its pivot (`scaleX`, ADR 0043's
    /// 2026-10-28 amendment); multiplies `scale`, 1 is none. Paint-only
    /// and tweened with `transition`, as `scale` is. What it holds
    /// stretches with it — a stroke widens across, a glyph is drawn wide.
    pub fn scale_x(mut self, sx: f32) -> Self {
        self.transform_mut().stretch.x = sx;
        self
    }

    /// Stretches this node and everything under it by `sy` down, about its
    /// pivot; see [`Self::scale_x`]. A plot whose range doubled is its
    /// new lines entering at `scale_y(2.0)` and settling to 1:
    ///
    /// ```
    /// # use kui_core::{Enter, NodeSpec};
    /// let plot = NodeSpec::column()
    ///     .pivot(0.5, 0.0)
    ///     .transition(240.0)
    ///     .enter(Enter::default().scale_y(2.0));
    /// assert_eq!(plot.anim().enter.unwrap().scale_y, Some(2.0));
    /// ```
    pub fn scale_y(mut self, sy: f32) -> Self {
        self.transform_mut().stretch.y = sy;
        self
    }

    /// The point `rotate`, `scale` and the stretch are about, as fractions
    /// of the box: `(0.5, 0.5)` — the default — is the centre, `(0.0,
    /// 1.0)` the bottom-left corner.
    pub fn pivot(mut self, fx: f32, fy: f32) -> Self {
        self.transform_mut().pivot = crate::geom::Vec2::new(fx, fy);
        self
    }

    /// Moves this node and everything under it `dx` px across from where
    /// layout put it, after layout (backlog C105): drawn, hit and read by
    /// assistive technology there, on whole pixels, while the room it
    /// takes and what `onLayout` reports stay its place's. Tweens with
    /// `transition`, and a `when` entry may set it — a button that lifts
    /// on hover and sinks on press:
    ///
    /// ```
    /// # use kui_core::{Cond, NodeSpec};
    /// let face = NodeSpec::row()
    ///     .transition(120.0)
    ///     .when(Cond::Hovered, |p| p.dy(-1.0))
    ///     .when(Cond::Pressed, |p| p.dy(1.0));
    /// assert_eq!(face.rules_spec().entries().len(), 2);
    /// ```
    pub fn dx(mut self, dx: f32) -> Self {
        self.transform_mut().translate.x = dx;
        self
    }

    /// Moves this node and everything under it `dy` px down from where
    /// layout put it; see [`Self::dx`].
    pub fn dy(mut self, dy: f32) -> Self {
        self.transform_mut().translate.y = dy;
        self
    }

    /// The node's transform, allocated on first write.
    #[inline]
    pub(crate) fn transform_mut(&mut self) -> &mut TransformSpec {
        self.interact_mut()
            .transform
            .get_or_insert_with(|| Box::new(TransformSpec::NONE))
    }

    /// The node's `rotate`, `scale`, `scaleX` / `scaleY`, `pivot` and
    /// `dx` / `dy` (ADR 0043, backlog C105), when it declares any.
    #[inline]
    pub fn transform_spec(&self) -> Option<TransformSpec> {
        self.interact
            .as_deref()
            .and_then(|i| i.transform.as_deref().copied())
    }

    /// A table's grid rules in `c` (see the `rules` field).
    pub fn rules(mut self, c: Color) -> Self {
        self.interact_mut().rules = Some(c);
        self
    }

    /// The rules' width in logical px; 1 when unset (see `rules`).
    pub fn rule_width(mut self, w: f32) -> Self {
        self.interact_mut().rule_w = w;
        self
    }

    /// Makes this node a selection scope (see the `selectable` field):
    /// the text inside it becomes one selectable run.
    pub fn selectable(mut self) -> Self {
        self.interact_mut().selectable = true;
        self
    }

    /// Makes this node's subtree a focus region (see the `focus_region`
    /// field): a Tab ring of its own, entered on purpose.
    pub fn focus_region(mut self) -> Self {
        self.interact_mut().focus_region = true;
        self
    }

    /// Draws this node only while its anchor is hovered or focus is
    /// inside it (see the `reveal_on_hover` field, ADR 0051): a row's
    /// secondary actions, shown for the row under the pointer.
    pub fn reveal_on_hover(mut self) -> Self {
        self.interact_mut().reveal_on_hover = true;
        self
    }

    /// Clicks on the press and hands the press on to what the click opens
    /// (see the `opens_on_press` field, backlog C108): a select field whose
    /// press opens its menu, a drag onto an option and a release picking
    /// it, as NSPopUpButton does.
    ///
    /// ```
    /// # use kui_core::NodeSpec;
    /// let field = NodeSpec::row().on_click("open").opens_on_press();
    /// assert!(field.interact().opens_on_press);
    /// ```
    pub fn opens_on_press(mut self) -> Self {
        self.interact_mut().opens_on_press = true;
        self
    }

    /// Whether a scroll gesture starting over this scroller at its limit
    /// goes on to the one around it (see [`Overscroll`]):
    /// `Overscroll::Contain` keeps it here.
    pub fn overscroll(mut self, o: Overscroll) -> Self {
        self.interact_mut().overscroll = o;
        self
    }

    /// What a host's hit query counts this box as (see [`HostHit`]).
    pub fn host_hit(mut self, h: HostHit) -> Self {
        self.interact_mut().host_hit = h;
        self
    }

    /// When this node's scrollbars are drawn (see [`ScrollbarMode`]).
    /// Scrolling itself is unchanged whatever the mode.
    pub fn scrollbar(mut self, mode: ScrollbarMode) -> Self {
        self.interact_mut().scrollbar.mode = mode;
        self
    }

    /// The thumb's width at rest, logical px (see [`Scrollbar::width`]).
    pub fn scrollbar_width(mut self, w: f32) -> Self {
        self.interact_mut().scrollbar.width = Some(w);
        self
    }

    /// The thumb's colour at rest (see [`Scrollbar::color`]).
    pub fn scrollbar_color(mut self, c: Color) -> Self {
        self.interact_mut().scrollbar.color = Some(c);
        self
    }

    /// The thumb's colour under the pointer or dragged (see
    /// [`Scrollbar::active_color`]).
    pub fn scrollbar_active_color(mut self, c: Color) -> Self {
        self.interact_mut().scrollbar.active_color = Some(c);
        self
    }

    /// Background while pressed (see the `pressed_bg` field).
    pub fn pressed_bg(mut self, c: Color) -> Self {
        self.interact_mut().pressed_bg = Some(c);
        self
    }

    /// Background while keyboard-visibly focused (see the `focus_bg`
    /// field); replaces the default focus ring.
    pub fn focus_bg(mut self, c: Color) -> Self {
        self.interact_mut().focus_bg = Some(c);
        self
    }

    /// The data row Tab enters this windowed composite on (see the
    /// `active_index` field).
    pub fn active_index(mut self, index: u64) -> Self {
        self.interact_mut().active_index = Some(index);
        self
    }

    /// The colour of the texts here and below that declare none (see the
    /// `text_color` field; backlog C130).
    pub fn text_color(mut self, c: Color) -> Self {
        self.interact_mut().text_color = Some(c);
        self
    }

    /// The core focus ring's colour here and below (see the `focus_ring`
    /// field); [`Color::TRANSPARENT`] turns the ring off.
    pub fn focus_ring(mut self, c: Color) -> Self {
        self.interact_mut().focus_ring = Some(c);
        self
    }

    /// Puts this node in the Tab ring (see the `focusable` field).
    pub fn focusable(mut self) -> Self {
        self.focusable = true;
        self
    }

    /// Hears focus entering and leaving this subtree (see the `on_focus`
    /// field).
    pub fn on_focus(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Focus, tag.into());
        self
    }

    /// A press here leaves keyboard focus where it was (see the
    /// `keep_focus` field).
    pub fn keep_focus(mut self) -> Self {
        self.events_mut().keep_focus = true;
        self
    }

    /// Makes this node the modal scope's entry focus (see the
    /// `initial_focus` field).
    pub fn initial_focus(mut self) -> Self {
        self.initial_focus = true;
        self
    }

    /// Makes this node inert (see the `disabled` field).
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Makes this node the frame's modal surface (see the `modal` field).
    #[inline]
    pub fn modal(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Modal, tag.into());
        self
    }

    /// Joins the hover group `name` (see the `hover_group` field).
    pub fn hover_group(mut self, name: &str) -> Self {
        self.interact_mut().hover_group = Some(Self::hover_group_id(name));
        self
    }

    /// Emits enter/leave events for this node (see the `on_hover` field).
    /// Pass a message the handler can match on; `Value::Null` if the node
    /// key is identification enough.
    pub fn on_hover(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Hover, tag.into());
        self
    }

    /// Makes this node a drop zone for files dragged in from the OS (see
    /// the `on_drop` field).
    pub fn on_drop(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Drop, tag.into());
        self
    }

    /// Plays a registered sound when this node is clicked (see the
    /// `click_sound` field).
    pub fn click_sound(mut self, sound: crate::resources::SoundId) -> Self {
        self.interact_mut().click_sound = Some(sound);
        self
    }

    /// Plays a registered sound when the pointer enters this node (see the
    /// `hover_sound` field).
    pub fn hover_sound(mut self, sound: crate::resources::SoundId) -> Self {
        self.interact_mut().hover_sound = Some(sound);
        self
    }

    /// Makes this node draggable (see the `on_drag` field). Pass a message
    /// the handler can match on; `Value::Null` if the node key is enough.
    pub fn on_drag(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Drag, tag.into());
        self
    }

    /// Keep the rect for [`crate::Ui::layout_of`]. A first or changed
    /// rect requests a follow-up frame so the next build can read it.
    /// No event is built unless [`Self::on_layout`] is also declared.
    pub fn track_layout(mut self) -> Self {
        self.track_layout = true;
        self
    }

    /// Reports this node's laid-out rect as an event whenever it changes
    /// (see the `on_layout` field). Pass a message the handler can match
    /// on; `Value::Null` if the node key is identification enough.
    pub fn on_layout(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Layout, tag.into());
        self
    }

    /// Reports the data rows in view as an event whenever they change (see
    /// [`Handler::Range`]): `range: {first, last}` in `tag`.
    pub fn on_range(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Range, tag.into());
        self
    }

    /// Reports a change of the matched own-size and window entries as an
    /// event (see [`Handler::Query`]): `query: {matched, width, height}`
    /// in `tag`.
    pub fn on_query(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Query, tag.into());
        self
    }

    /// The main axis: `Dir::Row` lays the children left to right,
    /// `Dir::Column` top to bottom. What a `when` entry turns a row into a
    /// column with.
    pub fn dir(mut self, dir: Dir) -> Self {
        self.layout.dir = dir;
        self
    }

    /// Appends an entry to the node's `when` list (ADR 0069): the props
    /// `f` sets apply while every condition of `cond` holds, over the
    /// node's own props and after the entries before it.
    ///
    /// ```rust
    /// use kui_core::{Cond, Dir, NodeSpec};
    ///
    /// let row = NodeSpec::row()
    ///     .grow_width()
    ///     .gap(16.0)
    ///     .when(Cond::width_below(600.0), |p| p.dir(Dir::Column).gap(8.0));
    /// assert_eq!(row.rules_spec().entries().len(), 1);
    /// ```
    ///
    /// An entry over the node's own size sets the layout of its children
    /// only (direction, gaps, padding, wrap, alignment, `min_column`, and
    /// which children it [`hide`](Self::hide)s); a prop it may not set is
    /// left out, and the core warns (`rule-prop-refused`).
    pub fn when(mut self, cond: crate::rules::Cond, f: impl Fn(NodeSpec) -> NodeSpec) -> Self {
        let rule = crate::rules::Rule::new(cond, &f);
        self.rules_mut().push(rule);
        self
    }

    /// Wraps a row into equal columns, as many as fit at `n` wide or more
    /// (ADR 0069, decision 17): every child as wide as a column, the last
    /// line's children too. CSS's `repeat(auto-fill, minmax(n, 1fr))`.
    pub fn min_column(mut self, n: f32) -> Self {
        self.rules_mut().min_column = n.max(0.0);
        self
    }

    /// Not laid out and not drawn (see [`NodeSpec::hidden`]).
    pub fn hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }

    /// Inside a `when` entry over the node's own size: the child keyed
    /// `label` is hidden while the entry matches — a control that gives
    /// way in a narrow row. Meaningless on a spec outside an entry.
    pub fn hide(mut self, label: &str) -> Self {
        self.rules_mut().hide.push(label.to_string());
        self
    }

    /// Asks the app for the row a type-ahead search names when no built
    /// row matches (see [`Handler::Typeahead`]): `typeahead: {text}` in
    /// `tag`.
    pub fn on_typeahead(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Typeahead, tag.into());
        self
    }

    /// Hears the keys a composite's focused item does not claim (see
    /// [`Handler::ItemKey`]): `itemkey: {code, …, item, index}` in `tag`.
    pub fn on_item_key(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::ItemKey, tag.into());
        self
    }

    /// What this node is to assistive technology (see the `role` field).
    pub fn role(mut self, role: Role) -> Self {
        self.access_mut().role = Some(role);
        self
    }

    /// The accessible name (see the `label` field). Takes an `Arc<str>`
    /// as well as a `&str`, so a view can keep one and hand it out every
    /// frame without allocating. The builder may reuse a previously
    /// declared string with identical contents. Custom inputs must expose
    /// the same text through `AsRef<str>` and `Into<Label>`.
    pub fn label(mut self, label: impl AsRef<str> + Into<Label>) -> Self {
        self.access_mut().label = Some(storage::label(label));
        self
    }

    /// The accessible description (see the `description` field).
    /// Accepts the same text inputs as [`Self::label`].
    pub fn description(mut self, description: impl AsRef<str> + Into<Label>) -> Self {
        self.access_mut().description = Some(storage::label(description));
        self
    }

    /// The on state for a checkbox, radio or switch. On a list item or
    /// cell, pass false for an unchecked item and omit for a plain one.
    pub fn checked(mut self, checked: bool) -> Self {
        let access = self.access_mut();
        access.checked = checked;
        access.checked_set = true;
        self
    }

    /// A checkbox that is neither on nor off (see the `mixed` field).
    pub fn mixed(mut self, mixed: bool) -> Self {
        self.access_mut().mixed = mixed;
        self
    }

    /// Whether this tab, list item, table row or link is selected.
    pub fn selected(mut self, selected: bool) -> Self {
        self.access_mut().selected = selected;
        self
    }

    /// Announce that this list or table allows multiple selected rows.
    /// Mark each selected row with [`Self::selected`].
    pub fn multiselectable(mut self) -> Self {
        self.access_mut().multiselectable = true;
        self
    }

    /// A disclosure's state (see the `expanded` field).
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.access_mut().expanded = Some(expanded);
        self
    }

    /// Marks this node a live region (see the `live` field).
    pub fn live(mut self, live: Live) -> Self {
        self.access_mut().live = live;
        self
    }

    /// A slider role's current value.
    pub fn value_now(mut self, v: f32) -> Self {
        self.access_mut().value_now = Some(v);
        self
    }

    pub fn value_min(mut self, v: f32) -> Self {
        self.access_mut().value_min = Some(v);
        self
    }

    pub fn value_max(mut self, v: f32) -> Self {
        self.access_mut().value_max = Some(v);
        self
    }

    /// How far one arrow key moves a slider (see the `value_step` field).
    /// A step that is not positive and finite clears it.
    pub fn value_step(mut self, v: f32) -> Self {
        self.access_mut().value_step = (v.is_finite() && v > 0.0).then_some(v);
        self
    }

    /// Asks the core for a slider's or an editor's changes (see the
    /// `on_change` field).
    pub fn on_change(mut self, message: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Change, message.into());
        self
    }

    /// An editor's Enter, as `message` (see the `on_submit` field).
    pub fn on_submit(mut self, message: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Submit, message.into());
        self
    }

    /// An editor's Escape, as `message` (see the `on_cancel` field).
    pub fn on_cancel(mut self, message: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Cancel, message.into());
        self
    }

    /// An editing key at the edge of the text, as `message` (see the
    /// `on_boundary` field).
    pub fn on_boundary(mut self, message: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Boundary, message.into());
        self
    }

    /// A menu choice for this node, as `message` (see the `on_menu`
    /// field).
    pub fn on_menu(mut self, message: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Menu, message.into());
        self
    }

    /// A copy past a virtual list's built rows, as `message` (see the
    /// `on_selection_range` field).
    pub fn on_selection_range(mut self, message: impl Into<Value>) -> Self {
        self.events_mut()
            .set(Handler::SelectionRange, message.into());
        self
    }

    /// What a slider's position reads as (see the `value_text` field).
    /// Accepts the same text inputs as [`Self::label`].
    pub fn value_text(mut self, text: impl AsRef<str> + Into<Label>) -> Self {
        self.access_mut().value_text = Some(storage::label(text));
        self
    }

    /// On a `Role::Line` of a custom editor: the caret's byte offset into
    /// this line's text (see the `caret` field).
    pub fn caret(mut self, offset: u32) -> Self {
        self.access_mut().caret = Some(offset);
        self
    }

    /// On a `Role::Line` of a custom editor: the byte offset where the
    /// selection's other end sits (see the `selection_anchor` field).
    pub fn selection_anchor(mut self, offset: u32) -> Self {
        self.access_mut().selection_anchor = Some(offset);
        self
    }

    /// On a `Role::Line` declaring `caret`: the caret is solid, not a
    /// caret to blink (see the `caret_solid` field). A block caret in a
    /// modal editor's normal mode — the one thing that otherwise asks an
    /// idle app for a frame twice a second.
    pub fn caret_solid(mut self) -> Self {
        self.access_mut().caret_solid = true;
        self
    }

    /// Makes this node a key sink (see `NodeSpec::on_key` field). Pass a
    /// message the handler can match on; `Value::Null` if the node key is
    /// identification enough.
    pub fn on_key(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Key, tag.into());
        self
    }

    /// A key sink with no message — `on_key(Value::Null)`, for a handler
    /// that knows the node by its key.
    #[inline]
    pub fn key_sink(self) -> Self {
        self.on_key(Value::Null)
    }

    /// Focus this key sink on primary presses inside it, including presses
    /// on clickable children. A terminal pane can receive Space and Enter
    /// while its grid still handles selection. An editor or a nested key
    /// sink owns its own keyboard. A toolbar's [`Self::keep_focus`] still
    /// preserves the previous focus and selection. Requires [`Self::on_key`]
    /// or [`Self::key_sink`] on this node.
    pub fn keep_keyboard(mut self) -> Self {
        self.events_mut().keep_keyboard = true;
        self
    }

    /// Delivers releases to this key sink as well as presses (see the
    /// `key_up` field). Meaningless without `on_key`.
    pub fn key_up(mut self) -> Self {
        self.events_mut().key_up = true;
        self
    }

    /// Delivers the modifier and lock keys to this key sink as keys of
    /// their own (see the `modifier_keys` field). Meaningless without
    /// `on_key`.
    pub fn modifier_keys(mut self) -> Self {
        self.events_mut().modifier_keys = true;
        self
    }

    /// Asks for force-click events on this node (see the
    /// `on_force_click` field).
    pub fn on_force_click(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::ForceClick, tag.into());
        self
    }

    /// Asks for the non-primary buttons pressed over this node as events,
    /// each captured by it until its release (see the `on_button` field):
    /// this message with `button: {phase, button, x, y}` in it. Every
    /// such button unless [`NodeSpec::buttons`] narrows it.
    pub fn on_button(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Button, tag.into());
        self
    }

    /// Which non-primary buttons `on_button` claims (see the `buttons`
    /// field): `Buttons::MIDDLE`, `Buttons::SECONDARY | Buttons::MIDDLE`.
    /// Meaningless without `on_button`.
    pub fn buttons(mut self, buttons: Buttons) -> Self {
        self.events_mut().buttons = buttons;
        self
    }

    /// Asks for the wheel over this node as events (see the `on_scroll`
    /// field): this message with `scroll: {x, y, dx, dy, lines}` in it,
    /// and a trackpad's pinch the same with `zoom`, the magnification
    /// (backlog F256).
    pub fn on_scroll(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::Scroll, tag.into());
        self
    }

    /// Which axes `on_scroll` takes (see the `scroll_axes` field):
    /// `ScrollAxes::Y` for a terminal's history, so a sideways gesture
    /// passes it by. Meaningless without `on_scroll`.
    pub fn scroll_axes(mut self, axes: ScrollAxes) -> Self {
        self.events_mut().scroll_axes = axes;
        self
    }

    /// The modifiers `on_scroll` is for (see the `scroll_mods` field):
    /// `KeyMods::NONE.with_ctrl().with_super()` hears a wheel turned with
    /// Ctrl or ⌘ held, ahead of every scroller under the pointer, and no
    /// other wheel. Meaningless without `on_scroll`.
    pub fn scroll_mods(mut self, mods: crate::input::KeyMods) -> Self {
        self.events_mut().scroll_mods = mods;
        self
    }

    /// Asks for a context menu on this node (see the `on_context_menu`
    /// field). Pass a message the handler can match on; `Value::Null` if
    /// the node key is identification enough.
    pub fn on_context_menu(mut self, tag: impl Into<Value>) -> Self {
        self.events_mut().set(Handler::ContextMenu, tag.into());
        self
    }

    /// Animates changes to this node's sizing amounts, colors and radius
    /// over `duration_ms` (cubic ease-out); see [`crate::anim`]. Only the
    /// duration: an easing or repeat already declared survives, so the
    /// transition props compose in any order.
    ///
    /// On a scroll container it also eases the offset a `reveal` or a
    /// `set_scroll` moves it to; the wheel, the thumb and a drag past the
    /// edge still land whole.
    ///
    /// ```rust
    /// use kui_core::{Easing, NodeSpec, Sizing};
    /// // Eases toward whatever width the view declares next frame.
    /// let pane = NodeSpec::column().width(Sizing::Fixed(240.0)).transition(180.0).easing(Easing::Smooth);
    /// assert_eq!(pane.transition.unwrap().duration_ms, 180.0);
    /// ```
    pub fn transition(mut self, duration_ms: f32) -> Self {
        let t = self.transition.get_or_insert(Transition::ms(duration_ms));
        t.duration_ms = duration_ms;
        self
    }

    /// The whole [`Transition`] at once, replacing any declared so far.
    pub fn transition_with(mut self, t: Transition) -> Self {
        self.transition = Some(t);
        self
    }

    /// Also ease this node's position (see the `slide` field); sets a
    /// default 200ms transition if none was declared yet.
    pub fn slide(mut self) -> Self {
        self.transition.get_or_insert(Transition::ms(200.0));
        self.slide = true;
        self
    }

    /// Paint after the siblings (see the `over_siblings` field).
    pub fn over_siblings(mut self) -> Self {
        self.over_siblings = true;
        self
    }

    /// Paint the floats under this node in tree order (see the
    /// `floats_in_order` field).
    pub fn floats_in_order(mut self) -> Self {
        self.floats_in_order = true;
        self
    }

    /// Easing for the node's transition (sets a default 200ms one if none
    /// was declared yet).
    pub fn easing(mut self, easing: Easing) -> Self {
        let t = self.transition.get_or_insert(Transition::ms(200.0));
        t.easing = easing;
        self
    }

    /// How far the node's spring overshoots, 0 (glides in) to
    /// [`crate::anim::MAX_BOUNCE`] — in place of the spring easing's own
    /// bounce, and on a timed easing in place of the curve, making it a
    /// spring (see [`Transition::bounce`]). Sets a default 200ms
    /// transition if none was declared yet.
    pub fn bounce(mut self, bounce: f32) -> Self {
        let t = self.transition.get_or_insert(Transition::ms(200.0));
        *t = t.bounce(bounce);
        self
    }

    /// How this node's `keyframes` cycle (CSS's `animation-direction`);
    /// sets a default 200ms transition if none was declared yet.
    pub fn repeat(mut self, repeat: Repeat) -> Self {
        let t = self.transition.get_or_insert(Transition::ms(200.0));
        t.repeat = repeat;
        self
    }

    /// Holds this node's keyframe cycle back by `delay_ms` (CSS's
    /// `animation-delay`), so siblings given different delays run out of
    /// phase — a cascade, a chase light. Sets a default 200ms transition if
    /// none was declared yet.
    pub fn delay(mut self, delay_ms: f32) -> Self {
        let t = self.transition.get_or_insert(Transition::ms(200.0));
        t.delay_ms = delay_ms;
        self
    }

    /// Cycles the slots these stops name (see the `keyframes` field); sets
    /// a default 200ms transition if none was declared yet.
    pub fn keyframes(mut self, stops: Vec<Keyframe>) -> Self {
        self.transition.get_or_insert(Transition::ms(200.0));
        self.anim_mut().keyframes = stops;
        self
    }

    /// Runs this node's keyframe cycle `n` times and then rests where the
    /// last one ended (see the `iterations` field, backlog F133): a burst,
    /// a shake, a bounce that plays once. A count that is not a positive
    /// number is the default, for ever.
    ///
    /// ```
    /// # use kui_core::{Keyframe, NodeSpec};
    /// let pop = NodeSpec::column()
    ///     .transition(300.0)
    ///     .keyframes(vec![Keyframe::default().scale(1.0), Keyframe::default().scale(1.2)])
    ///     .iterations(1.0);
    /// assert_eq!(pop.anim().iterations, Some(1.0));
    /// ```
    pub fn iterations(mut self, n: f32) -> Self {
        self.anim_mut().iterations = (n.is_finite() && n > 0.0).then_some(n);
        self
    }

    /// Keeps this node's `keyframes` cycle running when the user asked for
    /// reduced motion (see the `essential_motion` field, backlog C107):
    /// for motion that carries meaning, a spinner or an under-way bar.
    /// Without it a cycle that runs for ever holds still there and a
    /// finite one rests where it ends.
    ///
    /// ```
    /// # use kui_core::{Keyframe, NodeSpec};
    /// let spinner = NodeSpec::column()
    ///     .transition(800.0)
    ///     .keyframes(vec![Keyframe::default().rotate(0.0), Keyframe::default().rotate(1.0)])
    ///     .essential_motion();
    /// assert!(spinner.anim().essential_motion);
    /// ```
    pub fn essential_motion(mut self) -> Self {
        self.anim_mut().essential_motion = true;
        self
    }

    /// Eases this node in from `enter` on its first sight (see the `enter`
    /// field); sets a default 200ms transition if none was declared yet.
    pub fn enter(mut self, enter: Enter) -> Self {
        self.transition.get_or_insert(Transition::ms(200.0));
        self.anim_mut().enter = Some(enter);
        self
    }

    /// Eases this node out to `exit` after the view stops declaring it
    /// (see the `exit` field); sets a default 200ms transition if none was
    /// declared yet.
    pub fn exit(mut self, exit: Enter) -> Self {
        self.transition.get_or_insert(Transition::ms(200.0));
        self.anim_mut().exit = Some(exit);
        self
    }

    /// Pressing this node starts an OS window drag (drivers promote a quick
    /// second press to a maximize toggle).
    pub fn window_drag(mut self) -> Self {
        self.window = Some(WindowRole::Drag);
        self
    }

    /// Clicking this node emits the button's `WindowCommand`.
    pub fn window_button(mut self, button: WindowButton) -> Self {
        self.window = Some(WindowRole::Button(button));
        self
    }

    /// The pointer shape over this node (see the `cursor` field).
    pub fn cursor(mut self, shape: CursorShape) -> Self {
        self.cursor = Some(shape);
        self
    }
}

/// Which face a text shapes with: one of the three stock families, or a
/// font registered with the core.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontFamily {
    #[default]
    Sans,
    Serif,
    Mono,
    /// A font registered with the core (`Core::add_font_data` from file
    /// bytes, or `Core::add_system_font` by installed family name). A
    /// stale handle shapes as sans-serif. Not on the wire as a family:
    /// the `font` row carries the handle.
    Custom(crate::resources::FontId),
}

impl FontFamily {
    /// The three stock families, in wire order: a binding sends the index.
    /// `Custom` is not a family on the wire; the `font` row is.
    pub const ALL: &'static [FontFamily] = &[FontFamily::Sans, FontFamily::Serif, FontFamily::Mono];

    /// The spelling every binding uses; a registered font has none.
    pub fn name(self) -> Option<&'static str> {
        match self {
            FontFamily::Sans => Some("sans"),
            FontFamily::Serif => Some("serif"),
            FontFamily::Mono => Some("mono"),
            FontFamily::Custom(_) => None,
        }
    }

    /// The variant `schema::FAMILIES` index `i` names; `Sans` for an
    /// index this build lacks.
    pub fn from_index(i: usize) -> FontFamily {
        Self::ALL.get(i).copied().unwrap_or_default()
    }
}

/// How a text node breaks lines at its width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextWrap {
    /// Break between words; a word wider than the line breaks by glyph.
    #[default]
    Word,
    /// Break anywhere (URLs, hashes, code).
    Glyph,
    /// Never break at the width: one line per paragraph, clipped to the
    /// node's box (explicit newlines still break).
    None,
    /// `Word`, but whitespace takes its room like any glyph — CSS's
    /// `white-space: break-spaces`: a space that does not fit starts the
    /// next row instead of hanging past the edge or vanishing at the
    /// break, so every byte has a place inside the box. An editor's
    /// wrapped line, whose caret stands on each space. A text with line
    /// breaks of its own, a `max_lines` or an `ellipsis` wraps as `Word`.
    BreakSpaces,
}

/// The OpenType features a style asks the shaper for: up to
/// [`FontFeatures::MAX`] four-letter tags with a value each. `liga` 0
/// keeps a coding font from joining `->`, `tnum` 1 gives tabular figures,
/// `ss01` 1 turns on a stylistic set. Plain data and `Copy`, since a
/// `TextStyle` is; the spelling every binding shares is
/// [`FontFeatures::parse`]'s.
///
/// ```rust
/// use kui_core::{FontFeatures, TextStyle};
/// let code = TextStyle::new(13.0).mono().features(FontFeatures::parse("-liga -calt tnum"));
/// assert_eq!(code.features.len(), 3);
/// assert_eq!(code.features.to_string_spelling(), "liga=0 calt=0 tnum=1");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FontFeatures {
    tags: [[u8; 4]; FontFeatures::MAX],
    values: [u32; FontFeatures::MAX],
    len: u8,
}

impl FontFeatures {
    /// How many features a style can carry. Eight is more than any one
    /// text asks for and keeps the style small.
    pub const MAX: usize = 8;

    /// No features: the font's own defaults.
    pub const fn new() -> Self {
        Self {
            tags: [[b' '; 4]; Self::MAX],
            values: [0; Self::MAX],
            len: 0,
        }
    }

    /// Adds or replaces `tag` (four ASCII characters; shorter is padded
    /// with spaces, longer is cut) with `value`. Past `MAX` the feature is
    /// dropped rather than the style refused.
    pub fn set(mut self, tag: &str, value: u32) -> Self {
        let mut t = [b' '; 4];
        for (i, b) in tag.bytes().take(4).enumerate() {
            t[i] = b;
        }
        let n = self.len as usize;
        if let Some(i) = self.tags[..n].iter().position(|x| *x == t) {
            self.values[i] = value;
        } else if n < Self::MAX {
            self.tags[n] = t;
            self.values[n] = value;
            self.len += 1;
        }
        self
    }

    /// The spelling every binding shares: tags separated by whitespace or
    /// commas, each `tag=value`, a bare `tag` meaning 1 and `-tag` meaning
    /// 0 — `"liga=0 calt=0 tnum"`, `"-liga,-calt"`. Anything else in the
    /// string is skipped.
    pub fn parse(s: &str) -> Self {
        let mut out = Self::new();
        for item in s.split(|c: char| c.is_whitespace() || c == ',') {
            if item.is_empty() {
                continue;
            }
            let (tag, value) = if let Some((t, v)) = item.split_once('=') {
                (t, v.trim().parse::<u32>().unwrap_or(0))
            } else if let Some(t) = item.strip_prefix('-') {
                (t, 0)
            } else if let Some(t) = item.strip_prefix('+') {
                (t, 1)
            } else {
                (item, 1)
            };
            let tag = tag.trim();
            if !tag.is_empty() {
                out = out.set(tag, value);
            }
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    /// Every feature, in the order set, as `(tag, value)`.
    pub fn iter(&self) -> impl Iterator<Item = (&[u8; 4], u32)> + '_ {
        let n = self.len as usize;
        self.tags[..n].iter().zip(self.values[..n].iter().copied())
    }

    /// What `parse` reads: `tag=value` pairs joined by spaces.
    pub fn to_string_spelling(&self) -> String {
        self.iter()
            .map(|(t, v)| format!("{}={}", String::from_utf8_lossy(t).trim_end(), v))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// How a run of text is shaped and painted: size, line height, colour,
/// family, wrapping, line limits, OpenType features and decorations.
///
/// [`TextStyle::new`] takes the font size and derives a line height; the
/// rest are builders. A style with no colour paints in the theme's
/// foreground, so plain text is legible on both the light and dark base.
///
/// ```rust
/// use kui_core::{Color, FontFamily, TextStyle, TextWrap};
///
/// let body = TextStyle::new(15.0).line_height(22.0);
/// let caption = TextStyle::new(12.0).color(Color::hex(0x8a8fa3ff)).max_lines(2).ellipsis();
/// let code = TextStyle::new(13.0).family(FontFamily::Mono).wrap(TextWrap::None);
/// let link = TextStyle::new(15.0).underline().color(Color::hex(0x3b5bd4ff));
///
/// assert_eq!(body.color, None); // the theme's foreground
/// assert_eq!(caption.max_lines, 2);
/// assert!(code.wrap == TextWrap::None && link.underline);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub line_height: f32,
    /// `None` is the theme's foreground, filled in as the text enters the
    /// tree so nothing downstream of that ever sees a `None`.
    pub color: Option<Color>,
    pub family: FontFamily,
    pub wrap: TextWrap,
    /// At most this many lines are laid out; 0 = unlimited.
    pub max_lines: u32,
    /// End the last line with "…" when the text was cut off. Alone it
    /// means a single line (`max_lines` 1); with `max_lines` it clamps.
    pub ellipsis: bool,
    /// OpenType features for the shaper; none by default, which is the
    /// font's own defaults (ligatures on, where it has them).
    pub features: FontFeatures,
    /// A line under every glyph, where the face puts its underline. Paint
    /// only: not part of what the text is shaped as.
    pub underline: bool,
    /// The underline's own colour; `None` is the text's.
    pub underline_color: Option<Color>,
    /// The underline's shape: a line, a wave, dots.
    pub underline_style: UnderlineStyle,
    /// A line through every glyph, where the face puts its strikeout.
    pub strikethrough: bool,
    /// The family's bold, as a span's `bold` is (backlog F150): its bold
    /// face, or its regular drawn bold where it has none (backlog F100).
    /// A span inside is bold too; it cannot be lighter than its text.
    pub bold: bool,
    /// The first letter as an initial — a drop cap — this many lines
    /// tall (backlog F164): its top level with the first line's capitals,
    /// its foot on the last one's baseline, the lines beside it moved in
    /// past it and the ones below at full width again, as CSS's
    /// `initial-letter`. The letter is the text's first, with any opening
    /// punctuation before it; it keeps its span's face and colour and is
    /// sized to the drop. Still one text: a caret, a hit, a selection and
    /// the access tree read it where it is drawn. 0 and 1 are none; a text
    /// with a `max_lines` or an `ellipsis`, a right-to-left one and an
    /// editor have none.
    pub initial_letter: u32,
}

/// The shape of an underline: the face's line, a wave under a diagnostic,
/// dots. Where it goes and how thick it is are the face's
/// recommendation either way; a wave is three strokes tall around the
/// line's centre with a six-stroke period, dots two strokes across and
/// four apart (`crate::deco`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnderlineStyle {
    #[default]
    Solid,
    Wavy,
    Dotted,
}

impl UnderlineStyle {
    /// The spellings, in discriminant order (`underlineStyle` /
    /// `underline_style`; C's `KUI_UNDERLINE_*`).
    pub const NAMES: &[&str] = &["solid", "wavy", "dotted"];

    pub fn from_index(i: u32) -> Self {
        match i {
            1 => Self::Wavy,
            2 => Self::Dotted,
            _ => Self::Solid,
        }
    }

    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        Self::new(16.0)
    }
}

impl TextStyle {
    /// A style at `size` logical px, sans, in the theme's foreground, with
    /// a line height of 1.35 times the size, rounded.
    pub fn new(size: f32) -> Self {
        Self {
            size,
            line_height: (size * 1.35).round(),
            color: None,
            family: FontFamily::Sans,
            wrap: TextWrap::Word,
            max_lines: 0,
            ellipsis: false,
            features: FontFeatures::new(),
            underline: false,
            underline_color: None,
            underline_style: UnderlineStyle::Solid,
            strikethrough: false,
            bold: false,
            initial_letter: 0,
        }
    }

    /// Underlines the text in its own colour.
    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    /// An underline in its own colour rather than the text's (a
    /// diagnostic's red under keyword-coloured text). Turns the underline
    /// on.
    pub fn underline_color(mut self, c: Color) -> Self {
        self.underline = true;
        self.underline_color = Some(c);
        self
    }

    /// An underline of this shape. Turns the underline on.
    pub fn underline_style(mut self, s: UnderlineStyle) -> Self {
        self.underline = true;
        self.underline_style = s;
        self
    }

    /// A line through the text.
    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }

    /// The family's bold (backlog F150).
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    /// The first letter dropped through `lines` lines, an initial
    /// (backlog F164): see the field of that name.
    pub fn initial_letter(mut self, lines: u32) -> Self {
        self.initial_letter = lines;
        self
    }

    /// OpenType features for the shaper; see [`FontFeatures`].
    pub fn features(mut self, f: FontFeatures) -> Self {
        self.features = f;
        self
    }

    /// The face to shape with.
    pub fn family(mut self, f: FontFamily) -> Self {
        self.family = f;
        self
    }

    /// The stock monospace family.
    pub fn mono(self) -> Self {
        self.family(FontFamily::Mono)
    }

    /// Shape with a registered font (see `FontFamily::Custom`).
    pub fn font(self, id: crate::resources::FontId) -> Self {
        self.family(FontFamily::Custom(id))
    }

    /// The line height in logical px, replacing the derived one.
    pub fn line_height(mut self, lh: f32) -> Self {
        self.line_height = lh;
        self
    }

    /// How lines break at the node's width.
    pub fn wrap(mut self, wrap: TextWrap) -> Self {
        self.wrap = wrap;
        self
    }

    /// One line per paragraph, clipped to the node (`TextWrap::None`).
    pub fn nowrap(self) -> Self {
        self.wrap(TextWrap::None)
    }

    /// Lay out at most `n` lines (0 = unlimited).
    pub fn max_lines(mut self, n: u32) -> Self {
        self.max_lines = n;
        self
    }

    /// Truncate with "…" instead of overflowing: a single line unless
    /// `max_lines` says otherwise.
    pub fn ellipsis(mut self) -> Self {
        self.ellipsis = true;
        self
    }

    /// The text colour, instead of the theme's foreground.
    pub fn color(mut self, c: Color) -> Self {
        self.color = Some(c);
        self
    }

    /// This style with `fg` where it named no colour of its own: what the
    /// core stamps on as the text enters the tree, so the shaping caches,
    /// the display list and every binding see a resolved colour.
    pub fn or_fg(mut self, fg: Color) -> Self {
        self.color = Some(self.color.unwrap_or(fg));
        self
    }

    /// The colour this style paints in, falling back to what kui painted
    /// before there were themes. For the handful of places that hold a
    /// style the core never stamped.
    pub fn color_or_default(&self) -> Color {
        self.color.unwrap_or(crate::theme::Theme::DEFAULT_FG)
    }
}

/// Hand-written so that a group whose box was allocated but left at its
/// defaults — `.selected(false)` on a fresh spec — equals one whose box was
/// never allocated at all. The derived version compared `None` against
/// `Some(EMPTY)` and called them different, which is a difference the boxing
/// introduced rather than one a caller declared.
impl PartialEq for NodeSpec {
    fn eq(&self, other: &Self) -> bool {
        self.layout == other.layout
            && self.style == other.style
            && self.hoverable == other.hoverable
            && self.animate == other.animate
            && self.accent == other.accent
            && self.window == other.window
            && self.transition == other.transition
            && self.slide == other.slide
            && self.over_siblings == other.over_siblings
            && self.floats_in_order == other.floats_in_order
            && self.focusable == other.focusable
            && self.initial_focus == other.initial_focus
            && self.disabled == other.disabled
            && self.cursor == other.cursor
            && self.events() == other.events()
            && self.anim() == other.anim()
            && self.access() == other.access()
            && self.interact() == other.interact()
            && self.hidden == other.hidden
            && self.track_layout == other.track_layout
    }
}

#[cfg(test)]
mod size_tests {
    use super::*;

    #[test]
    fn replay_clone_restores_every_field_and_reuses_boxes() {
        let payload = |kind: &str| Value::map([("kind", Value::str(kind)), ("row", Value::Int(7))]);
        let source = NodeSpec::row()
            .size(90.0, 30.0)
            .on_click(payload("new"))
            .hover_bg(Color::hex(0x123456ff))
            .label("row")
            .rotate(0.25)
            .exit(Enter::default());
        let mut previous = source.clone();
        previous.events_mut().set(Handler::Click, payload("old"));
        let old_box = previous.events.as_deref().unwrap() as *const EventSpec;
        let old_string = previous
            .events()
            .on_click()
            .unwrap()
            .get_str("kind")
            .unwrap()
            .as_ptr();
        let old_access = previous.access.as_deref().unwrap() as *const AccessSpec;
        previous.access_mut().label = Some("stale".into());
        let mut cloned = source.clone_reusing(SpecStorage::take(&mut previous));
        assert_eq!(
            cloned.access.as_deref().unwrap() as *const AccessSpec,
            old_access
        );
        assert_eq!(cloned, source.clone());
        assert_eq!(
            cloned.events.as_deref().unwrap() as *const EventSpec,
            old_box
        );
        assert_eq!(
            cloned
                .events()
                .on_click()
                .unwrap()
                .get_str("kind")
                .unwrap()
                .as_ptr(),
            old_string
        );
        // Reuse is not sharing: mutating this frame cannot change the
        // untouched declaration in the journal.
        cloned.events_mut().set(Handler::Click, payload("bad"));
        assert_eq!(
            source.events().on_click().unwrap().get_str("kind"),
            Some("new")
        );
        assert!(
            NodeSpec::default()
                .clone_reusing(SpecStorage::take(&mut cloned))
                .events
                .is_none()
        );
    }

    #[test]
    fn replay_event_restore_handles_changed_rows_flags_and_spilled_storage() {
        let kinds = [Handler::Click, Handler::Drag, Handler::Key, Handler::Hover];
        for old_len in 0..=kinds.len() {
            for new_len in 0..=kinds.len() {
                let mut source = NodeSpec::default();
                let mut old = Box::new(EventSpec::default());
                for kind in kinds.iter().take(old_len) {
                    old.set(*kind, Value::str("old"));
                }
                for kind in kinds.iter().rev().take(new_len) {
                    source
                        .events_mut()
                        .set(*kind, Value::list([Value::str("new"), Value::Int(3)]));
                }
                let events = source.events_mut();
                events.key_up = true;
                events.modifier_keys = true;
                events.buttons = Buttons::MIDDLE;
                events.scroll_axes = ScrollAxes::Y;
                events.scroll_mods = crate::input::KeyMods::NONE.with_shift();
                events.keep_focus = true;
                events.keep_keyboard = true;
                assert_eq!(
                    source.clone_reusing(SpecStorage {
                        events: Some(old),
                        ..Default::default()
                    }),
                    source.clone()
                );
            }
        }
    }

    /// `NodeSpec` is moved by value for every node a frame builds — through
    /// the builder chain, `Core::open`, `open_with_key` and into
    /// `Vec<NodeSpec>` in `Tree::push` — so its size is a per-node cost that
    /// every app pays whether or not it declares the fields. It reached 728
    /// bytes one feature at a time and cost ~2.5x on the frame benches before
    /// anyone measured it.
    ///
    /// This is the number a review can fail. Adding a prop is fine; adding it
    /// *inline* past this bound is the thing to notice. Put cold fields in one
    /// of the boxed groups instead, and only raise this if the field is read
    /// on every node of every frame.
    #[test]
    fn node_spec_stays_small() {
        const BOUND: usize = 256;
        let size = std::mem::size_of::<NodeSpec>();
        assert!(
            size <= BOUND,
            "NodeSpec is {size} bytes, over the {BOUND}-byte bound. It is copied \
             per node per frame; put cold fields in EventSpec / AnimSpec / \
             AccessSpec / InteractSpec rather than inline. See C15."
        );
    }

    /// The groups exist to be absent: a node declaring none of them carries
    /// four null pointers, not four structs.
    #[test]
    fn an_undeclared_group_costs_a_pointer() {
        let spec = NodeSpec::default();
        assert!(spec.events.is_none() && spec.anim.is_none());
        assert!(spec.access.is_none() && spec.interact.is_none());
        // and reads still work, without allocating
        assert!(spec.events().on_click().is_none());
        assert_eq!(spec.access().role, None);
    }

    /// An allocated-but-default group is still equal to no group at all.
    #[test]
    fn an_empty_group_equals_no_group() {
        assert_eq!(NodeSpec::default().selected(false), NodeSpec::default());
        assert_ne!(NodeSpec::default().checked(false), NodeSpec::default());
    }

    /// A node that declares events pays for the rows it declares, not for a
    /// slot per handler: with a slot each, the group was 592 bytes for every
    /// node with so much as a click.
    #[test]
    fn event_spec_is_sparse() {
        const BOUND: usize = 112;
        let size = std::mem::size_of::<EventSpec>();
        assert!(
            size <= BOUND,
            "EventSpec is {size} bytes, over the {BOUND}-byte bound. A handler \
             is a row in its list, not a field of its own."
        );
    }

    /// Rows are kept in [`Handler`] order, so two nodes declaring the same
    /// handlers in another order are the same spec, and a row declared twice
    /// keeps the later message.
    #[test]
    fn handler_rows_are_ordered_and_unique() {
        let a = NodeSpec::default().on_key("k").on_click("c").on_click("c2");
        let b = NodeSpec::default().on_click("c2").on_key("k");
        assert_eq!(a, b);
        let rows: Vec<_> = a.events().handlers().map(|(h, _)| h).collect();
        assert_eq!(rows, [Handler::Click, Handler::Key]);
        assert_eq!(a.events().on_click(), Some(&Value::str("c2")));
    }
}
