//! The renderer boundary: a flat list of quads in physical pixels.
//!
//! A backend needs exactly two abilities: draw these quads, and mirror the
//! glyph atlas to a texture. Everything else (layout, shaping, styling)
//! happened already. [`Core::output`](crate::Core::output) hands out the
//! finished frame's [`DisplayList`] together with the window's
//! [`GlyphAtlas`](crate::atlas::GlyphAtlas).
//!
//! Consuming one frame:
//!
//! ```rust
//! use kui_core::{Color, Core, NodeSpec, QuadKind, Size};
//!
//! let mut core = Core::new();
//! let mut ui = core.frame(Size::new(200.0, 100.0), 2.0);
//! ui.leaf(NodeSpec::row().size(50.0, 20.0).bg(Color::WHITE));
//! ui.finish();
//!
//! let (list, atlas) = core.output();
//! if let Some([x, y, w, h]) = atlas.dirty_rect() {
//!     // Upload that rect of `atlas.pixels` (RGBA, `atlas.size` square,
//!     // rows of `atlas.size * 4` bytes). When `atlas.epoch` moved, the
//!     // page was replaced: re-create the texture; the rect is all of it.
//!     atlas.mark_uploaded();
//! }
//! for quad in &list.quads {
//!     let clip = list.clip_of(quad); // physical px, like `quad.rect`
//!     match quad.kind {
//!         QuadKind::Solid => { /* rounded rect, optional border */ }
//!         QuadKind::GlyphMask | QuadKind::GlyphColor | QuadKind::GlyphSubpixel => {
//!             /* sample the atlas at the texel rect in `quad.uv` */
//!         }
//!         _ => { /* see each variant's doc */ }
//!     }
//!     let _ = clip;
//! }
//! assert_eq!(list.scale, 2.0);
//! // 50 logical px at scale 2.
//! assert!(list.quads.iter().any(|q| q.kind == QuadKind::Solid && q.rect.w == 100.0));
//! ```
//!
//! Quads are in paint order. Every quad names an entry of
//! [`DisplayList::clips`]; a [`QuadKind::Fragment`] or
//! [`QuadKind::Texture`] quad also names an entry of
//! [`DisplayList::fragments`] or [`DisplayList::textures`] through
//! `uv[0]`, and the list carries what a backend needs to compile or upload
//! those the first time it meets them.

use crate::color::Color;
use crate::geom::{Rect, Size, Transform};

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuadKind {
    /// Rounded rect with optional border; ignores uv.
    Solid,
    /// Alpha-mask glyph: atlas alpha times `color`.
    GlyphMask,
    /// Color bitmap glyph (emoji): atlas rgb, alpha times `color.a`.
    GlyphColor,
    /// Registered image blitted into the atlas: atlas rgba tinted by
    /// `color` (white = as-is), rounded by `radius` like a solid.
    /// `border_w` is the `sampling` flag — 0 linear, 1 nearest — a slot this
    /// kind had no other use for; `blur` is 0.
    Image,
    /// LCD subpixel glyph: atlas rgb is per-channel coverage (times
    /// `color.a`), `color.rgb` the text color. Needs per-channel (dual
    /// source) blending; a backend without it treats the atlas alpha as a
    /// plain mask.
    GlyphSubpixel,
    /// Drop shadow: `color` filling a rounded rect inset from `rect` by
    /// `blur` on every side, its edge ramped over `blur` px. The core
    /// emits it just before the node's own quads, already offset and
    /// spread, so a backend only has to soften the SDF it already
    /// computes. `uv`, `border_color` (but its alpha, zero) and
    /// `border_w` carry the node's own rounded rect, which the shadow is
    /// not drawn under, as CSS's `box-shadow` is not
    /// ([`Quad::shadow_knockout`]): through a translucent node, or one its
    /// group opacity fades, what shows is what lies under the node, not
    /// its shadow. A backend that ignores them draws the shadow whole
    /// beneath the node, as kui did before.
    Shadow,
    /// A round-capped stroke between two endpoints.
    /// `uv` holds the endpoints
    /// as `[x0, y0, x1, y1]` in physical px, each an `f32` stored through
    /// `to_bits` — [`Quad::segment_ends`] reads them back — `border_w` is
    /// the stroke width and `color` the stroke. `rect` is the bounding
    /// box, the endpoints inflated by half the width plus two logical px
    /// so the edge ramp is never cut by the quad's own edge. A backend
    /// evaluates an SDF capsule against the fragment's position. Ignores
    /// `radius`, `border_color` and `blur`.
    Segment,
    /// A box a host-registered WGSL function paints.
    /// `uv[0]` indexes [`DisplayList::fragments`], which carries the
    /// handle and the sixteen parameters; the other three words of `uv`
    /// are zero. `rect`, `radius`, `clip` and `clip_radius` are the
    /// node's and mean what they mean everywhere else — the backend
    /// rounds and clips a fragment exactly as it rounds and clips a
    /// solid. `color` carries the group opacity in its alpha and nothing
    /// else (`rgb` is zero), because a fragment returns its own colour
    /// and a faded subtree still has to fade it. `border_color`,
    /// `border_w` and `blur` are zero and ignored. A backend that cannot
    /// draw one — anything predating this kind — draws nothing, which is
    /// what a missing handle does too.
    Fragment,
    /// A registered image drawn from a texture of its own rather than the
    /// atlas: one that did
    /// not fit a page, or whose pixels the app has replaced. `uv[0]`
    /// indexes [`DisplayList::textures`], which carries the handle and the
    /// texel rect *in that texture*; the other three words of `uv` are
    /// zero. Everything else is what an `Image` quad's is — `rect`,
    /// `radius`, `clip`, `color` as a tint (white = as-is) with the group
    /// opacity in its alpha, and `border_w` the sampling flag. A backend
    /// binds the texture in place of the atlas for the run and draws it
    /// as an `Image`; one that predates the kind draws nothing.
    Texture,
    /// Blur what is already drawn beneath `rect` — CSS's
    /// `backdrop-filter: blur()`, a node's `backdrop_blur` (backlog
    /// F129). `blur` is the radius in physical px; `radius`, `clip` and
    /// the clip's radii shape the region as they shape a solid; `color`
    /// carries the group opacity in its alpha (`rgb` zero), how much of
    /// the blurred picture replaces the sharp one. The core emits it just
    /// before the node's own background, so what the node paints lies on
    /// top of the blur. It paints nothing of its own: a backend reads back
    /// the pixels drawn so far under the rect (plus a margin of `blur` so
    /// the edge pulls in what lies outside it), blurs them, and writes
    /// them back inside the shape. A backend that cannot read its target —
    /// the CPU raster, anything predating the kind — draws nothing, which
    /// leaves the node over an unblurred backdrop.
    Backdrop,
    /// Where a faded subtree starts being drawn as one picture (backlog
    /// V11, [ADR 0056](../../docs/adr/0056-a-faded-subtree-is-drawn-as-one-picture.md)):
    /// the quads from here to the matching [`QuadKind::GroupEnd`] are
    /// drawn into a picture of their own, with no fade of the group's, and
    /// the picture is drawn at the end marker faded once, so a label on
    /// its own fill and two overlapping pieces fade as one. `uv[0]` is the
    /// end marker's index; `rect`, `color.a` and `clip` are the end's.
    /// Draws nothing itself. Only a core whose renderer asked for groups
    /// (`Core::set_opacity_groups`) emits it; one that did not fades every
    /// quad of a faded subtree on its own, as kui always has.
    GroupBegin,
    /// Where a group ends, and its picture is drawn: `rect` the group's
    /// bounds in physical px (whole pixels, inside the viewport), `color.a`
    /// its opacity — relative to the group around it, when it is inside
    /// one — and `uv[0]` the begin marker's index. `clip` is the entry
    /// that clips nothing: what the group drew was clipped as it was drawn.
    GroupEnd,
    /// An instanced drawing. The marker covers the canvas and `uv[0]`
    /// indexes [`DisplayList::sprite_draws`]. With `uv[3]` set, `uv[1..3]`
    /// holds the logical canvas origin as `f32` bits for exact fractional scaling.
    /// Requires a sprite-aware backend.
    Sprites,
}

impl QuadKind {
    /// Every kind, in discriminant order — what the C header's
    /// `KUI_QUAD_*` mirror. The conformance report's `kinds` line counts
    /// the first ten: its driver asks for no groups.
    pub const ALL: [QuadKind; 13] = [
        QuadKind::Solid,
        QuadKind::GlyphMask,
        QuadKind::GlyphColor,
        QuadKind::Image,
        QuadKind::GlyphSubpixel,
        QuadKind::Shadow,
        QuadKind::Segment,
        QuadKind::Fragment,
        QuadKind::Texture,
        QuadKind::Backdrop,
        QuadKind::GroupBegin,
        QuadKind::GroupEnd,
        QuadKind::Sprites,
    ];
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Quad {
    /// Physical pixels.
    pub rect: Rect,
    pub color: Color,
    pub border_color: Color,
    /// Corner radii in physical pixels, clockwise from the top-left:
    /// `[tl, tr, br, bl]`.
    pub radius: [f32; 4],
    pub border_w: f32,
    /// `QuadKind::Shadow` only: the blur radius in physical pixels, which
    /// is also how far `rect` is inflated past the shape being blurred.
    /// Zero elsewhere.
    pub blur: f32,
    pub kind: QuadKind,
    /// Which entry of [`DisplayList::clips`] clips this quad: pixels
    /// outside that rect — and outside its rounded corners, when it has
    /// any — are discarded.
    ///
    /// A four-byte index shares the 92-byte clip and transform across
    /// every quad under one card. A frame that clips nothing can share
    /// one entry across all its quads, keeping the fade pass, upload and
    /// retained frames small. The same reasoning
    /// put a fragment's parameters in [`DisplayList::fragments`].
    pub clip: ClipId,
    /// Atlas texels: x, y, w, h. For [`QuadKind::Segment`] the two
    /// endpoints instead, as `f32` bits (see [`Quad::segment_ends`]).
    pub uv: [u32; 4],
}

/// An index into [`DisplayList::clips`]. Every quad has one; there is no
/// "no clip" value, because a frame that clips nothing still names an
/// entry — [`Clip::NONE`] scaled — and a backend that reads it needs no
/// special case.
pub type ClipId = u32;

/// The entry every frame's clip table starts with: [`Clip::NONE`] in
/// physical pixels. Emission seeds it before any quad is made, so a quad
/// that is clipped by nothing — most quads of most frames — names this
/// without interning anything.
pub const NO_CLIP_ID: ClipId = 0;

impl Quad {
    /// A [`QuadKind::Segment`]'s endpoints, `[x0, y0, x1, y1]` in physical
    /// px, decoded from the bits `uv` carries. Meaningless for any other
    /// kind.
    pub fn segment_ends(&self) -> [f32; 4] {
        self.uv.map(f32::from_bits)
    }

    /// The `uv` a [`QuadKind::Segment`] carries for these endpoints.
    pub fn segment_uv(ends: [f32; 4]) -> [u32; 4] {
        ends.map(f32::to_bits)
    }

    /// A [`QuadKind::Shadow`]'s knock-out: the node's own rect (physical
    /// px, where its background is drawn) and corner radii (tl, tr, br,
    /// bl), which the shadow is not drawn under. `None` for any other
    /// kind's quad.
    ///
    /// Carried in the fields a shadow has no other use for, as they are
    /// and with no packing — the emitter pays it for every shadowed node:
    /// `uv` is the rect's insets from this quad's `rect` as `f32` bits
    /// (left, top, right, bottom, the way a segment carries its ends), and
    /// the radii are `border_color`'s r, g and b and `border_w`.
    /// `border_color.a` stays zero, so a group opacity's fade, which scales
    /// only alphas, leaves them alone.
    pub fn shadow_knockout(&self) -> Option<(Rect, [f32; 4])> {
        if self.kind != QuadKind::Shadow {
            return None;
        }
        let [l, t, r, b] = self.uv.map(f32::from_bits);
        let rect = Rect::new(
            self.rect.x + l,
            self.rect.y + t,
            self.rect.w - l - r,
            self.rect.h - t - b,
        );
        let c = self.border_color;
        Some((rect, [c.r, c.g, c.b, self.border_w]))
    }

    /// The `uv` a shadow drawn as `shadow` carries to knock `node` (its
    /// rect, physical px) out of it: the insets, as `f32` bits. The radii
    /// ride in `border_color` and `border_w` ([`Quad::shadow_knockout`]).
    pub fn shadow_knockout_uv(shadow: Rect, node: Rect) -> [u32; 4] {
        [
            node.x - shadow.x,
            node.y - shadow.y,
            (shadow.x + shadow.w) - (node.x + node.w),
            (shadow.y + shadow.h) - (node.y + node.h),
        ]
        .map(f32::to_bits)
    }
}

/// A clip that clips nothing.
pub const NO_CLIP: Rect = Rect {
    x: -1e9,
    y: -1e9,
    w: 2e9,
    h: 2e9,
};

/// Radii that round nothing.
pub const SQUARE: [f32; 4] = [0.0; 4];

/// The clip a node inherits: a rect, and the radii to round its corners by.
///
/// A node that clips (`clip`, `scroll_x`, `scroll_y`) and has a `radius`
/// rounds what it clips — the way CSS rounds `overflow: hidden` under a
/// `border-radius` — so the children of a rounded card stay inside its
/// corners instead of poking out of them. Nothing declares this: the radii
/// are the clipping node's own.
///
/// One rounded rect cannot name the intersection of two, so nesting is
/// approximated by [`Clip::intersect`], which says what it gives up.
///
/// An entry is the *space* a quad is painted in, not only what cuts it
/// (ADR 0043): `transform` is the similarity every quad naming it is drawn
/// through — the identity on every entry of a frame with no `rotate` or
/// `scale` — and `inner` is a second clip in the quad's own space, before
/// the transform, from clipping nodes inside a turned subtree. `rect` and
/// `radius` stay the clip in framebuffer space, from clipping nodes
/// outside any turn. A backend that reads only `rect` and `radius` draws
/// a turned subtree upright and cut by its outer clip, which is what every
/// backend did before.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    pub rect: Rect,
    /// Clockwise from the top-left: `[tl, tr, br, bl]`. All zero = a plain
    /// rect clip.
    pub radius: [f32; 4],
    /// The turn, scale, stretch and move every quad naming this entry is
    /// drawn through: `pixel = R(angle) · scale · U · p + (tx, ty)` for `p`
    /// a point of the quad's own rect, `U` the stretch `[[sx, shear], [0,
    /// sy]]`. The identity when nothing turns.
    pub transform: Transform,
    /// The clip in the quad's own space, before `transform`: what a
    /// clipping node inside a turned subtree cuts. [`NO_CLIP`] when
    /// nothing inside the turn clips, and on every entry of a frame with
    /// no turn.
    pub inner: Rect,
    /// `inner`'s corner radii, as `radius` is `rect`'s.
    pub inner_radius: [f32; 4],
}

impl Clip {
    /// A clip that clips nothing.
    pub const NONE: Clip = Clip {
        rect: NO_CLIP,
        radius: SQUARE,
        transform: Transform::IDENTITY,
        inner: NO_CLIP,
        inner_radius: SQUARE,
    };

    /// A plain rect clip.
    pub fn rect(rect: Rect) -> Self {
        Self { rect, ..Self::NONE }
    }

    /// Logical to physical pixels.
    pub fn scaled(&self, s: f32) -> Clip {
        Clip {
            rect: self.rect.scaled(s),
            radius: self.radius.map(|r| r * s),
            transform: self.transform.scaled(s),
            inner: self.inner.scaled(s),
            inner_radius: self.inner_radius.map(|r| r * s),
        }
    }

    /// Whether every quad naming this entry is drawn through a turn or a
    /// scale.
    #[inline]
    pub fn turned(&self) -> bool {
        !self.transform.is_identity()
    }

    /// This space, entered by a node that turns by `own` (about its
    /// pivot, in this space's own coordinates): the transform composes,
    /// the outer clip is untouched, and the inner clip is pulled back
    /// into the new space as its bounding box there, its corners square
    /// (ADR 0043, decision 4: a clip between two nested turns is
    /// approximated).
    pub fn turned_by(&self, own: Transform) -> Clip {
        let inner = if self.inner == NO_CLIP {
            NO_CLIP
        } else {
            own.unbounds(self.inner)
        };
        Clip {
            rect: self.rect,
            radius: self.radius,
            transform: own.then(&self.transform),
            inner,
            inner_radius: SQUARE,
        }
    }

    /// The rect, in the quad's own space, outside which nothing it draws
    /// can show: `rect` itself when nothing turns, else the inner clip
    /// narrowed by the outer one pulled back through the transform. What
    /// a glyph cull and a visibility test read, since both compare
    /// positions in the quad's space.
    #[inline]
    pub fn visible(&self) -> Rect {
        if !self.turned() {
            return self.rect;
        }
        let outer = if self.rect == NO_CLIP {
            NO_CLIP
        } else {
            self.transform.unbounds(self.rect)
        };
        self.inner.intersect(&outer)
    }

    /// Visible bounds in the quad's own space, limited to the framebuffer.
    /// Intersect before inverting the transform so an empty line cannot
    /// rotate into a nonempty bounding box.
    pub fn visible_in(&self, viewport: Size) -> Rect {
        let rect = self
            .rect
            .intersect(&Rect::new(0., 0., viewport.w, viewport.h));
        if rect.w <= 0. || rect.h <= 0. {
            return Rect::new(0., 0., 0., 0.);
        }
        Self { rect, ..*self }.visible()
    }

    /// Where `rect`, a box in the quad's own space, shows on screen:
    /// itself cut to the clip when nothing turns, else the bounding box
    /// of its turned shape, cut to the outer clip. What the access tree
    /// reports (ADR 0043, decision 7).
    pub fn shown(&self, rect: Rect) -> Rect {
        if !self.turned() {
            return rect.intersect(&self.rect);
        }
        self.transform
            .bounds(rect.intersect(&self.inner))
            .intersect(&self.rect)
    }

    /// This clip narrowed by a clipping node's box and that node's radii.
    ///
    /// The rect is the plain intersection, as it has always been. The radii
    /// are decided per corner: a corner takes whichever of the two shapes
    /// rounds it *more* (the intersection of two rounded corners is the
    /// tighter one), and only while that corner of the result is still the
    /// same point as that corner of the shape it came from — a corner an
    /// ancestor's straight edge has already cut away is square, which is
    /// what that ancestor made it.
    ///
    /// The one case it approximates: an ancestor edge that cuts *partway*
    /// into a rounded corner moves that corner, so its radius drops to zero
    /// and a sliver at the very corner goes unclipped. A second clipper
    /// offset from the first, both rounded, is the shape that does it.
    ///
    /// Under a turn the box is in the quad's own space, so it narrows the
    /// inner clip and leaves the framebuffer one alone (ADR 0043).
    pub fn intersect(&self, box_rect: Rect, box_radius: [f32; 4]) -> Clip {
        if self.turned() {
            let (inner, inner_radius) = narrow(self.inner, self.inner_radius, box_rect, box_radius);
            return Clip {
                inner,
                inner_radius,
                ..*self
            };
        }
        let (rect, radius) = narrow(self.rect, self.radius, box_rect, box_radius);
        Clip {
            rect,
            radius,
            ..*self
        }
    }
}

/// One rounded rect narrowed by another: the plain intersection, and per
/// corner whichever of the two rounds it more while that corner is still
/// its own (see [`Clip::intersect`]).
fn narrow(rect: Rect, radius: [f32; 4], box_rect: Rect, box_radius: [f32; 4]) -> (Rect, [f32; 4]) {
    let out = rect.intersect(&box_rect);
    if radius == SQUARE && box_radius == SQUARE {
        return (out, SQUARE);
    }
    let mut r = SQUARE;
    for (i, c) in r.iter_mut().enumerate() {
        let mine = surviving(out, rect, radius[i], i);
        let theirs = surviving(out, box_rect, box_radius[i], i);
        *c = mine.max(theirs);
    }
    (out, r)
}

/// `radius`, if corner `i` of `rect` is still corner `i` of `src`; else 0.
/// Corners run clockwise from the top-left, like the radii.
fn surviving(rect: Rect, src: Rect, radius: f32, i: usize) -> f32 {
    if radius <= 0.0 {
        return 0.0;
    }
    let (dx, dy) = match i {
        0 => (rect.x - src.x, rect.y - src.y),
        1 => (rect.x + rect.w - src.x - src.w, rect.y - src.y),
        2 => (
            rect.x + rect.w - src.x - src.w,
            rect.y + rect.h - src.y - src.h,
        ),
        _ => (rect.x - src.x, rect.y + rect.h - src.y - src.h),
    };
    // The common case is exact — the intersection kept the whole box; the
    // epsilon is for the sub-pixel drift a laid-out rect can carry.
    if dx.abs() < 0.01 && dy.abs() < 0.01 {
        radius
    } else {
        0.0
    }
}

/// What a [`QuadKind::Fragment`] quad points at: which registered WGSL
/// paints it, and the sixteen numbers that frame passes it.
///
/// It rides beside the quads rather than on them because `Quad` is copied
/// twice per node on a 10,000-node frame and 68 more bytes on it would be
/// paid by every quad of every frame, for a kind almost none of them are
/// (the same reasoning puts a segment's endpoints in
/// `uv`). A frame that draws no fragment leaves the vector empty.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FragmentDraw {
    pub id: crate::resources::FragmentId,
    /// Positional, app-defined; the view's `params` zero-padded to
    /// sixteen. The shader reads them as four `vec4<f32>`.
    pub params: [f32; 16],
    /// The image the function samples through `kui_sample`, resolved to
    /// where its texels are this frame.
    pub image: FragmentImage,
}

/// Where a fragment's `image` row lands for one frame: nowhere, in the
/// glyph atlas the fragment pipeline already has bound, or in a texture
/// of the image's own that the backend binds in the atlas's place for
/// that one quad — the same swap a [`QuadKind::Texture`] quad asks for.
/// The core decides between the last two on the image's backing, so a
/// backend meets the same two cases it already draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FragmentImage {
    /// No `image` row: `kui_sample` returns transparent black.
    #[default]
    None,
    /// The image sits in the atlas at this texel rect, `[x, y, w, h]`.
    Atlas([u32; 4]),
    /// The image has a texture of its own: `index` names the entry of
    /// [`DisplayList::textures`] (and `texture_pixels`) that carries it,
    /// `uv` is the texel rect in that texture — the whole image.
    Texture { index: u32, uv: [u32; 4] },
}

impl FragmentImage {
    /// The texel rect the shader reads as `FragmentIn::image`; zero with
    /// no image.
    pub fn uv(self) -> [u32; 4] {
        match self {
            FragmentImage::None => [0; 4],
            FragmentImage::Atlas(uv) | FragmentImage::Texture { uv, .. } => uv,
        }
    }
}

/// What a [`QuadKind::Texture`] quad points at: which registered image,
/// and the texel rect of it to show (the whole image, or the crop a
/// `fit="cover"` made). Beside the quads for the reason [`FragmentDraw`]
/// is: a handle and a rect on every quad would be paid by the 20,000 that
/// are not one. A frame that draws no texture-backed image leaves the
/// vector empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureDraw {
    pub id: crate::resources::ImageId,
    /// `[x, y, w, h]` in the texture's own texels.
    pub uv: [u32; 4],
}

/// A texture-backed image's pixels as a frame hands them to a backend;
/// see [`DisplayList::texture_pixels`].
#[derive(Clone, Debug)]
pub struct TexturePixels {
    pub width: u32,
    pub height: u32,
    /// Moves with every `update_image`; a backend that uploaded this
    /// revision has nothing to do.
    pub rev: u32,
    pub rgba: std::sync::Arc<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct SpriteDraw {
    pub draw: crate::canvas::BufferDraw,
    pub image: FragmentImage,
}

#[derive(Default)]
pub struct DisplayList {
    pub sprite_draws: Vec<SpriteDraw>,
    pub quads: Vec<Quad>,
    /// The clips the quads name, in physical pixels. One entry per
    /// *distinct* clip a frame reaches — a handful, even on a frame of
    /// ten thousand quads, because a clip is inherited and only a clipping
    /// node makes a new one. Empty only on a frame that drew nothing.
    pub clips: Vec<Clip>,
    /// One entry per [`QuadKind::Fragment`] quad, indexed by its `uv[0]`.
    /// Empty on a frame that draws none.
    pub fragments: Vec<FragmentDraw>,
    /// The WGSL behind each entry of [`Self::fragments`], at the same
    /// index: what a backend compiles the first time it meets a handle.
    /// It rides here rather than on `FragmentDraw` so that struct stays
    /// `Copy` and digestible; an `Arc` clone per fragment quad is a
    /// refcount bump, and a frame with no fragment has neither vector.
    pub fragment_sources: Vec<std::sync::Arc<str>>,
    /// One entry per [`QuadKind::Texture`] quad, indexed by its `uv[0]`.
    /// Empty on a frame that draws none.
    pub textures: Vec<TextureDraw>,
    /// The pixels behind each entry of [`Self::textures`], at the same
    /// index: what a backend uploads the first time it meets a handle, and
    /// again whenever `rev` has moved. Shared with the resource entry, so
    /// this is a refcount per texture quad and no copy — the reason
    /// `fragment_sources` rides here the same way.
    pub texture_pixels: Vec<TexturePixels>,
    /// Image handles removed since the last frame. Drop any cached
    /// texture, including an atlas fallback. Cleared with the
    /// quads, so a host that renders one list a frame sees each once —
    /// and a removal is carried by one window's list, whichever drew
    /// next after it, since the device the cache lives on is shared by
    /// every window of the session.
    pub dropped_textures: Vec<crate::resources::ImageId>,
    /// Fragment handles removed since the last frame: what a backend
    /// drops the pipelines it built for. Carried the same way.
    pub dropped_fragments: Vec<crate::resources::FragmentId>,
    /// Physical pixels.
    pub viewport: Size,
    pub scale: f32,
    /// The frame clock in seconds — the same one transitions read, as the
    /// driver last set it. A backend hands it to a fragment as
    /// `FragmentIn::time`; nothing else reads it. Zero when the driver
    /// never set a clock, which is what a headless frame looks like.
    pub time: f32,
}

impl DisplayList {
    pub fn clear(&mut self) {
        self.quads.clear();
        self.clips.clear();
        self.fragments.clear();
        self.sprite_draws.clear();
        self.fragment_sources.clear();
        self.textures.clear();
        self.texture_pixels.clear();
        self.dropped_textures.clear();
        self.dropped_fragments.clear();
    }

    /// The clip a quad names. Out of range — which a well-formed frame
    /// never is — reads as clipping nothing, so a malformed list draws
    /// rather than panics.
    pub fn clip_of(&self, q: &Quad) -> Clip {
        self.clips
            .get(q.clip as usize)
            .copied()
            .unwrap_or(Clip::NONE)
    }

    /// Whether the renderer can skip this quad at the final projection
    /// size. Only untransformed solids are safe to reject by their rect.
    /// Other kinds may bleed beyond it or delimit a pass.
    #[inline]
    pub fn outside_viewport(&self, q: &Quad) -> bool {
        let r = q.rect;
        q.kind == QuadKind::Solid
            && r.w >= 0.
            && r.h >= 0.
            && (r.x >= self.viewport.w.max(1.)
                || r.y >= self.viewport.h.max(1.)
                || r.x + r.w <= 0.
                || r.y + r.h <= 0.)
            && !self.clip_of(q).turned()
    }

    /// Interns a clip and returns its index. See [`intern_clip`].
    pub fn intern_clip(&mut self, clip: Clip) -> ClipId {
        intern_clip(&mut self.clips, clip)
    }

    /// Where the frame drew, in physical px: the union of every quad's
    /// footprint — its rect (a shadow's already holds its blur, a
    /// segment's its width and caps) through its clip's turn, cut by its
    /// clip — rounded out to whole pixels and cut to the viewport. `None`
    /// on a frame that drew nothing. What a host that composites the UI
    /// over something of its own scissors its clear, its draw and its
    /// composite to (backlog F235): a full-window layer that draws two
    /// tags pays for two tags.
    pub fn bounds(&self) -> Option<Rect> {
        let view = Rect::new(0.0, 0.0, self.viewport.w, self.viewport.h);
        let mut out: Option<Rect> = None;
        for q in &self.quads {
            // A begin marker draws nothing; its group's quads are counted
            // as themselves, and its end's rect is their picture.
            if q.kind == QuadKind::GroupBegin {
                continue;
            }
            let clip = self.clip_of(q);
            let r = if clip.turned() {
                clip.transform.bounds(q.rect.intersect(&clip.inner))
            } else {
                q.rect
            };
            let r = r.intersect(&clip.rect).intersect(&view);
            if r.w <= 0.0 || r.h <= 0.0 {
                continue;
            }
            out = Some(out.map_or(r, |o| o.union(&r)));
        }
        out.map(|r| {
            let (x0, y0) = (r.x.floor(), r.y.floor());
            let (x1, y1) = ((r.x + r.w).ceil(), (r.y + r.h).ceil());
            Rect::new(x0, y0, x1 - x0, y1 - y0).intersect(&view)
        })
    }
}

/// Interns a clip into a frame's table and returns the index a quad names.
///
/// Only the last entry is compared, so this is a constant-time append with
/// a run-length check and not a real intern: a clip that comes back after
/// another one gets a second entry. That is deliberate. Emission runs in
/// paint order, so equal clips arrive in runs, and the alternative — a scan
/// of the whole table — is quadratic on the one frame shape that makes many
/// clips (a screen of width-clamped labels, which narrows the clip once per
/// label). A duplicate costs 92 bytes on a list that is orders of
/// magnitude shorter than the quads; a quadratic scan costs the frame.
///
/// Callers avoid most of the calls entirely: a node whose clip is its
/// parent's reuses the index the parent interned without comparing anything
/// (`Core::emit_frame`).
pub fn intern_clip(clips: &mut Vec<Clip>, clip: Clip) -> ClipId {
    if let Some(last) = clips.last()
        && *last == clip
    {
        return clips.len() as ClipId - 1;
    }
    clips.push(clip);
    clips.len() as ClipId - 1
}
