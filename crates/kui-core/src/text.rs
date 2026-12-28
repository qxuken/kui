//! Core-owned text stack. Shaping and line layout run through cosmic-text and
//! are cached across frames keyed by (content, style, scale) — the layout pass
//! measures through this cache, so shaping survives resizes and static text
//! costs a hash lookup per frame. Rasterization feeds the shared glyph atlas;
//! renderers only ever see positioned atlas quads.

use crate::cosmic_text;

use cosmic_text::{
    Attrs, Buffer, CacheKeyFlags, Ellipsize, EllipsizeHeightLimit, FontSystem, Metrics, Shaping,
    Style as FontStyle, SwashContent, Weight, Wrap,
};
use rustc_hash::FxHashMap;

use crate::atlas::GlyphAtlas;
use crate::color::Color;
use crate::display::{Clip, ClipId, Quad, QuadKind};
use crate::geom::{Rect, Size, Vec2};
use crate::initial::Initial;
use crate::key::Key;
use crate::resources::Resources;
use crate::retain::Kept;
use crate::spec::{FontFamily, TextStyle, TextWrap, UnderlineStyle};
use crate::tree::TextId;
use crate::value::Value;

/// The glyph rasterizer: swash's scaler, as cosmic-text's `SwashCache`
/// drives it, for plain alpha masks, LCD subpixel masks and color bitmaps
/// alike — our own so the subpixel format is ours to pick, and so a
/// variable face is drawn at the `wght` coordinate its axis gives a CSS
/// weight and a glyph marked for synthetic bold is drawn bold, neither of
/// which cosmic-text's cache does.
pub(crate) struct Raster {
    /// Scratch for the next decorated or multicolour run.
    places: Places,
    ctx: swash::scale::ScaleContext,
    /// Each face's `wght` axis, read once: `None` for a face without one.
    axes: FxHashMap<cosmic_text::fontdb::ID, Option<crate::weights::WghtAxis>>,
    /// Rasterize outline glyphs as per-channel subpixel coverage. Set by
    /// the driver from what its renderer can blend; see
    /// `Core::set_subpixel_text`.
    pub(crate) subpixel: bool,
    /// Run the face's hinting program: [`hints_at`] the window's scale.
    pub(crate) hint: bool,
}

/// Whether glyphs are hinted at `scale` on `platform` — the core's, so a
/// run pinned to another platform's look draws its glyphs as that one
/// does (backlog F220): never on macOS, and elsewhere only below 1.5×. Hinting snaps each glyph to the pixel grid by the face's own
/// program, glyph by glyph, and a face whose program does not treat every
/// glyph alike snaps one flat top up and the next down: in Helvetica
/// Neue `п` and `н`, `a` and `c`, landed a whole row apart in one word at
/// 2× (backlog RG166). At a low-resolution scale the snap is what keeps a
/// stem one pixel wide, and Windows' and Linux's own text is hinted; at
/// 2× there is no coarse grid to fit, and macOS draws nothing hinted at
/// any scale, so an app there is drawn as the system's text is.
pub(crate) fn hints_at(scale: f32, platform: crate::rules::Platform) -> bool {
    platform != crate::rules::Platform::MacOs && scale < 1.5
}

impl Raster {
    fn new(hint: bool) -> Self {
        Self {
            places: Places::default(),
            ctx: swash::scale::ScaleContext::new(),
            axes: FxHashMap::default(),
            subpixel: false,
            hint,
        }
    }

    /// cosmic-text's `swash_image` in `format`: with `Format::Subpixel`,
    /// three rasterizations shifted by a third of a pixel land in r, g and
    /// b. Color sources are tried first so emoji still come out as bitmaps.
    ///
    /// A variable face is drawn where its `wght` axis puts the glyph's
    /// weight ([`WghtAxis`](crate::weights::WghtAxis)) — cosmic-text takes
    /// the CSS number itself as the coordinate, which draws Berkeley Mono
    /// Variable's regular at its Bold — and a glyph marked
    /// [`SYNTHETIC_BOLD`](crate::weights::SYNTHETIC_BOLD) at the axis's
    /// bold, or, when the face has no heavier instance or no axis, with
    /// its outline emboldened.
    fn image(
        &mut self,
        fs: &mut FontSystem,
        key: cosmic_text::CacheKey,
        format: swash::zeno::Format,
    ) -> Option<cosmic_text::SwashImage> {
        use swash::scale::{Render, Source, StrikeWith};
        use swash::zeno::{Angle, Transform, Vector};
        let font = fs.get_font(key.font_id, key.font_weight)?;
        let swash_font = font.as_swash();
        let axis = self
            .axes
            .entry(key.font_id)
            .or_insert_with(|| {
                let weight = fs.db().face(key.font_id).map_or(400, |face| face.weight.0);
                crate::weights::WghtAxis::read(swash_font, weight)
            })
            .as_ref();
        let size = f32::from_bits(key.font_size_bits);
        let face_weight = f32::from(key.font_weight.0);
        let bold = key.flags.contains(crate::weights::SYNTHETIC_BOLD);
        let asked = if bold {
            f32::from(Weight::BOLD.0)
        } else {
            face_weight
        };
        let at = axis.map(|axis| axis.coordinate(asked));
        // Bold that the axis cannot draw heavier than the face's own
        // weight, or a face with no axis: the outline grown instead.
        let embolden = bold
            && match (axis, at) {
                (Some(axis), Some(at)) => at <= axis.coordinate(face_weight),
                _ => true,
            };
        // Hinting fits an outline to the pixel grid, which past
        // `LARGE_GLYPH` moves nothing by a visible fraction of the glyph,
        // and a face's hinting program runs in 26.6 fixed point: at a drop
        // cap's tens of thousands of px skrifa's interpreter overflows it,
        // a panic in a debug build and wrapped points in a release one
        // (backlog FZ8). Past it, the outline as drawn.
        let hint =
            self.hint && !key.flags.contains(CacheKeyFlags::DISABLE_HINTING) && size <= LARGE_GLYPH;
        let mut scaler = self.ctx.builder(swash_font).size(size).hint(hint);
        if let Some(at) = at {
            scaler = scaler.normalized_coords(
                swash_font
                    .variations()
                    .normalized_coords([(swash::Tag::from_be_bytes(*b"wght"), at)]),
            );
        }
        let mut scaler = scaler.build();
        // A glyph wider or taller than an atlas page is refused there
        // (`GlyphAtlas::get_or_insert`), but only once it is drawn, and a
        // size is a plain number every binding passes through: at 10^6 px
        // zeno sizes the mask as `w * h * 4` in a `u32`, which overflows,
        // and the image it would draw is terabytes (backlog FZ5). Past
        // the size at which any face's glyph still fits a page, its
        // outline's box is read first; a glyph with no outline (a bitmap
        // strike) goes by the size.
        if size > LARGE_GLYPH {
            let page = crate::atlas::MAX_ATLAS_SIZE as f32;
            let fits = match scaler.scale_outline(key.glyph_id) {
                Some(outline) => {
                    let b = outline.bounds();
                    b.width() <= page && b.height() <= page
                }
                None => size <= page,
            };
            if !fits {
                return None;
            }
        }
        let offset = if key.flags.contains(CacheKeyFlags::PIXEL_FONT) {
            Vector::new(key.x_bin.as_float().round(), key.y_bin.as_float().round())
        } else {
            Vector::new(key.x_bin.as_float(), key.y_bin.as_float())
        };
        Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(format)
        .offset(offset)
        .embolden(if embolden {
            crate::weights::embolden_strength(size)
        } else {
            0.0
        })
        .transform(
            key.flags
                .contains(CacheKeyFlags::FAKE_ITALIC)
                .then(|| Transform::skew(Angle::from_degrees(14.0), Angle::from_degrees(0.0))),
        )
        .render(&mut scaler, key.glyph_id)
    }
}

/// The size, in physical px, past which a glyph's outline is measured
/// before it is drawn (backlog FZ5): below it even a glyph three em wide
/// fits an atlas page. Past it, too, a glyph is drawn unhinted (FZ8).
const LARGE_GLYPH: f32 = 1024.0;

/// A laid glyph's whole-pixel place and cache key, or `None` for one laid
/// past where an `i32` reaches (backlog FZ15): a long line at a size far
/// past any screen. cosmic-text's `SubpixelBin` saturates the position to
/// `i32::MAX` and then adds one to it, which overflows; such a glyph is
/// past any surface, so it is not drawn.
pub(crate) fn physical(glyph: &cosmic_text::LayoutGlyph) -> Option<cosmic_text::PhysicalGlyph> {
    physical_at(glyph, 1.0)
}

fn physical_at(glyph: &cosmic_text::LayoutGlyph, scale: f32) -> Option<cosmic_text::PhysicalGlyph> {
    const REACH: f32 = i32::MAX as f32;
    let x = glyph.x + glyph.font_size * glyph.x_offset;
    let y = glyph.y - glyph.font_size * glyph.y_offset;
    (x.abs() * scale < REACH && y.abs() * scale < REACH).then(|| glyph.physical((0.0, 0.0), scale))
}

/// Rasterizes one glyph into the atlas (shared by static text and editors).
pub(crate) fn raster_glyph(
    key: cosmic_text::CacheKey,
    fs: &mut FontSystem,
    raster: &mut Raster,
    atlas: &mut crate::atlas::GlyphAtlas,
) -> Option<crate::atlas::GlyphSlot> {
    atlas.get_or_insert(key, || {
        let format = if raster.subpixel {
            swash::zeno::Format::Subpixel
        } else {
            swash::zeno::Format::Alpha
        };
        let image = raster.image(fs, key, format)?;
        if image.placement.width == 0 || image.placement.height == 0 {
            return None;
        }
        let (data, is_color, subpixel) = match image.content {
            SwashContent::Mask => (crate::atlas::white_mask(&image.data), false, false),
            SwashContent::Color => (image.data.to_vec(), true, false),
            SwashContent::SubpixelMask => {
                // rgb carry the per-channel coverages; alpha (which zeno
                // leaves untouched) becomes the union, the value a backend
                // without per-channel blending falls back to.
                let mut rgba = image.data.to_vec();
                for px in rgba.as_chunks_mut::<4>().0 {
                    px[3] = px[0].max(px[1]).max(px[2]);
                }
                (rgba, false, true)
            }
        };
        Some(crate::atlas::RasterGlyph {
            w: image.placement.width,
            h: image.placement.height,
            left: image.placement.left,
            top: image.placement.top,
            color: is_color,
            subpixel,
            data,
        })
    })
}

/// The quad kind a rasterized glyph draws as.
pub(crate) fn glyph_kind(slot: &crate::atlas::GlyphSlot) -> QuadKind {
    if slot.color_glyph {
        QuadKind::GlyphColor
    } else if slot.subpixel {
        QuadKind::GlyphSubpixel
    } else {
        QuadKind::GlyphMask
    }
}

/// The default byte budget for the shaped-text cache. Sized
/// so a screenful of code never meets it — two panes of 55 highlighted
/// lines are ~900 short entries, a few megabytes — and a pane streaming
/// new text meets it within seconds, which is when the clock alone let the
/// cache reach gigabytes. `Core::set_text_cache_budget` changes it.
pub const DEFAULT_TEXT_CACHE_BYTES: usize = 64 << 20;

/// What one cache entry costs, estimated: a fixed floor (the `Buffer`, its
/// line, the attrs list, the entry itself) plus a per-glyph rate that
/// covers cosmic-text's `ShapeGlyph` and `LayoutGlyph`, our
/// `GlyphTemplate`, and the entry's share of the shape-run cache.
/// The original rate included growth slack in the layout and template
/// vectors. Keep that headroom for wrapping and rich text. With those
/// vectors sized from glyph counts, the random ASCII stream in
/// `tests/text_budget.rs` held about 6.9, 18 and 76 KB per 10-, 40- and
/// 200-column line on arm64 macOS, roughly 75% of the charge.
const ENTRY_BASE_BYTES: usize = 4096;
const ENTRY_GLYPH_BYTES: usize = 480;
// A fixed layout gives back its ShapeLine. At 200 columns the stream
// holds about 54 KB live per line, versus 75 KB for the reflowable case.
const FIXED_GLYPH_BYTES: usize = 336;

/// A non-wrapping text at least this long is shaped in chunks: a minified
/// bundle, a log line with a blob in it, a base64 field.
/// Shorter text takes the path it always took, so nothing below the line
/// moves. Bytes, not characters, for the same reason a step line carries
/// integers: every binding can count them.
pub const LONG_LINE_BYTES: usize = 4096;
/// How long a chunk is, at most: cut at the last whitespace in the second
/// half of the window, else at a grapheme boundary. cosmic-text shapes
/// per whitespace-delimited word and its shape-run cache keys on words, so
/// a cut at whitespace loses nothing the whole line kept.
const CHUNK_BYTES: usize = 1024;
/// Mixed into a long line's key so it never collides with the entry a
/// short text of the same content would get.
const LONG_SALT: u64 = 0x5f5f_6c6f_6e67_5f5f;
/// Mixed into the key of a long line's copies, one for each further node
/// of a frame drawing the same line ([`TextSystem::claim_long`]).
const COPY_SALT: u64 = 0x5f5f_636f_7079_5f5f;

/// When the cache is over budget it is evicted down to this fraction of it,
/// not to the line, so a stream that adds a little every frame walks the
/// cache once per quarter-budget of new text rather than every frame.
const EVICT_TO_NUMERATOR: usize = 3;
const EVICT_TO_DENOMINATOR: usize = 4;

/// The last four distinct fixed layouts queried for a caret, newest
/// first. Store only keys. The normal text budget owns every buffer.
#[derive(Default)]
struct CaretRows {
    recent: [Option<u64>; 4],
    recycled: std::collections::VecDeque<u64>,
}

impl CaretRows {
    fn visit(&mut self, key: u64) {
        if self.recent[0] == Some(key) {
            return;
        }
        let end = self
            .recent
            .iter()
            .position(|k| *k == Some(key))
            .unwrap_or(self.recent.len() - 1);
        self.recent[..=end].rotate_right(1);
        self.recent[0] = Some(key);
    }

    fn recycle_oldest(&mut self, key: u64) {
        // Remember just enough history to distinguish continued typing
        // from revisiting dropped edits. Give revisits fresh storage so
        // walking backward doesn't consume the layouts needed for redo.
        const HISTORY: usize = 32;
        if self.recycled.capacity() == 0 {
            self.recycled.reserve_exact(HISTORY);
        } else if self.recycled.len() == HISTORY {
            self.recycled.pop_front();
        }
        self.recycled.push_back(key);
        self.recent[self.recent.len() - 1] = None;
    }
}

/// Successive values in one display slot suggest a changing label. Keep
/// a short history of layouts, then recycle their storage. The slot is
/// only a hint for eviction. Lookups still use the complete text key.
#[derive(Default)]
struct LabelMisses {
    last: u64,
    // Keep the current frame and the preceding one, which the host can
    // still query. Repeated values graduate to the ordinary cache.
    keys: [u64; 2],
    count: usize,
}

/// A row moving through a virtual list is a hit in a different slot every
/// frame. Once off screen it needs a shorter history than a stationary
/// label. This is an eviction hint only, never a key for a layout lookup.
#[derive(Clone, Copy, PartialEq)]
enum LabelUse {
    Ordinary,
    Slot(u32),
    Shifted(u32),
    Moving,
}

impl LabelMisses {
    fn push(&mut self, frame: u64, key: u64) -> Option<(u64, u64)> {
        let replaced_at = self.last;
        if frame <= replaced_at {
            self.count = 0;
        }
        self.last = frame;
        let oldest = self.keys[0];
        self.keys.rotate_left(1);
        self.keys[self.keys.len() - 1] = key;
        self.count = (self.count + 1).min(self.keys.len() + 1);
        (self.count > self.keys.len()).then_some((oldest, replaced_at))
    }
}

/// A recycled label can also retain unchanged shaped words. Layout validity, access data,
/// frame claims and atlas stamps are initialized afresh in `CachedText::new`.
struct RunStorage {
    buffer: Buffer,
    glyphs: Vec<GlyphTemplate>,
    deco: Vec<DecoTemplate>,
    span_deco: Vec<SpanDeco>,
}

pub(crate) struct CachedText {
    access: std::sync::OnceLock<u64>,
    buffer: Buffer,
    /// The text itself (spans concatenated, for rich text): what the
    /// access tree names a control by.
    content: String,
    /// Wrap width (physical px) the buffer is currently laid out at.
    wrap: Option<f32>,
    /// Unwrapped measurement, physical px.
    intrinsic: Size,
    /// Lines past this many are dropped (0 = unlimited): the buffer-wide
    /// budget; cosmic-text's ellipsize limit is per paragraph.
    max_lines: usize,
    /// The content may run past the node's width (no-wrap, ellipsis):
    /// report the box width and clip glyphs to it.
    clamp_w: bool,
    /// The box can clip this layout at any width without moving glyphs.
    fixed_layout: bool,
    last_used: u64,
    label_use: LabelUse,
    /// What this entry costs the budget (see `ENTRY_BASE_BYTES`).
    bytes: usize,
    /// Positioned glyph quads relative to the text origin, so steady-state
    /// emission is a memcpy-style walk instead of per-glyph atlas lookups.
    glyphs: Vec<GlyphTemplate>,
    /// The decoration rects that go with them: a span's
    /// background under its glyphs, its underline and strikethrough over
    /// them, one rect per run of the span per line, so they wrap with it.
    deco: Vec<DecoTemplate>,
    /// What each span asked for, by the index its glyphs carry as
    /// metadata; one entry for plain text.
    span_deco: Vec<SpanDeco>,
    /// (wrap, atlas stamp, raster factor) the template cache was built for.
    glyphs_built_for: Option<(Option<u32>, u64, u32)>,
    /// The frame a node last wrapped this run for, and the wrap it asked:
    /// a second node of that frame asking another width wraps a copy of
    /// its own ([`TextSystem::own_wrap`]), since the queries read the
    /// buffer as it was left.
    claimed: u64,
    claimed_wrap: Option<f32>,
    /// A break may fall between any two glyphs (`TextWrap::Glyph`), not
    /// only where a line may break: what the min-content reads.
    breaks_anywhere: bool,
    /// The widest stretch no break falls inside, physical px — CSS's
    /// min-content — measured the first time a shrink asks and kept for
    /// the entry's life, since no width changes it.
    min_content: Option<f32>,
    /// The first letter as an initial, while the text has one
    /// (`TextStyle::initial_letter`, backlog F164): the buffer's first
    /// line, and where it and every other line's runs are drawn. Boxed:
    /// it holds a paragraph line, and few texts have one.
    initial: Option<Box<Initial>>,
}

#[derive(Clone, Copy)]
struct GlyphTemplate {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    uv: [u32; 4],
    kind: QuadKind,
    /// Per-span color override (rich text); falls back to the node color.
    /// A glyph whose ink lies over the places of spans painted apart is
    /// several templates, a slice of its columns each
    /// ([`Places::push_painted`]).
    color: Option<Color>,
    /// The byte the glyph starts at in the entry's content: what puts it
    /// on a row when a wrapped long line's chunk is drawn. Every slice of
    /// a glyph carries the glyph's, so they go to its row together.
    byte: u32,
    /// Where the glyph's line starts showing: the line box's top, or the
    /// highest ink on the line where that rises above it. Every glyph of
    /// a line has the line's, so emission stops at the first line below
    /// the clip rather than at the first glyph whose ink is — a `.`
    /// starts lower than the `0` after it (backlog RG164).
    line_y: f32,
}

/// One decoration rect relative to the text origin, physical px.
struct DecoTemplate {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    /// The rect's colour; `None` is the text's own (an underline in the
    /// text colour), which a background never is.
    color: Option<Color>,
    /// Painted before the glyphs (a background) rather than after (a line).
    under: bool,
    /// The shape, for an underline: the rect is where a solid line goes,
    /// and a wave or dots are built around it at emission.
    style: UnderlineStyle,
    /// A background's radius, logical px; above zero the frame joins it
    /// with the ones it meets ([`JoinBg`]).
    radius: f32,
}

/// A rounded span background emitted this frame: the quad
/// it is, square for now, which the frame's last pass turns into its part
/// of one shape once every text has been painted and each can be told the
/// ones it meets (`crate::join`). The radius is logical px. `outer` is the
/// clip the text was given, and `own` its own box's physical x-range when
/// it clips to it, as a no-wrap text does: a piece is no wider than that
/// box shows, but a fillet past the end of a short line lies outside the
/// box, beside it, and is clipped only as the text's parent is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct JoinBg {
    pub quad: u32,
    pub radius: f32,
    pub outer: ClipId,
    pub own: Option<(f32, f32)>,
}

/// What one span (or a plain text's whole content) asked for past its
/// shaping: where it starts, its colour, and its decorations.
#[derive(Clone, Copy, Default)]
struct SpanDeco {
    /// The byte it starts at in the entry's content.
    start: u32,
    /// Its colour as its glyphs carry it ([`shaped_color`]); `None` is
    /// the text's own.
    color: Option<Color>,
    underline: bool,
    underline_color: Option<Color>,
    underline_style: UnderlineStyle,
    strikethrough: bool,
    bg: Option<Color>,
    /// The background's radius, logical px: above zero it is joined with
    /// the backgrounds it meets.
    bg_radius: f32,
    /// How far the background reaches past its glyphs at each end of the
    /// rect it ends up in, logical px (`Span::bg_pad`).
    bg_pad: f32,
}

impl SpanDeco {
    fn of_style(style: &TextStyle) -> Self {
        Self {
            start: 0,
            color: None,
            underline: style.underline,
            underline_color: style.underline_color,
            underline_style: style.underline_style,
            strikethrough: style.strikethrough,
            bg: None,
            bg_radius: 0.0,
            bg_pad: 0.0,
        }
    }

    fn any(&self) -> bool {
        self.underline || self.strikethrough || self.bg.is_some()
    }
}

/// One styled run inside a rich-text paragraph. Spans are shaped and wrapped
/// together as a single flow; plain data, so every frontend can build them.
#[derive(Clone, Copy, Debug)]
pub struct Span<'a> {
    pub text: &'a str,
    pub color: Option<Color>,
    pub bold: bool,
    pub italic: bool,
    /// A line under the span, where the face puts its underline.
    pub underline: bool,
    /// The underline's own colour; `None` is the span's.
    pub underline_color: Option<Color>,
    /// The underline's shape.
    pub underline_style: UnderlineStyle,
    /// A line through the span, where the face puts its strikeout.
    pub strikethrough: bool,
    /// A background behind the span's glyphs, one rect per line it spans,
    /// so it follows the span across a wrap the way a box cannot.
    pub bg: Option<Color>,
    /// The background's corner radius, logical px. Above
    /// zero, every background of the same colour and radius that meets
    /// another edge to edge on the line above or below — in this text or
    /// another — is one shape with it: its corners convex where a line
    /// reaches past its neighbour, concave where it falls short, round
    /// where nothing meets it. What a selection over lines looks like.
    pub bg_radius: f32,
    /// How far the background reaches past the span's first and last
    /// glyphs, logical px, at the two ends of the rect it is drawn in —
    /// air around a selection or an inline `code` — and nowhere between:
    /// spans of one background merged into one rect are padded at its
    /// ends alone, and on each line a wrapped span covers. Paint only:
    /// the text's layout, its line breaks and where a press lands do not
    /// move. Where the rect meets another background on its line — a
    /// selection beside a highlight — neither paints over the other: the
    /// padding stops at the edge they share, and between two that are
    /// apart by less than their padding, each takes its share of the gap
    /// (backlog F227).
    pub bg_pad: f32,
    /// The span's own face, in place of the paragraph's: inline `code` in
    /// `FontFamily::Mono` inside a sans line. `None` is the paragraph's.
    /// The span keeps the paragraph's weights for its family (bold is the
    /// family's bold), and its glyphs, carets and selection are measured
    /// in the face they are drawn in, so byte positions stay exact across
    /// the change.
    pub family: Option<FontFamily>,
    /// The span's own size in logical px, in place of the paragraph's: a
    /// heading's larger first word, a smaller footnote mark. Its line
    /// height scales with it at the paragraph's ratio, and a line is as
    /// tall as its tallest span. `None` is the paragraph's. A paragraph
    /// with a sized span is shaped whole, never chunked as a long line.
    pub size: Option<f32>,
}

impl<'a> Span<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            color: None,
            bold: false,
            italic: false,
            underline: false,
            underline_color: None,
            underline_style: UnderlineStyle::Solid,
            strikethrough: false,
            bg: None,
            bg_radius: 0.0,
            bg_pad: 0.0,
            family: None,
            size: None,
        }
    }

    /// The span in its own face (see the `family` field).
    pub fn family(mut self, family: FontFamily) -> Self {
        self.family = Some(family);
        self
    }

    /// The span in the monospace face: inline code.
    ///
    /// ```
    /// # use kui_core::{FontFamily, text::Span};
    /// let code = Span::new("cargo test").mono();
    /// assert_eq!(code.family, Some(FontFamily::Mono));
    /// ```
    pub fn mono(self) -> Self {
        self.family(FontFamily::Mono)
    }

    /// The span at its own size in logical px (see the `size` field); a
    /// size that is not a positive number is the paragraph's.
    pub fn size(mut self, px: f32) -> Self {
        self.size = (px.is_finite() && px > 0.0).then_some(px);
        self
    }

    pub fn color(mut self, c: Color) -> Self {
        self.color = Some(c);
        self
    }

    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    /// An underline in its own colour; turns it on.
    pub fn underline_color(mut self, c: Color) -> Self {
        self.underline = true;
        self.underline_color = Some(c);
        self
    }

    /// An underline of this shape; turns it on.
    pub fn underline_style(mut self, s: UnderlineStyle) -> Self {
        self.underline = true;
        self.underline_style = s;
        self
    }

    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }

    pub fn bg(mut self, c: Color) -> Self {
        self.bg = Some(c);
        self
    }

    /// Rounds the background, joined with the ones it meets (see
    /// [`Span::bg_radius`](Self#structfield.bg_radius)).
    pub fn bg_radius(mut self, r: f32) -> Self {
        self.bg_radius = r.max(0.0);
        self
    }

    /// Widens the background's two ends by `px` (see
    /// [`Span::bg_pad`](Self#structfield.bg_pad)); a negative or `NaN`
    /// pad is none.
    ///
    /// ```
    /// # use kui_core::{Color, text::Span};
    /// let sel = Span::new("picked").bg(Color::hex(0x3d5afeff)).bg_radius(4.0).bg_pad(3.0);
    /// assert_eq!(sel.bg_pad, 3.0);
    /// ```
    pub fn bg_pad(mut self, px: f32) -> Self {
        self.bg_pad = if px > 0.0 { px } else { 0.0 };
        self
    }

    /// The span without its text: what a long line keeps per span so a
    /// chunk can be rebuilt from the content and the ranges.
    fn attrs_only(&self) -> SpanAttrs {
        SpanAttrs {
            color: self.color,
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            underline_color: self.underline_color,
            underline_style: self.underline_style,
            strikethrough: self.strikethrough,
            bg: self.bg,
            bg_radius: self.bg_radius,
            bg_pad: self.bg_pad,
            family: self.family,
            size: self.size,
        }
    }

    fn attrs<'r>(
        &self,
        family: cosmic_text::Family<'r>,
        weights: crate::weights::Weights,
    ) -> Attrs<'r> {
        // Pin the family (the paragraph base's) so weight/style variants
        // stay in one typeface instead of falling back to whatever face
        // matches first — at weights it has faces for (backlog F100).
        let mut attrs = weights.apply(Attrs::new().family(family), self.bold);
        if self.italic {
            attrs = attrs.style(FontStyle::Italic);
        }
        if let Some(c) = self.color {
            attrs = attrs.color(shaper_color(c));
        }
        attrs
    }
}

/// A colour as the shaper is handed it, eight bits a channel.
fn shaper_color(c: Color) -> cosmic_text::Color {
    cosmic_text::Color::rgba(
        (c.r * 255.0) as u8,
        (c.g * 255.0) as u8,
        (c.b * 255.0) as u8,
        (c.a * 255.0) as u8,
    )
}

/// A colour as a span's glyphs come back carrying it ([`shaper_color`]
/// and back), so a colour read off a span and one read off its glyphs
/// compare equal.
fn shaped_color(c: Color) -> Color {
    let c = shaper_color(c);
    Color::rgba8(c.r(), c.g(), c.b(), c.a())
}

/// A [`Span`]'s attributes without its text, owned: what a long rich
/// line keeps per span, with the range in [`OwnedSpan`], so a chunk can
/// be handed the spans that intersect it, sliced.
#[derive(Clone, Copy)]
struct SpanAttrs {
    color: Option<Color>,
    bold: bool,
    italic: bool,
    underline: bool,
    underline_color: Option<Color>,
    underline_style: UnderlineStyle,
    strikethrough: bool,
    bg: Option<Color>,
    bg_radius: f32,
    bg_pad: f32,
    family: Option<FontFamily>,
    size: Option<f32>,
}

impl SpanAttrs {
    fn span<'a>(&self, text: &'a str) -> Span<'a> {
        Span {
            text,
            color: self.color,
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            underline_color: self.underline_color,
            underline_style: self.underline_style,
            strikethrough: self.strikethrough,
            bg: self.bg,
            bg_radius: self.bg_radius,
            bg_pad: self.bg_pad,
            family: self.family,
            size: self.size,
        }
    }
}

/// One span of a long rich line: its byte range in the content and its
/// attributes. The ranges are contiguous and cover the content.
#[derive(Clone)]
struct OwnedSpan {
    start: usize,
    end: usize,
    attrs: SpanAttrs,
}

/// The spans of `spans` that intersect `start..end` of `content`, sliced
/// to it and with the empty dropped: what a chunk of a long rich line is
/// shaped from. A span cut by the chunk boundary becomes two, one a
/// side, with the same attributes — its background rects meet at the cut.
fn chunk_spans<'a>(
    content: &'a str,
    spans: &'a [OwnedSpan],
    start: usize,
    end: usize,
) -> impl Iterator<Item = Span<'a>> {
    let first = spans.partition_point(|s| s.end <= start);
    spans[first..]
        .iter()
        .take_while(move |s| s.start < end)
        .filter_map(move |s| {
            let (a, b) = (s.start.max(start), s.end.min(end));
            (a < b).then(|| s.attrs.span(&content[a..b]))
        })
}

struct FrameText {
    cache_key: u64,
    color: Color,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct PaintTextStamp {
    key: u64,
    wrap: Option<u32>,
    color: Color,
    atlas: u64,
}

/// Text state needed by the conservative retained-layout path (F284).
/// Input keys identify declarations; output keys may be per-width forks.
/// Keeping the distinction is necessary when the same text appears in
/// two boxes of different widths.
#[derive(Default)]
pub(crate) struct LayoutTextCache {
    range: Option<std::ops::Range<usize>>,
    inputs: Vec<u64>,
    laid: Vec<LaidText>,
}

struct LaidText {
    key: u64,
    wrap: Option<f32>,
    claimed_wrap: Option<f32>,
}

impl LayoutTextCache {
    pub(crate) fn clear(&mut self) {
        self.inputs.clear();
        self.laid.clear();
    }
}

impl TextSystem {
    pub(crate) fn paint_cache_candidate(&self, id: TextId) -> bool {
        let Some(t) = self.frame.get(id.0 as usize) else {
            return false;
        };
        matches!(self.entries.get(&t.cache_key), Some(Entry::Run(e))
            if e.content.len() >= 48 && !e.clamp_w && e.initial.is_none()
                && e.span_deco.len() == 1 && !e.span_deco[0].any()
                && e.span_deco[0].color.is_none())
    }

    /// A plain, fully prepared run can reuse its emitted quads. Reject
    /// anything whose paint has side effects (own clips, span joins,
    /// selection) or whose glyph templates need rebuilding.
    pub(crate) fn paint_stamp(&self, id: TextId, width: f32, atlas: u64) -> Option<PaintTextStamp> {
        let t = self.frame.get(id.0 as usize)?;
        let Entry::Run(e) = self.entries.get(&t.cache_key)? else {
            return None;
        };
        let target = wrap_target(e, Some(width), self.scale);
        if e.clamp_w
            || e.initial.is_some()
            || e.span_deco.len() != 1
            || e.span_deco[0].any()
            || e.span_deco[0].color.is_some()
            || wrap_differs(e.wrap, target)
            || (e.claimed == self.frame_no && wrap_differs(e.claimed_wrap, target))
            || e.glyphs_built_for != Some((e.wrap.map(f32::to_bits), atlas, 1))
        {
            return None;
        }
        Some(PaintTextStamp {
            key: t.cache_key,
            wrap: e.wrap.map(f32::to_bits),
            color: t.color,
            atlas,
        })
    }

    pub(crate) fn layout_cacheable(&self) -> bool {
        self.frame.iter().all(|t| {
            matches!(self.entries.get(&t.cache_key),
            Some(Entry::Run(e)) if e.initial.is_none())
        })
    }

    pub(crate) fn layout_cache_matches(&self, cache: &LayoutTextCache) -> bool {
        let frame = &self.frame[cache.range.clone().unwrap_or(0..self.frame.len())];
        frame.len() == cache.inputs.len()
            && frame.len() == cache.laid.len()
            && frame
                .iter()
                .zip(&cache.inputs)
                .all(|(t, k)| t.cache_key == *k)
            && cache.laid.iter().all(|t| {
                matches!(self.entries.get(&t.key),
                Some(Entry::Run(e)) if e.wrap == t.wrap && e.initial.is_none())
            })
    }

    pub(crate) fn layout_cache_inputs(
        &self,
        cache: &mut LayoutTextCache,
        range: Option<std::ops::Range<usize>>,
    ) {
        cache.range = range;
        let frame = &self.frame[cache.range.clone().unwrap_or(0..self.frame.len())];
        cache.inputs.clear();
        cache.inputs.extend(frame.iter().map(|t| t.cache_key));
        cache.laid.clear();
    }

    pub(crate) fn layout_cache_save(&self, cache: &mut LayoutTextCache) {
        cache.laid.clear();
        for t in &self.frame[cache.range.clone().unwrap_or(0..self.frame.len())] {
            let Some(Entry::Run(e)) = self.entries.get(&t.cache_key) else {
                cache.clear();
                return;
            };
            cache.laid.push(LaidText {
                key: t.cache_key,
                wrap: e.wrap,
                claimed_wrap: e.claimed_wrap,
            });
        }
    }

    pub(crate) fn layout_cache_restore(&mut self, cache: &LayoutTextCache) {
        let range = cache.range.clone().unwrap_or(0..self.frame.len());
        for (t, laid) in self.frame[range].iter_mut().zip(&cache.laid) {
            t.cache_key = laid.key;
            // Matching checked existence, width and the shaping revision.
            // Touch forks too, or a repeatedly reused layout could let
            // its per-width text entries age out of the shaping budget.
            if let Some(Entry::Run(e)) = self.entries.get_mut(&laid.key) {
                e.last_used = self.frame_no;
                e.claimed = self.frame_no;
                e.claimed_wrap = laid.claimed_wrap;
            }
        }
    }
}

/// One entry of the text cache: a shaped run, or a long line whose chunks
/// are runs of their own in the same map. Whether a text is
/// long is decided once, at [`TextSystem::add`], and lives here as the
/// variant; every operation after it asks the entry rather than carrying
/// a flag beside the key. A long line joins a selection scope's
/// concatenation like any run: being long is how it was shaped, not
/// something a reader dragging across it should feel.
pub(crate) enum Entry {
    Run(CachedText),
    Long(LongLine),
}

impl Entry {
    pub(crate) fn content(&self) -> &str {
        match self {
            Entry::Run(e) => &e.content,
            Entry::Long(l) => &l.content,
        }
    }

    fn last_used(&self) -> u64 {
        match self {
            Entry::Run(e) => e.last_used,
            Entry::Long(l) => l.last_used,
        }
    }

    fn touch(&mut self, frame_no: u64) {
        match self {
            Entry::Run(e) => e.last_used = frame_no,
            Entry::Long(l) => l.last_used = frame_no,
        }
    }

    /// What the entry costs the budget.
    fn bytes(&self) -> usize {
        match self {
            Entry::Run(e) => e.bytes,
            Entry::Long(l) => l.bytes,
        }
    }

    fn run(&self) -> Option<&CachedText> {
        match self {
            Entry::Run(e) => Some(e),
            Entry::Long(_) => None,
        }
    }

    fn run_mut(&mut self) -> Option<&mut CachedText> {
        match self {
            Entry::Run(e) => Some(e),
            Entry::Long(_) => None,
        }
    }

    fn long(&self) -> Option<&LongLine> {
        match self {
            Entry::Long(l) => Some(l),
            Entry::Run(_) => None,
        }
    }

    fn long_mut(&mut self) -> Option<&mut LongLine> {
        match self {
            Entry::Long(l) => Some(l),
            Entry::Run(_) => None,
        }
    }
}

/// One chunk of a long line: its byte range in the content, the cache key
/// its shaped entry has (an ordinary `CachedText`, budgeted like any), and
/// its width once shaped.
#[derive(Clone)]
struct Chunk {
    start: usize,
    end: usize,
    key: u64,
    /// The run's own width: its tabs' stops measured from its start.
    width: Option<f32>,
    /// For a shaped chunk that starts off the line's tab stops and ends in
    /// its one tab (`chunk_ranges`): where the tab starts in the run, and
    /// the stops' interval, physical px. The run's width put that tab on
    /// a stop of the chunk's own; the line puts it on one of its own, from
    /// where the chunk starts (`LongLine::reprefix`, backlog RG76).
    tab: Option<(f32, f32)>,
    /// While the line is wrapped and this chunk is shaped: where each of
    /// its rows starts. Empty otherwise (one row, or an estimate).
    rows: Vec<RowStart>,
}

/// Where a row of a wrapped long line's chunk starts, relative to the
/// chunk: the byte, and the x of that glyph in the chunk's unwrapped run,
/// which the row's glyphs are shifted back by when drawn.
#[derive(Clone, Copy, Debug)]
struct RowStart {
    byte: u32,
    x: f32,
}

/// A non-wrapping text past [`LONG_LINE_BYTES`], shaped in chunks on demand.
/// The line itself holds no buffer: its chunks are cache
/// entries interned when emission, a hit-test or a caret query lands in
/// them, and `prefix` is where each chunk starts — an estimate from the
/// first chunk's mean advance until the chunk shapes, exact after. So a
/// 100k-character line costs the screenful it shows, a keystroke into it
/// costs the chunk it lands in, and the width the scrollbar sees can move
/// a little as chunks fill in, exact under monospace.
///
/// Its rows are its own, so a line is laid out for one node a frame: a
/// second node drawing the same content takes a copy
/// ([`TextSystem::claim_long`]), which shares the chunks' shaped runs.
#[derive(Clone)]
pub(crate) struct LongLine {
    content: String,
    /// The spans, for a rich line: each chunk is shaped as a
    /// rich run of the spans that intersect it, sliced. Empty for a plain
    /// line, whose chunks are plain runs.
    spans: Vec<OwnedSpan>,
    /// The chunks' style: the text's with `wrap` set to `None`, since a
    /// chunk is always shaped as one run and the line breaks it itself.
    style: TextStyle,
    /// The text's own line breaking. `None` is one row; `Word` and
    /// `Glyph` break the chunks into rows once the line does not fit its
    /// box (C19's step 5): a one-direction prefix computation over glyph
    /// positions, each chunk's first row starting where the previous
    /// chunk's last row ended, so it costs positions and not shaping.
    wrap: TextWrap,
    /// The physical width the rows are broken to, while they are; `None`
    /// is one row — the line fits, or its style never wraps.
    wrap_w: Option<f32>,
    /// While wrapped: where each chunk begins, the row and the x on it —
    /// one more than there are chunks, the last being where the text
    /// ends. The wrapped counterpart of `prefix`, estimated the same way
    /// for a chunk that never showed.
    starts: Vec<(u32, f32)>,
    chunks: Vec<Chunk>,
    /// Physical px from the line's origin to each chunk's start, one more
    /// than there are chunks: the last is the line's width.
    prefix: Vec<f32>,
    /// Physical line height, from the first chunk's buffer.
    line_h: f32,
    /// Physical px per byte, from the first chunk: the estimate an
    /// unshaped chunk's width is.
    avg: f32,
    last_used: u64,
    /// The frame a node last took this line to draw, `u64::MAX` before
    /// one has.
    claimed: u64,
    /// The rows layout gave the node this frame, and the rows the last
    /// frame asked for was owed for (`u32::MAX` before any): emission
    /// breaks the rows again once the chunks it shapes are known, and
    /// rows that differ from layout's owe a frame laid out on them —
    /// once per count, so a cache too small to keep the chunks cannot
    /// ask forever.
    laid_rows: u32,
    asked_rows: u32,
    bytes: usize,
}

impl LongLine {
    /// The chunk `x` (physical, from the line's origin) falls in.
    fn chunk_at(&self, x: f32) -> usize {
        match self.prefix[1..].partition_point(|&p| p <= x) {
            i if i >= self.chunks.len() => self.chunks.len().saturating_sub(1),
            i => i,
        }
    }

    /// The chunk byte `byte` falls in (the last for the end).
    fn chunk_of_byte(&self, byte: usize) -> usize {
        match self.chunks.partition_point(|c| c.end <= byte) {
            i if i >= self.chunks.len() => self.chunks.len().saturating_sub(1),
            i => i,
        }
    }

    fn width(&self) -> f32 {
        self.prefix.last().copied().unwrap_or(0.0)
    }

    /// Rows while wrapped; one otherwise.
    fn rows(&self) -> u32 {
        match self.starts.last() {
            Some(&(r, _)) if self.wrap_w.is_some() => r + 1,
            _ => 1,
        }
    }

    /// The chunks whose rows touch `ra..=rb`, while wrapped: chunk `i`
    /// spans `starts[i].0..=starts[i + 1].0`.
    fn chunks_on_rows(&self, ra: u32, rb: u32) -> Option<(usize, usize)> {
        let n = self.chunks.len();
        if n == 0 || self.starts.len() != n + 1 {
            return None;
        }
        let first = self.starts[1..].partition_point(|s| s.0 < ra);
        let last = self.starts[..n].partition_point(|s| s.0 <= rb);
        (first < last).then_some((first, last - 1))
    }

    /// Recomputes `prefix` from the chunk widths, estimating the unshaped.
    /// A chunk ending in a tab it started off the stops for is as wide as
    /// takes that tab to the line's next stop (backlog RG76), so the chunk
    /// after it starts on one; the stop is exact once every chunk since
    /// the line's previous tab is shaped, and otherwise as near as the
    /// estimate `prefix` already is.
    fn reprefix(&mut self) {
        let mut at = 0.0f32;
        self.prefix.clear();
        self.prefix.push(0.0);
        for c in &self.chunks {
            at = match (c.width, c.tab) {
                (Some(_), Some((tab_x, every))) => next_tab_stop(at + tab_x, every),
                (Some(w), None) => at + w,
                (None, _) => at + (c.end - c.start) as f32 * self.avg,
            };
            self.prefix.push(at);
        }
    }

    /// How far the line moves chunk `i`'s end from where its run ends:
    /// nonzero only for a chunk whose tab the line places (`reprefix`).
    fn tab_shift(&self, i: usize) -> f32 {
        let c = &self.chunks[i];
        match (c.width, c.tab) {
            (Some(w), Some(_)) => self.prefix[i + 1] - self.prefix[i] - w,
            _ => 0.0,
        }
    }

    /// `tab_shift` for a caret `local` bytes into chunk `i`: only the
    /// chunk's end is past a tab the line places, which is its last
    /// character, so only the end caret moves — and with it the line's end
    /// caret, which then agrees with the line's width (backlog RG122).
    fn end_shift(&self, i: usize, local: usize) -> f32 {
        let c = &self.chunks[i];
        match local >= c.end - c.start {
            true => self.tab_shift(i),
            false => 0.0,
        }
    }

    /// The byte a point at `x` along chunk `i`'s run answers when it is on
    /// a tab the line places: the run's tab is as wide as the chunk's own
    /// stops make it and the drawn one as wide as the line's (`reprefix`),
    /// so the run's hit test splits it at the wrong place. The tab before
    /// the drawn tab's middle, the byte after it from there (backlog
    /// RG122). `None` off such a tab.
    fn placed_tab_hit(&self, i: usize, x: f32) -> Option<usize> {
        let c = &self.chunks[i];
        let (tab_x, _) = c.tab?;
        c.width?;
        if x < tab_x {
            return None;
        }
        let drawn_end = self.prefix[i + 1] - self.prefix[i];
        Some(match x < (tab_x + drawn_end) / 2.0 {
            true => c.end - 1,
            false => c.end,
        })
    }
}

/// The tab stop after `x` (physical px from the line's start), stops
/// `every` px apart: cosmic-text's rule, which moves a tab already on a
/// stop to the next one. `x` is a sum of chunk widths, so a stop within a
/// sixteenth of a pixel ahead counts as reached — the drift that sum has
/// over a stretch without a tab, which a whole line's own sum has too.
fn next_tab_stop(x: f32, every: f32) -> f32 {
    if every <= 0.0 {
        return x;
    }
    (((x + 1.0 / 16.0) / every).floor() + 1.0) * every
}

/// Where a long line is cut: after the last tab in the second half of each
/// window, else after the last whitespace there, else at the last grapheme
/// boundary inside it — except that a chunk starting anywhere but after a
/// tab ends after its first tab, wherever in the window that falls. A line
/// under [`LONG_LINE_BYTES`] — long only by its `break-spaces` — is one
/// chunk, shaped whole as the run it would otherwise be.
///
/// Tab stops are why: cosmic-text measures them from where
/// the shaped text starts, so a chunk shaped alone put a tab after its
/// start at a stop measured from there and not from the line's. A chunk
/// cut just after a tab ends on a stop, so the next one starts on one and
/// its stops are the line's (RG75). A chunk that starts off the stops —
/// after a stretch of more than half a window without a tab — holds at
/// most one tab, its last character, whose advance the line places from
/// where the chunk starts (`Chunk::tab`, backlog RG76): nothing in the
/// chunk follows that tab, so its run needs no reshaping for the line's x.
fn chunk_ranges(content: &str) -> Vec<(usize, usize)> {
    use unicode_segmentation::UnicodeSegmentation;
    if content.len() < LONG_LINE_BYTES {
        return vec![(0, content.len())];
    }
    let bytes = content.as_bytes();
    let mut out = Vec::with_capacity(content.len() / CHUNK_BYTES + 1);
    let mut start = 0usize;
    while start < content.len() {
        // The window's end floored to a char boundary: a multibyte
        // character straddling `start + CHUNK_BYTES` is the window's, not
        // the next one's, and slicing inside it was a panic (backlog C44).
        let mut window_end = (start + CHUNK_BYTES).min(content.len());
        while !content.is_char_boundary(window_end) {
            window_end -= 1;
        }
        let window = &content[start..window_end];
        // Where the window's second half starts, on a char boundary.
        let mut from = (CHUNK_BYTES / 2).min(window.len());
        while !window.is_char_boundary(from) {
            from += 1;
        }
        // Off the stops (after anything but a tab), a tab in the first
        // half ends the chunk: `find` is a memchr, so a tab-free line pays
        // a search per window and not a second walk of it (RG75's cost).
        let off_stops = start > 0 && bytes[start - 1] != b'\t';
        let early_tab = match off_stops {
            true => window[..from].find('\t'),
            false => None,
        };
        let end = if let Some(t) = early_tab {
            start + t + 1
        } else if window_end == content.len() && !(off_stops && window[from..].contains('\t')) {
            window_end
        } else {
            // The second half searched for what ends the chunk, each from
            // the end it is nearest: the tab by memchr, the last whitespace
            // and the last grapheme boundary from the back, where prose has
            // one within a word. A line re-cut on every edit (C19) walked
            // every half whole, forwards, for the last of something
            // (backlog C57).
            let half = &window[from..];
            let tab = match off_stops {
                true => half.find('\t'),
                false => half.rfind('\t'),
            };
            let space = || {
                half.char_indices()
                    .rev()
                    .find(|(_, c)| c.is_whitespace())
                    .map(|(i, c)| i + c.len_utf8() - 1)
            };
            match tab.or_else(space) {
                Some(i) => start + from + i + 1,
                None => {
                    // The last grapheme boundary at or before the window's end.
                    match window.grapheme_indices(true).next_back() {
                        Some((cut, _)) if cut > 0 => start + cut,
                        _ => window_end,
                    }
                }
            }
        };
        out.push((start, end));
        start = end;
    }
    out
}

/// How many enclosing keys a place remembers: a text run answers to its
/// own key and to any of this many ancestors, which is a `line` row, a
/// selection wrapper around a run, and two to spare. A text further than
/// this below its `line` raises `text-beyond-line`.
pub(crate) const PLACE_ANCESTORS: usize = 4;

/// The keys above a text node, nearest first, as many as a place
/// remembers, and where among them a `role="none"` ancestor sits — what
/// `Core::text_ancestors` gathers for [`TextSystem::place`].
pub(crate) struct Ancestry {
    pub(crate) keys: [Key; PLACE_ANCESTORS],
    pub(crate) depth: usize,
    pub(crate) none_at: Option<usize>,
}

/// Where a text node was drawn: what `Core::text_hit` and
/// `Core::caret_rect` answer from. Recorded at emission, so
/// a node the frame culled — scrolled out of its clip — has no place and
/// answers nothing, which is also true of a point nobody can click.
pub(crate) struct TextPlace {
    pub(crate) key: Key,
    /// The node's index in the frame's tree: what puts an `over_siblings`
    /// subtree's runs back in tree order after it painted late
    /// (`TextSystem::order_places`).
    node: u32,
    /// The keys above it, nearest first, as many as `depth` says.
    ancestors: [Key; PLACE_ANCESTORS],
    depth: u8,
    /// The nearest ancestor (an index into `ancestors`) declaring
    /// `role="none"`, or `u8::MAX` for none within reach: a query by a key
    /// above it does not reach this run, the way the access tree skips a
    /// gutter's text when it reads a `line`; a query by the
    /// gutter itself still does.
    none_at: u8,
    cache_key: u64,
    /// The node's origin, logical viewport px.
    origin: Vec2,
    /// The innermost `selectable` node above this run, when there is one.
    /// What `scope_runs` gathers by, and the reason a place
    /// is recorded for a run that was never drawn — see `drawn`.
    scope: Option<Key>,
    /// Whether the run was painted. False for a run inside a selection
    /// scope that the frame culled: emission skips a node clipped
    /// entirely away, but a selection reaching past the viewport needs
    /// that node's content and its place in the order, so a scoped run
    /// records where it *would* have been. Hit tests and the public
    /// `text_hit` / `caret_rect` queries ignore these, because a point
    /// nobody can click still answers nothing.
    drawn: bool,
}

impl TextPlace {
    fn answers_to(&self, key: Key) -> bool {
        if self.key == key {
            return true;
        }
        // Found among the ancestors, and not through a `role="none"`
        // subtree below the key: a gutter's text is not the line's, and
        // is still the gutter's own.
        self.ancestors[..self.depth as usize]
            .iter()
            .position(|k| *k == key)
            .is_some_and(|d| d <= self.none_at as usize)
    }
}

/// One run inside a selection scope: where it was placed, its text, and
/// the byte offset its content starts at in the scope's concatenation.
/// The bases count content only — a separator between two runs is a
/// decision the *copy* makes (see `TextSystem::scope_slice`), so an
/// offset means the same thing whoever asks for it.
pub(crate) struct ScopeRun<'a> {
    pub place: &'a TextPlace,
    /// The run's entry, whichever way it was shaped.
    pub text: &'a Entry,
    pub base: usize,
}

impl ScopeRun<'_> {
    /// The half-open byte range this run occupies in the concatenation.
    /// The run's `[start, end)` in the scope's concatenation.
    pub(crate) fn span(&self) -> (usize, usize) {
        (self.base, self.base + self.text.content().len())
    }
}

/// Where a point landed in the text a keyed node drew: a byte offset and
/// the visual row it is on. `byte` is a caret position: between two
/// characters, past the last one at the end, and cosmic-text's rule for
/// which side of a glyph the point fell on. For a node holding several
/// text runs the offset runs across them in tree order, the way the
/// access tree reads a `line`. `line` is the **visual row** within the
/// node, 0-based, counted across every run the key covers by where the
/// rows sit: a `line` row of three inline runs is one row, a run that
/// wrapped is as many as it wrapped to, and two runs stacked are two —
/// not the wrapped line within one run's buffer, and not the ordinal `role="line"` node a pointer
/// event's `line` names (that one counts rows of the editor, this one
/// rows of the text asked about).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextHit {
    pub byte: usize,
    pub line: u32,
}

impl TextHit {
    /// `{byte, line}`.
    pub fn to_value(self) -> Value {
        Value::map([
            ("byte", Value::Int(self.byte as i64)),
            ("line", Value::Int(self.line as i64)),
        ])
    }
}

/// What a piece of text measures, in logical px at the current scale —
/// the same numbers layout uses for a text node with that content and
/// style, so a view can size a column to its widest label or pick a tier
/// that fits without hand-tuned magic numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextMetrics {
    pub width: f32,
    pub height: f32,
    /// Lines after wrapping (capped by `max_lines`).
    pub lines: u32,
}

impl TextMetrics {
    /// `{width, height, lines}`.
    pub fn to_value(self) -> Value {
        Value::map([
            ("width", Value::float(self.width)),
            ("height", Value::float(self.height)),
            ("lines", Value::Int(self.lines as i64)),
        ])
    }
}

/// The shaping and rasterization state of one window. The font database
/// it shapes against is not in here — that is the session's
/// ([`crate::session::Session`]), passed in as `fs` — because a font
/// registered in one window has to shape in every window of the session.
/// What is here is coupled to this window's glyph atlas: the shaped-buffer
/// cache stamps its positioned glyphs with the atlas stamp they were
/// packed against, and the frame lists are what `TextId` indexes.
pub struct TextSystem {
    raster: Raster,
    /// The rounded span backgrounds this frame emitted, for the pass that
    /// joins them once every text is painted.
    joins: Vec<JoinBg>,
    /// Every shaped run and every long line, by key — a long line's key
    /// is salted (`LONG_SALT`) and its chunks are runs beside it.
    entries: FxHashMap<u64, Entry>,
    caret_rows: CaretRows,
    label_misses: Vec<LabelMisses>,
    moving_labels: Vec<u64>,
    recycled_labels: Vec<u64>,
    recycled_bytes: usize,
    /// The sum of the entries' `bytes`, kept exact against inserts and
    /// removals so a frame inside its budget costs one comparison.
    bytes: usize,
    budget: usize,
    /// This frame's text nodes, and the previous frame's kept the same way
    /// and on the same condition as `Core`'s previous tree: a departing
    /// subtree's text nodes carry that frame's `TextId`s, and this is what
    /// they index (see [`Self::prev_frame_text`]).
    frame: Kept<FrameText>,
    /// Where this frame's text nodes were drawn, and where the last
    /// frame's were — always kept: a query during a build answers from the
    /// frame that finished, which is the layout a click was made against.
    places: Kept<TextPlace>,
    scale: f32,
    frame_no: u64,
    maintenance_after_render: bool,
    maintenance_pending: bool,
    /// Emission broke a long line into rows other than the ones layout
    /// used: the frame laid out on them is owed. Taken by [`Self::take_owed`].
    owed: bool,
    /// Texts shaped since the core began — the cache's misses — for the
    /// recording's per-frame counter (ADR 0058, decision 4).
    pub(crate) shaped: u64,
}

/// A style's features in cosmic-text's terms. Empty stays empty, which is
/// the shaper's own defaults.
pub(crate) fn cosmic_features(f: &crate::spec::FontFeatures) -> cosmic_text::FontFeatures {
    let mut out = cosmic_text::FontFeatures::new();
    for (tag, value) in f.iter() {
        out.set(cosmic_text::FeatureTag::new(tag), value);
    }
    out
}

/// Preferences for a catalog of bundled fonts.
const BUNDLED_FAMILIES: [&[&str]; 3] = [
    &["Noto Sans", "DejaVu Sans", "Liberation Sans"],
    &["Noto Serif", "DejaVu Serif", "Liberation Serif"],
    &["Noto Sans Mono", "DejaVu Sans Mono", "Liberation Mono"],
];

/// The first family on `list` that some installed face is a member of,
/// matched the way `fontdb::Database::query` matches a name.
fn first_installed<'a>(db: &cosmic_text::fontdb::Database, list: &[&'a str]) -> Option<&'a str> {
    list.iter().copied().find(|name| {
        db.faces()
            .any(|face| face.families.iter().any(|(f, _)| f == name))
    })
}

/// A font system over `db` whose fallback asks `first`'s families before
/// the platform's ([`AppFallback`]). cosmic-text reads its fallback lists
/// when the system is built and keeps them, so a new list is a new system
/// over the same database: the ids stay.
pub(crate) fn font_system_over(
    locale: String,
    db: std::sync::Arc<cosmic_text::fontdb::Database>,
    first: &[String],
    catalog: &FontCatalog,
) -> FontSystem {
    let mut system = FontSystem::new_with_locale_and_db_and_fallback(
        locale,
        db,
        AppFallback::new(first, catalog.fallback.clone()),
    );
    system.coverage = catalog.coverage.clone();
    system
}

/// The platform's fallback lists with the app's families ahead of them
/// (`Core::set_fallback_fonts`, backlog F121): a character the text's own
/// family has no glyph for is asked of each of the app's, in order, before
/// the script's faces and the platform's common ones — on macOS the
/// system's proportional face, which is no editor's second choice.
/// With none it is the platform's lists as they are.
pub(crate) struct AppFallback {
    platform: Option<std::sync::Arc<dyn FontFallback>>,
    first: &'static [&'static str],
    common: &'static [&'static str],
    /// A script's list with `first` ahead of it, made when first asked
    /// for.
    scripts: std::sync::Mutex<
        rustc_hash::FxHashMap<(unicode_script::Script, String), &'static [&'static str]>,
    >,
}

/// `names` for the life of the process, each spelling and each list kept
/// once: cosmic-text's lists are `&'static`, and an app sets a handful.
fn keep(names: Vec<&'static str>) -> &'static [&'static str] {
    static LISTS: std::sync::Mutex<Vec<&'static [&'static str]>> =
        std::sync::Mutex::new(Vec::new());
    let mut lists = LISTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&kept) = lists.iter().find(|l| ***l == names[..]) {
        return kept;
    }
    let kept: &'static [&'static str] = Box::leak(names.into_boxed_slice());
    lists.push(kept);
    kept
}

fn keep_name(name: &str) -> &'static str {
    static NAMES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&kept) = names.iter().find(|n| **n == name) {
        return kept;
    }
    let kept: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.push(kept);
    kept
}

impl AppFallback {
    fn new(first: &[String], platform: Option<std::sync::Arc<dyn FontFallback>>) -> Self {
        let first = keep(first.iter().map(|n| keep_name(n)).collect());
        let common = keep(
            first
                .iter()
                .chain(platform.as_ref().map_or(&[][..], |p| p.common_fallback()))
                .copied()
                .collect(),
        );
        Self {
            platform,
            first,
            common,
            scripts: Default::default(),
        }
    }
}

impl cosmic_text::Fallback for AppFallback {
    fn common_fallback(&self) -> &[&'static str] {
        self.common
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        self.platform
            .as_ref()
            .map_or(&[], |p| p.forbidden_fallback())
    }

    fn script_fallback(&self, script: unicode_script::Script, locale: &str) -> &[&'static str] {
        let theirs = self
            .platform
            .as_ref()
            .map_or(&[][..], |p| p.script_fallback(script, locale));
        if self.first.is_empty() {
            return theirs;
        }
        let mut scripts = self.scripts.lock().unwrap_or_else(|e| e.into_inner());
        scripts
            .entry((script, locale.to_string()))
            .or_insert_with(|| keep(self.first.iter().chain(theirs).copied().collect()))
    }
}

type SharedFontBytes = std::sync::Arc<dyn AsRef<[u8]> + Send + Sync>;
#[derive(PartialEq, Eq, Hash)]
enum FontSourceKey {
    File(std::path::PathBuf),
    // The value in SharedFaces retains the allocation for this key's lifetime.
    Backing(usize),
}
type SharedFaces = FxHashMap<(FontSourceKey, u32), SharedFontBytes>;

/// Host-supplied family lists for fallback selection.
pub trait FontFallback: Send + Sync {
    /// Families asked after script-specific fallback families.
    fn common_fallback(&self) -> &[&'static str];

    /// Families excluded from exhaustive fallback.
    fn forbidden_fallback(&self) -> &[&'static str];

    /// Families asked for a script in the session's locale.
    fn script_fallback(&self, script: unicode_script::Script, locale: &str) -> &[&'static str];
}

impl FontFallback for cosmic_text::PlatformFallback {
    fn common_fallback(&self) -> &[&'static str] {
        cosmic_text::Fallback::common_fallback(self)
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        cosmic_text::Fallback::forbidden_fallback(self)
    }

    fn script_fallback(&self, script: unicode_script::Script, locale: &str) -> &[&'static str] {
        cosmic_text::Fallback::script_fallback(self, script, locale)
    }
}

/// A catalog of validated faces with stable byte sources. Sources may
/// wait for a native host's first preparation. Once a source exposes its
/// bytes, they remain immutable. Sessions share the sources and own their
/// shaping state.
pub struct FontCatalog {
    pub(crate) locale: String,
    pub(crate) db: std::sync::Arc<cosmic_text::fontdb::Database>,
    faces: std::sync::OnceLock<SharedFaces>,
    coverage: Option<std::sync::Arc<cosmic_text::Coverage>>,
    reload_binary: bool,
    pub(crate) last_resort: bool,
    pub(crate) preferences: [&'static [&'static str]; 3],
    pub(crate) fallback: Option<std::sync::Arc<dyn FontFallback>>,
}

/// A native host's synchronous path-based font compatibility operations.
/// A core that only receives font bytes needs no loader.
pub trait FontLoader {
    fn file(&self, path: &std::path::Path) -> Vec<fontdb::FaceInfo>;
    fn directory(&self, path: &std::path::Path) -> Vec<fontdb::FaceInfo>;
    fn reload(&self) -> std::sync::Arc<FontCatalog>;
}

/// The family of the face a session falls back to when the system has no
/// font the shaper can read: a container with no fonts installed, a
/// minimal Linux image. Its every printable ASCII character is a square
/// half an em wide, so text measures and lays out, and draws as boxes,
/// where cosmic-text found no default font and panicked.
pub const LAST_RESORT_FAMILY: &str = "kui last resort";

impl FontCatalog {
    /// Prepares a catalog from supplied font data. Unreadable faces and
    /// sources that would need to open a file are discarded.
    pub fn from_database(
        locale: String,
        mut db: fontdb::Database,
        preferences: [&'static [&'static str]; 3],
        fallback: Option<std::sync::Arc<dyn FontFallback>>,
    ) -> Self {
        let all: Vec<_> = db.faces().map(|face| face.id).collect();
        keep_measurable(&mut db, all);
        Self::from_validated_database(locale, db, preferences, fallback)
    }

    /// Builds a catalog from faces whose byte ranges have already passed
    /// [`Self::can_measure`]. This lets a host validate using a temporary
    /// view of stable font bytes before publishing their backing store.
    /// File-opening sources are discarded. A host-provided byte source
    /// may wait for its preparation before exposing immutable bytes.
    pub fn from_validated_database(
        locale: String,
        mut db: fontdb::Database,
        preferences: [&'static [&'static str]; 3],
        fallback: Option<std::sync::Arc<dyn FontFallback>>,
    ) -> Self {
        use cosmic_text::fontdb::Source;
        let missing: Vec<_> = db
            .faces()
            .filter(|face| !matches!(face.source, Source::Binary(_) | Source::SharedFile(..)))
            .map(|face| face.id)
            .collect();
        for id in missing {
            db.remove_face(id);
        }
        pin_default_families(&mut db, preferences);
        let last_resort = db.faces().next().is_none();
        if last_resort {
            insert_last_resort(&mut db);
        }
        Self {
            locale,
            db: std::sync::Arc::new(db),
            faces: std::sync::OnceLock::new(),
            coverage: None,
            reload_binary: false,
            last_resort,
            preferences,
            fallback,
        }
    }

    /// Builds a validated host catalog using the current platform's
    /// fallback family lists. Sources follow [`Self::from_validated_database`].
    pub fn from_platform_database(
        locale: String,
        db: fontdb::Database,
        preferences: [&'static [&'static str]; 3],
    ) -> Self {
        Self::from_validated_database(
            locale,
            db,
            preferences,
            Some(std::sync::Arc::new(cosmic_text::PlatformFallback)),
        )
    }

    /// Like [`Self::from_platform_database`], with reloadable `Binary`
    /// sources. The host owns their paths and must reuse the same Arc
    /// only for an unchanged source. A collection shares one Arc across
    /// face indices. A fallback generated for an empty scan stays local.
    pub fn from_platform_sources(
        locale: String,
        db: fontdb::Database,
        preferences: [&'static [&'static str]; 3],
    ) -> Self {
        let mut catalog = Self::from_platform_database(locale, db, preferences);
        catalog.reload_binary = !catalog.last_resort;
        catalog
    }

    /// Locate the nominal character map in a font or collection. A host
    /// can read just this range before preparing a large deferred source.
    pub fn cmap_range(bytes: &[u8], index: u32) -> Option<std::ops::Range<usize>> {
        use cosmic_text::skrifa::raw::{FontRef, TopLevelTable, tables::cmap::Cmap};
        let font = FontRef::from_index(bytes, index).ok()?;
        let cmap = font.table_data(Cmap::TAG)?.as_bytes();
        let offset = cmap.as_ptr().addr() - bytes.as_ptr().addr();
        Some(offset..offset + cmap.len())
    }

    /// Check a table from [Self::cmap_range]. Unknown encodings go to
    /// the normal shaper.
    pub fn cmap_may_cover(table: &[u8], ch: char) -> bool {
        use cosmic_text::skrifa::raw::{FontRead, tables::cmap::Cmap};
        Cmap::read(table.into())
            .ok()
            .and_then(|c| cosmic_text::cmap_may_cover(c, ch))
            .unwrap_or(true)
    }

    /// Supply coverage metadata for a deferred source. A negative result
    /// must exclude the character with certainty. Return true for unknown
    /// faces, including fonts added by an application after discovery.
    pub fn with_fallback_coverage(
        mut self,
        check: impl Fn(&fontdb::FaceInfo, char) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.coverage = Some(std::sync::Arc::new(check));
        self
    }

    pub(crate) fn tracks_source(&self, source: &fontdb::Source) -> bool {
        matches!(source, fontdb::Source::SharedFile(..))
            || (self.reload_binary && matches!(source, fontdb::Source::Binary(_)))
    }

    fn face_key<'a>(
        &self,
        face: &'a fontdb::FaceInfo,
    ) -> Option<((FontSourceKey, u32), &'a SharedFontBytes)> {
        if self.reload_binary
            && let fontdb::Source::Binary(bytes) = &face.source
        {
            let addr = std::sync::Arc::as_ptr(bytes).addr();
            return Some(((FontSourceKey::Backing(addr), face.index), bytes));
        }
        shared_face(face).map(|((path, index), bytes)| ((FontSourceKey::File(path), index), bytes))
    }

    // Only a system font reload needs a second index of all paths and revisions.
    fn face_lookup(&self) -> &SharedFaces {
        self.faces.get_or_init(|| {
            self.db
                .faces()
                .filter_map(|face| self.face_key(face).map(|(key, bytes)| (key, bytes.clone())))
                .collect()
        })
    }

    pub(crate) fn contains_face(&self, face: &cosmic_text::fontdb::FaceInfo) -> bool {
        self.face_key(face).is_some_and(|(key, bytes)| {
            self.face_lookup()
                .get(&key)
                .is_some_and(|other| std::sync::Arc::ptr_eq(bytes, other))
        })
    }

    pub(crate) fn same_faces(&self, other: &Self) -> bool {
        if std::ptr::eq(self, other) {
            return true;
        }
        let faces = self.face_lookup();
        let other = other.face_lookup();
        faces.len() == other.len()
            && faces.iter().all(|(key, bytes)| {
                other
                    .get(key)
                    .is_some_and(|other| std::sync::Arc::ptr_eq(bytes, other))
            })
    }

    /// Whether this face has the horizontal metrics the shaper needs.
    pub fn can_measure(data: &[u8], index: u32) -> bool {
        measurable(data, index)
    }

    pub(crate) fn from_db(locale: String, db: cosmic_text::fontdb::Database) -> Self {
        Self::from_database(locale, db, BUNDLED_FAMILIES, None)
    }

    pub(crate) fn portable() -> std::sync::Arc<Self> {
        use std::sync::{Arc, OnceLock};
        static CATALOG: OnceLock<Arc<FontCatalog>> = OnceLock::new();
        CATALOG
            .get_or_init(|| {
                let mut db = cosmic_text::fontdb::Database::new();
                insert_last_resort(&mut db);
                Arc::new(Self::from_db("en-US".into(), db))
            })
            .clone()
    }
}

pub(crate) fn insert_last_resort(db: &mut cosmic_text::fontdb::Database) {
    db.load_font_data(crate::stock_face::build(&crate::stock_face::Face {
        family: LAST_RESORT_FAMILY,
        ..crate::stock_face::Face::LIGA
    }));
    db.set_sans_serif_family(LAST_RESORT_FAMILY);
    db.set_serif_family(LAST_RESORT_FAMILY);
    db.set_monospace_family(LAST_RESORT_FAMILY);
}

/// A file face's stable key and the backing for this revision.
pub(crate) fn shared_face(
    face: &cosmic_text::fontdb::FaceInfo,
) -> Option<((std::path::PathBuf, u32), &SharedFontBytes)> {
    use cosmic_text::fontdb::Source;
    match &face.source {
        Source::SharedFile(path, bytes) => Some(((path.clone(), face.index), bytes)),
        _ => None,
    }
}

/// Points the generic sans, serif and monospace families at the first
/// installed family of the catalog preferences' lists; a list with none
/// installed leaves its generic as it was.
pub(crate) fn pin_default_families(
    db: &mut cosmic_text::fontdb::Database,
    [sans, serif, mono]: [&[&str]; 3],
) {
    if let Some(name) = first_installed(db, sans) {
        db.set_sans_serif_family(name);
    }
    if let Some(name) = first_installed(db, serif) {
        db.set_serif_family(name);
    }
    if let Some(name) = first_installed(db, mono) {
        db.set_monospace_family(name);
    }
}

/// A font system over a database already loaded. The font system is
/// built after the unmeasurable faces are out, so cosmic-text's list of
/// monospaced faces, which `Mono`'s fallback walks, never names one.
#[cfg(test)]
fn font_system_with(locale: String, db: cosmic_text::fontdb::Database) -> FontSystem {
    let system = FontCatalog::from_db(locale, db);
    FontSystem::new_with_locale_and_db(system.locale, std::sync::Arc::unwrap_or_clone(system.db))
}

/// Whether the shaper can say how wide a face's glyphs are:
/// a `head` whose units per em are in the range the spec allows
/// (16–16384), an `hhea` with at least one horizontal metric, and an
/// `hmtx` as long as that says. Every advance is design units over units
/// per em, so a face without a readable `head` shapes to infinitely wide
/// glyphs — macOS's GB18030 Bitmap, which carries Apple's `bhed` in its
/// place — and swash, which reads `hmtx` for the raster, subtracts one
/// from a zero count. Read with skrifa, the reader the shaper measures
/// with, from the table directory, two fixed-size headers and `hmtx`'s
/// length: nothing that can panic on the face it is there to catch.
pub(crate) fn measurable(data: &[u8], index: u32) -> bool {
    use cosmic_text::skrifa::raw::{FontRef, TableProvider};
    let Ok(font) = FontRef::from_index(data, index) else {
        return false;
    };
    font.head()
        .is_ok_and(|head| (16..=16384).contains(&head.units_per_em()))
        && font.hhea().is_ok_and(|hhea| hhea.number_of_h_metrics() > 0)
        && font.hmtx().is_ok()
}

/// Drops unusable faces without touching a file.
pub(crate) fn keep_measurable(
    db: &mut cosmic_text::fontdb::Database,
    mut ids: Vec<cosmic_text::fontdb::ID>,
) -> Vec<cosmic_text::fontdb::ID> {
    use cosmic_text::fontdb::Source;
    ids.retain(|&id| {
        let usable = db.face(id).is_some_and(|face| match &face.source {
            Source::Binary(bytes) | Source::SharedFile(_, bytes) => {
                measurable(bytes.as_ref().as_ref(), face.index)
            }
            _ => false,
        });
        if !usable {
            db.remove_face(id);
        }
        usable
    });
    ids
}

/// The family names `Sans`, `Serif` and `Mono` shape with, in that order —
/// what the catalog pinned, or cosmic-text's own name where nothing
/// on the list was installed.
pub(crate) fn default_families(fs: &FontSystem) -> [&str; 3] {
    let db = fs.db();
    [
        db.family_name(&cosmic_text::Family::SansSerif),
        db.family_name(&cosmic_text::Family::Serif),
        db.family_name(&cosmic_text::Family::Monospace),
    ]
}

impl TextSystem {
    /// Shape a query against newer fonts without disturbing the runs used
    /// for painting or hit testing the current frame.
    pub(crate) fn fresh_for_query(&self) -> Self {
        let mut text = Self::new(self.raster.hint);
        text.scale = self.scale;
        text
    }

    pub fn new(hint: bool) -> Self {
        Self {
            raster: Raster::new(hint),
            joins: Vec::new(),
            entries: FxHashMap::default(),
            caret_rows: CaretRows::default(),
            label_misses: Vec::new(),
            moving_labels: Vec::new(),
            recycled_labels: Vec::new(),
            recycled_bytes: 0,
            bytes: 0,
            budget: DEFAULT_TEXT_CACHE_BYTES,
            frame: Kept::default(),
            places: Kept::default(),
            scale: 1.0,
            frame_no: 0,
            maintenance_after_render: false,
            maintenance_pending: false,
            owed: false,
            shaped: 0,
        }
    }

    /// Whether this frame's emission owes another frame,
    /// clearing it.
    pub(crate) fn take_owed(&mut self) -> bool {
        std::mem::take(&mut self.owed)
    }

    /// The rounded backgrounds emitted since the last call: what the
    /// frame's join pass shapes (`crate::join`).
    pub(crate) fn take_joins(&mut self) -> Vec<JoinBg> {
        std::mem::take(&mut self.joins)
    }

    /// This window's rasterizer, for glyph raster against its atlas.
    pub(crate) fn raster_mut(&mut self) -> &mut Raster {
        &mut self.raster
    }

    pub(crate) fn subpixel(&self) -> bool {
        self.raster.subpixel
    }

    /// Turns hinting on or off ([`hints_at`]). Returns whether it changed:
    /// the atlas keys a glyph by its size and not by this, so the caller
    /// resets it.
    pub(crate) fn set_hint(&mut self, on: bool) -> bool {
        let changed = self.raster.hint != on;
        self.raster.hint = on;
        changed
    }

    /// Switches outline rasterization between alpha masks and LCD subpixel
    /// coverage. Returns whether it changed (the caller resets the atlas).
    pub(crate) fn set_subpixel(&mut self, on: bool) -> bool {
        let changed = self.raster.subpixel != on;
        self.raster.subpixel = on;
        changed
    }

    /// The byte budget the cache is evicted to; see
    /// `Core::set_text_cache_budget`.
    pub fn budget(&self) -> usize {
        self.budget
    }

    /// Sets the budget. Takes effect at the next frame's start, where
    /// eviction runs; nothing is evicted here.
    pub fn set_budget(&mut self, bytes: usize) {
        self.budget = bytes;
    }

    /// The estimated bytes the cache holds (see `ENTRY_BASE_BYTES`).
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// How many shaped texts the cache holds (a long line's chunks each
    /// count; the line itself does not).
    pub fn len(&self) -> usize {
        self.entries.len() - self.long_lines()
    }

    /// How many long lines are held.
    pub fn long_lines(&self) -> usize {
        self.entries.values().filter(|e| e.long().is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Evicts the least recently used entries until the cache is under
    /// three quarters of its budget. Never an entry the frame that just
    /// finished drew: what is on screen stays shaped whatever the budget
    /// says, the way F26's declared state is never evicted. Ordered by
    /// last use and then by key, so the same history evicts the same
    /// entries whatever order the map iterated.
    fn evict_to_budget(&mut self, fs: &mut FontSystem) {
        if self.bytes <= self.budget {
            // Reusing layouts can prevent budget evictions indefinitely.
            // Age the word cache at the same rate an evicting stream would.
            if self.recycled_bytes > self.budget / EVICT_TO_DENOMINATOR {
                fs.shape_run_cache.trim(0);
                self.recycled_bytes = 0;
            }
            return;
        }
        let floor = self.budget / EVICT_TO_DENOMINATOR * EVICT_TO_NUMERATOR;
        let drawn_last_frame = self.frame_no.saturating_sub(1);
        // Oldest first, runs and long lines alike: a long line's record is
        // charged to `bytes` like any entry (its shaped chunks are entries
        // in their own right), so the budget reaches it too rather than
        // leaving the records to the 300-frame sweep alone.
        let mut order: Vec<(u64, u64)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.last_used() < drawn_last_frame)
            .map(|(k, e)| (e.last_used(), *k))
            .collect();
        order.sort_unstable();
        for (_, key) in order {
            if self.bytes <= floor {
                break;
            }
            let freed = self.entries.remove(&key).map(|e| e.bytes());
            self.bytes -= freed.unwrap_or(0);
        }
        // The words those entries shaped are still in cosmic-text's
        // shape-run cache, which has no byte budget of its own and ages
        // only when trimmed: drop what has not been used since the last
        // eviction. Measured with the 2 MB budget in `tests/text_budget.rs`,
        // leaving it on its 240-frame clock held nine times the budget in
        // words alone. A line still on screen keeps its shaped entry
        // whatever happens here; only a line edited afterwards shapes its
        // words again, once.
        fs.shape_run_cache.trim(0);
        self.recycled_bytes = 0;
    }

    /// Starts a frame. `keep_prev` retains the list just finished so the
    /// next frame can still read its texts — `Core` sets it exactly when it
    /// keeps the previous tree, and the two are read together.
    pub(crate) fn begin_frame(
        &mut self,
        fs: &mut FontSystem,
        scale: f32,
        keep_prev: bool,
        frame_no: u64,
    ) {
        // Bound retention even when a host skipped its after-render hook.
        self.finish_maintenance(fs);
        self.joins.clear();
        // Scale change invalidates every physical-px measurement.
        if (scale - self.scale).abs() > f32::EPSILON {
            self.forget_shaped();
        }
        self.scale = scale;
        self.frame.begin(keep_prev);
        // Always kept, unlike `frame`: a query while this frame builds
        // answers from the last one, and this is what it answers from.
        self.places.begin(true);
        // The core's counter, not one of this store's own (backlog AR45).
        self.frame_no = frame_no;
        self.maintenance_pending = true;
        if !self.maintenance_after_render {
            self.finish_maintenance(fs);
        }
    }

    pub(crate) fn maintenance_after_render(&mut self, enabled: bool) {
        self.maintenance_after_render = enabled;
    }

    pub(crate) fn finish_maintenance(&mut self, fs: &mut FontSystem) {
        if !std::mem::take(&mut self.maintenance_pending) {
            return;
        }
        if !self.moving_labels.is_empty() && self.frame_no.is_multiple_of(8) {
            self.trim_moving_labels(fs);
        }
        if let Some(cutoff) = crate::retain::sweep_cutoff(self.frame_no) {
            let mut freed = 0usize;
            self.entries.retain(|_, e| {
                let keep = e.last_used() >= cutoff;
                if !keep {
                    freed += e.bytes();
                }
                keep
            });
            self.bytes -= freed;
            // The shape-run cache makes single-line reshapes ~free while
            // editing; trim it so long sessions don't grow unboundedly.
            fs.shape_run_cache.trim(2);
        }
        // The clock above frees what nobody has shown for five seconds;
        // the budget frees what a stream of new text piles up faster than
        // that (backlog C16).
        self.evict_to_budget(fs);
    }

    fn trim_moving_labels(&mut self, fs: &mut FontSystem) {
        // Keep at least eight frames for a direction change. Look only at
        // moving rows, even if a whole document is resident in the cache.
        let cutoff = self.frame_no.saturating_sub(8);
        let mut freed = 0;
        self.moving_labels.retain(|key| {
            let Some(Entry::Run(row)) = self.entries.get(key) else {
                return false;
            };
            if row.label_use != LabelUse::Moving {
                return false;
            }
            if row.last_used >= cutoff || self.caret_rows.recent.contains(&Some(*key)) {
                return true;
            }
            freed += row.bytes;
            self.entries.remove(key);
            false
        });
        self.bytes -= freed;
        self.recycled_bytes += freed;
        // The word cache is shared with the shaper. Age it with the stream
        // too, or its copies of old words outlive many screens of rows.
        if freed != 0 && self.recycled_bytes >= 2 << 20 {
            fs.shape_run_cache.trim(0);
            self.recycled_bytes = 0;
        }
    }

    /// A frame built again from the last tree (backlog C138): the text
    /// list stays, since the tree's text nodes index it, and only where
    /// the runs are drawn starts over, as `begin_frame` starts it.
    pub(crate) fn begin_reframe(&mut self) {
        self.places.begin(true);
    }

    /// Drops every shaped entry, to shape again on its next draw: the
    /// weights a family is asked at changed under them.
    pub(crate) fn forget_shaped(&mut self) {
        self.entries.clear();
        self.caret_rows = CaretRows::default();
        self.label_misses.clear();
        self.moving_labels.clear();
        self.recycled_labels.clear();
        self.recycled_bytes = 0;
        self.bytes = 0;
    }

    /// Recycle the oldest caret row on a nearby miss. Test last use
    /// independently of the caret history. Another node may still draw
    /// this version, or a query may read it from the previous frame.
    fn take_caret_row(
        &mut self,
        incoming: u64,
        content: &str,
        style: &TextStyle,
    ) -> Option<CachedText> {
        let key = self.caret_rows.recent.last().copied().flatten()?;
        if style.wrap != TextWrap::None
            || style.ellipsis
            || style.initial_letter >= 2
            || content.len() >= LONG_LINE_BYTES
        {
            return None;
        }
        let old = self.run(key)?;
        if !old.fixed_layout
            || old.last_used >= self.frame_no.saturating_sub(1)
            || !nearby_edit(&old.content, content)
            || has_line_break(content)
            || self.caret_rows.recycled.contains(&incoming)
        {
            return None;
        }
        let row = self.recycle_run(key)?;
        self.caret_rows.recycle_oldest(key);
        Some(row)
    }

    fn take_label(
        &mut self,
        incoming: u64,
        content: &str,
        style: &TextStyle,
    ) -> Option<CachedText> {
        let slot = self.frame.len();
        // Bound the history independently of document length. Longer text
        // and multiline edits have different storage and reuse patterns.
        if slot >= 1024
            || content.len() > 256
            || style.initial_letter >= 2
            || has_line_break(content)
        {
            return None;
        }
        // Remember evicted keys in a bounded, direct-mapped history. On
        // revisiting a value (a repeating animation, or scrolling back),
        // admit it to the ordinary cache and break the streak of misses.
        // Leave undo/redo decisions to the caret history too.
        const HISTORY: usize = 4096;
        let tag = label_history_tag(incoming, slot, content);
        if self.recycled_labels.get(tag as usize % HISTORY) == Some(&tag)
            || self.caret_rows.recycled.contains(&incoming)
        {
            return None;
        }
        if slot >= self.label_misses.len() {
            self.label_misses
                .resize_with(slot + 1, LabelMisses::default);
        }
        let history = &mut self.label_misses[slot];
        let (key, replaced_at) = history.push(self.frame_no, incoming)?;
        // Short text undergoing caret queries also passes through here.
        // Let the longer caret history control recycling for those rows.
        if self.caret_rows.recent.contains(&Some(key)) {
            return None;
        }
        let old = self.run(key)?;
        // A counter may hold each value for several frames. Recycle only
        // when the old value was last used just before its replacement.
        // Since that replacement predates this frame, even the previous
        // frame keeps its layouts. A later lookup promotes the old value.
        if old.last_used.checked_add(1) != Some(replaced_at)
            || !related_labels(&old.content, content)
        {
            return None;
        }
        let row = self.recycle_run(key)?;
        self.recycled_labels.resize(HISTORY, 0);
        let tag = label_history_tag(key, slot, &row.content);
        self.recycled_labels[tag as usize % HISTORY] = tag;
        Some(row)
    }

    // Both streams can keep the layout cache under budget indefinitely.
    // Count their discarded layouts together when aging the word cache.
    fn recycle_run(&mut self, key: u64) -> Option<CachedText> {
        let Entry::Run(row) = self.entries.remove(&key)? else {
            unreachable!("only a checked run can be recycled")
        };
        self.bytes -= row.bytes;
        self.recycled_bytes += row.bytes;
        Some(row)
    }

    fn run_storage(
        &mut self,
        key: u64,
        content: &str,
        style: &TextStyle,
        label: bool,
    ) -> RunStorage {
        let mut buffer = new_buffer(style, self.scale);
        if let Some(mut old) = self.take_caret_row(key, content, style).or_else(|| {
            if label {
                self.take_label(key, content, style)
            } else {
                None
            }
        }) {
            // Every layout is invalidated. A plain label can retain its
            // unchanged words. The shaper drains old layout glyph vectors.
            buffer.lines = old.buffer.lines;
            old.glyphs.clear();
            old.deco.clear();
            old.span_deco.clear();
            RunStorage {
                buffer,
                glyphs: old.glyphs,
                deco: old.deco,
                span_deco: old.span_deco,
            }
        } else {
            buffer.lines.reserve_exact(1);
            RunStorage {
                buffer,
                glyphs: Vec::new(),
                deco: Vec::new(),
                span_deco: Vec::new(),
            }
        }
    }

    /// Inserts a fresh entry, charging it to the budget.
    fn insert(&mut self, key: u64, entry: Entry) {
        self.bytes += entry.bytes();
        if let Some(old) = self.entries.insert(key, entry) {
            self.bytes -= old.bytes();
        }
    }

    /// The shaped run under `key`, if the entry there is one.
    fn run(&self, key: u64) -> Option<&CachedText> {
        self.entries.get(&key)?.run()
    }

    fn run_mut(&mut self, key: u64) -> Option<&mut CachedText> {
        self.entries.get_mut(&key)?.run_mut()
    }

    /// The long line under `key`, if the entry there is one.
    fn long(&self, key: u64) -> Option<&LongLine> {
        self.entries.get(&key)?.long()
    }

    fn long_mut(&mut self, key: u64) -> Option<&mut LongLine> {
        self.entries.get_mut(&key)?.long_mut()
    }

    pub(crate) fn style_key(content: &str, style: &TextStyle, scale: f32) -> u64 {
        // The content (word-wide past a few bytes, backlog C43) and the
        // shaping-relevant style bits (color excluded).
        let mut h = crate::key::mix_content(crate::key::FNV_OFFSET, content.as_bytes());
        let mut mix = |bytes: &[u8]| h = crate::key::fnv(h, bytes);
        mix(&style.size.to_bits().to_le_bytes());
        mix(&style.line_height.to_bits().to_le_bytes());
        mix(&scale.to_bits().to_le_bytes());
        mix(&[style.wrap as u8, style.ellipsis as u8]);
        mix(&style.max_lines.to_le_bytes());
        mix(&style.initial_letter.to_le_bytes());
        let (tag, font) = match style.family {
            FontFamily::Sans => (0u8, 0u64),
            FontFamily::Serif => (1, 0),
            FontFamily::Mono => (2, 0),
            FontFamily::Custom(id) => (3, id.to_ffi()),
        };
        mix(&[tag]);
        mix(&font.to_le_bytes());
        for (t, v) in style.features.iter() {
            mix(t);
            mix(&v.to_le_bytes());
        }
        // Paint only, but a decorated text is a different entry: the
        // decoration rects are built beside the glyph templates — and
        // their shape and colour with them (backlog K4).
        // Bold is a different face, so a different shape.
        mix(&[style.bold as u8]);
        mix(&[
            style.underline as u8,
            style.strikethrough as u8,
            style.underline_style as u8,
            style.underline_color.is_some() as u8,
        ]);
        if let Some(c) = style.underline_color {
            mix(&c.to_hex().to_le_bytes());
        }
        h
    }

    /// Shapes (or reuses) the buffer for `content` in `style`; returns its
    /// cache key. Shared by text nodes and measurement, so measuring a
    /// string and then drawing it shapes once.
    fn intern(
        &mut self,
        content: &str,
        style: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
    ) -> u64 {
        let key = Self::style_key(content, style, self.scale);
        self.intern_keyed(key, content, style, res, fs, false)
    }

    /// [`Self::intern`] under a key already computed.
    fn intern_keyed(
        &mut self,
        key: u64,
        content: &str,
        style: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
        label: bool,
    ) -> u64 {
        let frame_no = self.frame_no;
        if !self.entries.contains_key(&key) {
            self.shaped += 1;
            let mut storage = self.run_storage(key, content, style, label);
            // At the family's regular (or its bold, F150), as a span or a
            // cell is: a family with no 400 face asked at 400 falls back
            // to another family (F100).
            let attrs = res.weights_of(style.family).apply(
                Attrs::new()
                    .family(res.family_of(style.family))
                    .font_features(cosmic_features(&style.features)),
                style.bold,
            );
            let updated = match &mut storage.buffer.lines[..] {
                [line] if label => line.try_update_label(fs, content, &attrs),
                _ => false,
            };
            if !updated {
                storage
                    .buffer
                    .set_text(&one_paragraph(content), &attrs, Shaping::Advanced, None);
            }
            storage.span_deco.reserve_exact(1);
            storage.span_deco.push(SpanDeco::of_style(style));
            let mut entry = CachedText::new(storage, content.to_string(), style, fs, frame_no);
            if label && content.len() <= 256 && !has_line_break(content) {
                entry.label_use = LabelUse::Slot(self.frame.len() as u32);
            }
            self.insert(key, Entry::Run(entry));
        }
        let entry = self.entries.get_mut(&key).expect("just inserted");
        if label
            && let Entry::Run(row) = entry
            && row.last_used < frame_no
        {
            let slot = self.frame.len() as u32;
            row.label_use = match row.label_use {
                // A revisit after a gap gets normal retention. One shift
                // alone can be a new heading above a stationary document.
                _ if row.last_used + 1 < frame_no => LabelUse::Ordinary,
                LabelUse::Slot(s) if s != slot => LabelUse::Shifted(slot),
                LabelUse::Shifted(s) if s != slot => {
                    self.moving_labels.push(key);
                    LabelUse::Moving
                }
                state => state,
            };
        }
        entry.touch(frame_no);
        key
    }

    /// The colour one of this frame's texts is painted in, for the
    /// devtools inspector.
    pub(crate) fn frame_color(&self, id: TextId) -> Color {
        self.frame[id.0 as usize].color
    }

    /// The content of one of this frame's texts (spans concatenated).
    pub(crate) fn content(&self, id: TextId) -> &str {
        let key = self.frame[id.0 as usize].cache_key;
        self.entries.get(&key).map_or("", |e| e.content())
    }

    /// Identity of this exact shaped layout. Rewrapping, eviction and a
    /// font change all retire it. Long lines can shape chunks on demand
    /// and have no single stable layout, so are always read afresh.
    pub(crate) fn access_layout(&self, id: TextId) -> Option<u64> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let frame = self.frame.get(id.0 as usize)?;
        let Entry::Run(e) = self.entries.get(&frame.cache_key)? else {
            return None;
        };
        Some(
            *e.access
                .get_or_init(|| NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)),
        )
    }

    /// Appends the access runs of one of this frame's texts, as `src`
    /// places them (a custom editor's `line`s are read this way): a run's
    /// laid-out lines, or a long line's rows of the chunks it has shaped —
    /// one that never showed is not walked, the way a tall document's
    /// off-screen lines are not. Every `break-spaces` text is a long line.
    pub(crate) fn access_runs(
        &self,
        id: TextId,
        src: crate::access::RunSource,
        writer: &mut crate::access::RunWriter<'_>,
    ) {
        use crate::access::{RowGlyphs, push_row_runs};
        let Some(ft) = self.frame.get(id.0 as usize) else {
            return;
        };
        let line = match self.entries.get(&ft.cache_key) {
            Some(Entry::Run(e)) => {
                crate::access::runs_of_buffer(&e.buffer, src, writer, |i| e.shift(i));
                return;
            }
            Some(Entry::Long(line)) => line,
            None => return,
        };
        let whole = [RowStart { byte: 0, x: 0.0 }];
        for (i, c) in line.chunks.iter().enumerate() {
            let Some(run) = c
                .width
                .and_then(|_| self.run(c.key))
                .and_then(|e| e.buffer.layout_runs().next())
            else {
                continue;
            };
            // Wrapped, the chunk's rows from where its first begins;
            // else one row at its place along the line.
            let (rows, row0, head_x) = match (line.wrap_w, line.starts.get(i)) {
                (Some(_), Some(&(row0, head_x))) if !c.rows.is_empty() => {
                    (&c.rows[..], row0, head_x)
                }
                (Some(_), _) => continue,
                (None, _) => (&whole[..], 0, line.prefix[i]),
            };
            for (r, rs) in rows.iter().enumerate() {
                let hi = rows.get(r + 1).map_or(usize::MAX, |n| n.byte as usize);
                let a = run.glyphs.partition_point(|g| g.start < rs.byte as usize);
                let b = run.glyphs.partition_point(|g| g.start < hi).max(a);
                if a == b {
                    continue;
                }
                let last = i + 1 == line.chunks.len() && r + 1 == rows.len();
                push_row_runs(
                    &RowGlyphs {
                        glyphs: &run.glyphs[a..b],
                        text: run.text,
                        line: 0,
                        top: (row0 as usize + r) as f32 * line.line_h,
                        height: line.line_h,
                        rtl: run.rtl,
                        dx: if r == 0 { head_x } else { 0.0 } - rs.x,
                        base: c.start,
                        newline: last && src.newline_after_last,
                    },
                    &src,
                    writer,
                );
            }
        }
    }

    /// The cache key and colour behind one of the *previous* frame's texts
    /// — what a departing subtree keeps instead of its `TextId`, which
    /// indexes a list rebuilt every frame. The subtree is copied out of the
    /// previous frame's tree, so this is the list its ids belong to (see
    /// [`crate::depart`]).
    pub(crate) fn prev_frame_text(&self, id: TextId) -> (u64, Color) {
        match self.frame.prev().get(id.0 as usize) {
            Some(t) => (t.cache_key, t.color),
            None => (0, Color::TRANSPARENT),
        }
    }

    /// Registers an already-shaped buffer as one of this frame's texts, by
    /// the cache key [`Self::frame_text`] handed out. None once the entry
    /// has been evicted — a ghost older than the cache draws no text
    /// rather than a wrong one. Touching it here keeps it alive for as
    /// long as something still draws it.
    pub(crate) fn readd(&mut self, cache_key: u64, color: Color) -> Option<TextId> {
        let frame_no = self.frame_no;
        let e = self.entries.get_mut(&cache_key)?;
        e.touch(frame_no);
        let cache_key = if e.long().is_some() {
            self.claim_long(cache_key)
        } else {
            cache_key
        };
        self.frame.push(FrameText { cache_key, color });
        Some(TextId((self.frame.len() - 1) as u32))
    }

    /// Registers a text for this frame, shaping (or reusing) its buffer.
    pub fn add(
        &mut self,
        content: &str,
        style: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
    ) -> TextId {
        // The one place the long/short decision is made: the entry's
        // variant carries it from here.
        let key = if could_be_long(content.len(), style) {
            let key = self.intern_any(content, style, res, fs);
            self.claim_long(key)
        } else {
            let key = Self::style_key(content, style, self.scale);
            self.intern_keyed(key, content, style, res, fs, true)
        };
        self.frame.push(FrameText {
            cache_key: key,
            color: style.color_or_default(),
        });
        TextId((self.frame.len() - 1) as u32)
    }

    /// The key a node drawing the entry `key` holds it by. A run is
    /// shared, re-wrapped to each node as it is drawn; a long line's rows
    /// are the line's own and every query reads them, so the first node
    /// of a frame takes the line and each further one a copy of its own —
    /// the n-th node the n-th copy, so a frame like the last finds the
    /// copies it made laid out already. The copies share the chunks'
    /// shaped runs. Without it one `break-spaces` file open in two panes
    /// of different widths would draw and answer at the width laid out last.
    #[inline(never)]
    fn claim_long(&mut self, key: u64) -> u64 {
        let frame_no = self.frame_no;
        let mut at = key;
        let mut n = 0u64;
        loop {
            match self.entries.get_mut(&at) {
                Some(Entry::Long(l)) if l.claimed != frame_no => {
                    l.claimed = frame_no;
                    l.last_used = frame_no;
                    return at;
                }
                // A run is never a long line's copy: its key is.
                Some(Entry::Run(_)) if n == 0 => return key,
                Some(_) => {}
                None => {
                    let Some(line) = self.long(key) else {
                        return key;
                    };
                    let mut copy = line.clone();
                    copy.claimed = frame_no;
                    copy.last_used = frame_no;
                    self.insert(at, Entry::Long(copy));
                    return at;
                }
            }
            n += 1;
            at = crate::key::fnv(key ^ COPY_SALT, &n.to_le_bytes());
        }
    }

    /// Interns `content` as the long line it is or the run it is, one
    /// hash either way: a text that could be long by its length and style
    /// is looked up under both keys before its bytes are scanned for a
    /// line break, so the steady state of a megabyte line is its hash and
    /// two lookups.
    fn intern_any(
        &mut self,
        content: &str,
        style: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
    ) -> u64 {
        if !could_be_long(content.len(), style) {
            return self.intern(content, style, res, fs);
        }
        let key = Self::style_key(content, style, self.scale);
        let long_key = key ^ LONG_SALT;
        let frame_no = self.frame_no;
        if let Some(e) = self.entries.get_mut(&long_key) {
            e.touch(frame_no);
            return long_key;
        }
        if let Some(e) = self.entries.get_mut(&key) {
            e.touch(frame_no);
            return key;
        }
        if has_line_break(content) || content.len() < LONG_LINE_BYTES && has_rtl(content) {
            self.intern_keyed(key, content, style, res, fs, false)
        } else {
            self.build_long(long_key, content.to_string(), Vec::new(), style, res, fs)
        }
    }

    /// The rich counterpart of [`Self::intern_any`]: a paragraph past the
    /// threshold with no line break is a long line whose chunks are rich
    /// runs; its content is concatenated only when the line
    /// is built.
    fn intern_rich_any(
        &mut self,
        spans: &[Span<'_>],
        base: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
    ) -> u64 {
        let len: usize = spans.iter().map(|s| s.text.len()).sum();
        if !could_be_long(len, base) {
            return self.intern_rich(spans, base, res, fs);
        }
        let key = Self::rich_key(spans.iter().copied(), base, self.scale);
        let long_key = key ^ LONG_SALT;
        let frame_no = self.frame_no;
        if let Some(e) = self.entries.get_mut(&long_key) {
            e.touch(frame_no);
            return long_key;
        }
        if let Some(e) = self.entries.get_mut(&key) {
            e.touch(frame_no);
            return key;
        }
        // A sized span makes a line as tall as it is, which the long
        // line's one estimated row height cannot follow: shaped whole.
        if spans
            .iter()
            .any(|s| has_line_break(s.text) || s.size.is_some())
            || len < LONG_LINE_BYTES && spans.iter().any(|s| has_rtl(s.text))
        {
            return self.intern_rich_keyed(key, spans, base, res, fs);
        }
        let mut content = String::with_capacity(len);
        let mut owned = Vec::with_capacity(spans.len());
        for s in spans {
            let start = content.len();
            content.push_str(s.text);
            owned.push(OwnedSpan {
                start,
                end: content.len(),
                attrs: s.attrs_only(),
            });
        }
        self.build_long(long_key, content, owned, base, res, fs)
    }

    /// Builds the long line `content` is under `key` — plain, or rich
    /// with `spans` — shaping its first chunk for the line
    /// height and the advance the rest are estimated from; see
    /// [`LongLine`]. The callers have looked `key` up already.
    fn build_long(
        &mut self,
        key: u64,
        content: String,
        spans: Vec<OwnedSpan>,
        style: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
    ) -> u64 {
        let frame_no = self.frame_no;
        let wrap = style.wrap;
        let style = &TextStyle {
            wrap: TextWrap::None,
            ..*style
        };
        let scale = self.scale;
        let chunks: Vec<Chunk> = chunk_ranges(&content)
            .into_iter()
            .map(|(start, end)| Chunk {
                start,
                end,
                key: if spans.is_empty() {
                    Self::style_key(&content[start..end], style, scale)
                } else {
                    // Hash all chunks directly. Only a chunk we shape needs a span vector.
                    Self::rich_key(chunk_spans(&content, &spans, start, end), style, scale)
                },
                width: None,
                tab: None,
                rows: Vec::new(),
            })
            .collect();
        // The first chunk is shaped now: the line's height and the mean
        // advance the estimates need come from it.
        let (w0, line_h) = match chunks.first() {
            Some(c) => {
                let k = self.shape_chunk(&content, &spans, c.start, c.end, style, res, fs);
                let e = self.run(k).expect("just interned");
                (e.intrinsic.w, e.buffer.metrics().line_height)
            }
            None => (0.0, style.line_height * self.scale),
        };
        let avg = chunks
            .first()
            .map_or(0.0, |c| w0 / (c.end - c.start).max(1) as f32);
        let mut line = LongLine {
            content,
            spans,
            style: *style,
            wrap,
            wrap_w: None,
            starts: Vec::new(),
            chunks,
            prefix: Vec::new(),
            line_h,
            avg,
            last_used: frame_no,
            claimed: u64::MAX,
            laid_rows: 1,
            asked_rows: u32::MAX,
            bytes: 0,
        };
        if let Some(c) = line.chunks.first_mut() {
            c.width = Some(w0);
        }
        line.reprefix();
        line.bytes = ENTRY_BASE_BYTES
            + line.content.len()
            + line.chunks.len() * 48
            + line.spans.len() * std::mem::size_of::<OwnedSpan>();
        // A line long only by its `break-spaces` is one chunk
        // (`chunk_ranges`), shaped now: its first frame is laid out on the
        // rows it has, not on an estimate (RG68).
        self.insert(key, Entry::Long(line));
        key
    }

    /// Shapes (or touches) the run for `start..end` of a long line's
    /// content: a plain run, or a rich one of the spans that intersect
    /// the range. Returns its key.
    #[allow(clippy::too_many_arguments)]
    fn shape_chunk(
        &mut self,
        content: &str,
        spans: &[OwnedSpan],
        start: usize,
        end: usize,
        style: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
    ) -> u64 {
        if spans.is_empty() {
            self.intern(&content[start..end], style, res, fs)
        } else {
            let spans: Vec<_> = chunk_spans(content, spans, start, end).collect();
            self.intern_rich(&spans, style, res, fs)
        }
    }

    /// Makes sure chunk `i` of the long line `key` is shaped, and moves
    /// the prefix sums if its width was an estimate. Returns whether it
    /// shaped now — what tells a wrapped line its rows need breaking.
    fn ensure_chunk(&mut self, key: u64, i: usize, res: &Resources, fs: &mut FontSystem) -> bool {
        let (chunk_key, known) = {
            let c = &self.long(key).expect("a long line").chunks[i];
            (c.key, c.width)
        };
        let frame_no = self.frame_no;
        if known.is_some()
            && let Some(e) = self.run_mut(chunk_key)
        {
            e.last_used = frame_no;
            return false;
        }
        // Shaping now: the chunk's text and its spans rebased to the
        // slice, copied out so the line stays in the map meanwhile.
        let (text, spans, style, off_stops) = {
            let line = self.long(key).expect("a long line");
            let c = &line.chunks[i];
            let first = line.spans.partition_point(|s| s.end <= c.start);
            let spans: Vec<OwnedSpan> = line.spans[first..]
                .iter()
                .take_while(|s| s.start < c.end)
                .map(|s| OwnedSpan {
                    start: s.start.max(c.start) - c.start,
                    end: s.end.min(c.end) - c.start,
                    attrs: s.attrs,
                })
                .collect();
            let bytes = line.content.as_bytes();
            let off_stops = c.start > 0 && bytes[c.start - 1] != b'\t';
            (
                line.content[c.start..c.end].to_string(),
                spans,
                line.style,
                off_stops,
            )
        };
        let k = self.shape_chunk(&text, &spans, 0, text.len(), &style, res, fs);
        let w = self.run(k).expect("just interned").intrinsic.w;
        let tab = match off_stops && text.ends_with('\t') {
            true => self.chunk_tab(k, &text, &spans, &style, res, fs),
            false => None,
        };
        let line = self.long_mut(key).expect("just read");
        line.chunks[i].key = k;
        line.chunks[i].tab = tab;
        if line.chunks[i].width != Some(w) {
            line.chunks[i].width = Some(w);
            line.reprefix();
        }
        true
    }

    /// For a chunk that starts off the line's tab stops and ends in its one
    /// tab, shaped as `chunk`: where the tab starts in that run, and the
    /// stops' interval — the width of the tab shaped alone in its own
    /// span's style, which starts on a stop (backlog RG76). `None` for a
    /// right-to-left run, whose tab is not at its end.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn chunk_tab(
        &mut self,
        chunk: u64,
        text: &str,
        spans: &[OwnedSpan],
        style: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
    ) -> Option<(f32, f32)> {
        let at = text.len() - 1;
        let tab_x = {
            let run = self.run(chunk)?.buffer.layout_runs().next()?;
            if run.rtl {
                return None;
            }
            run.glyphs.iter().rev().find(|g| g.start == at)?.x
        };
        let alone = self.shape_chunk(text, spans, at, text.len(), style, res, fs);
        let every = self.run(alone)?.intrinsic.w;
        Some((tab_x, every))
    }

    /// Breaks the long line `key` into rows at `w` (physical px), or lays
    /// it as one row for `None`. Positions, not glyphs: each chunk's rows
    /// start where the previous chunk's last row ended; a shaped chunk
    /// breaks exactly ([`break_rows`]), one that never showed contributes
    /// the estimate its width is, corrected when it shapes — the way
    /// `prefix` is, so the height the scrollbar sees can move a little as
    /// chunks fill in.
    fn relayout_long(&mut self, key: u64, w: Option<f32>) {
        let Some(w) = w else {
            let line = self.long_mut(key).expect("a long line");
            line.wrap_w = None;
            line.starts.clear();
            for c in &mut line.chunks {
                c.rows.clear();
            }
            return;
        };
        let w = w.max(1.0);
        // Read every chunk's rows off its shaped run first — the runs and
        // the line are entries of one map — then write them back.
        let line = self.long(key).expect("a long line");
        let mut starts = Vec::with_capacity(line.chunks.len() + 1);
        starts.push((0, 0.0));
        // Rows counted to half what a `u32` holds (backlog FZ15): a long
        // line at a size past any screen breaks into more, and a row is
        // read back as `row + 1` and summed with another.
        const ROW_CAP: u32 = u32::MAX / 2;
        let (mut row, mut x) = (0u32, 0.0f32);
        let rows: Vec<Vec<RowStart>> = line
            .chunks
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let shaped = c.width.and_then(|_| self.run(c.key));
                let rows = match shaped {
                    Some(e) => {
                        let text = &line.content[c.start..c.end];
                        let (rows, end) = break_rows(&e.buffer, text, line.wrap, w, x);
                        row = row.saturating_add(rows.len() as u32 - 1).min(ROW_CAP);
                        // A tab the line places ends the chunk where the
                        // unwrapped line puts it, as a whole run's tab is
                        // measured before its rows are broken (RG76).
                        x = end + line.tab_shift(i);
                        rows
                    }
                    None => {
                        let est = x + c
                            .width
                            .unwrap_or_else(|| (c.end - c.start) as f32 * line.avg);
                        let added = (est / w).floor();
                        row = row.saturating_add(added as u32).min(ROW_CAP);
                        x = est - added * w;
                        Vec::new()
                    }
                };
                starts.push((row, x));
                rows
            })
            .collect();
        let line = self.long_mut(key).expect("a long line");
        line.wrap_w = Some(w);
        line.starts = starts;
        for (c, rows) in line.chunks.iter_mut().zip(rows) {
            c.rows = rows;
        }
    }

    /// A long line's size at `max_w` (physical px): one row clamped to it,
    /// or, when the style wraps and the line does not fit, its rows broken
    /// to it. Returns the physical size and the row count.
    fn long_size(&mut self, key: u64, max_w: Option<f32>) -> (Size, u32) {
        let (wrap, width, line_h, cur) = {
            let l = self.long(key).expect("a long line");
            (l.wrap, l.width(), l.line_h, l.wrap_w)
        };
        let target = match max_w {
            Some(w) if wrap != TextWrap::None && width > w + 0.5 => Some(w.max(1.0)),
            _ => None,
        };
        let differs = match (cur, target) {
            (None, None) => false,
            (Some(a), Some(b)) => (a - b).abs() > 0.5,
            _ => true,
        };
        if differs {
            self.relayout_long(key, target);
        }
        match target {
            Some(w) => {
                let rows = self.long(key).expect("a long line").rows();
                (Size::new(w, rows as f32 * line_h), rows)
            }
            None => (Size::new(max_w.map_or(width, |m| width.min(m)), line_h), 1),
        }
    }

    /// Measures `content` in `style` without adding a node: its unwrapped
    /// size, or with `max_w` (logical px) its size once wrapped to that
    /// width. The answer is what layout would give a text node with the
    /// same content and style at the current scale, `wrap` / `max_lines` /
    /// `ellipsis` included.
    pub fn measure(
        &mut self,
        content: &str,
        style: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
        max_w: Option<f32>,
    ) -> TextMetrics {
        let key = self.intern_any(content, style, res, fs);
        self.measure_any(key, fs, max_w)
    }

    /// `measure` for the entry under `key`, a long line or a run.
    fn measure_any(&mut self, key: u64, fs: &mut FontSystem, max_w: Option<f32>) -> TextMetrics {
        if self.long(key).is_some() {
            let scale = self.scale;
            // Without a width nothing is broken, and the layout the frame
            // holds is left as it is.
            let (size, lines) = match max_w {
                Some(m) => {
                    // Nor with one: the rows are put back for the node
                    // that drew the line, which queries read.
                    let held = self.long(key).expect("checked").wrap_w;
                    let measured = self.long_size(key, Some(m * scale));
                    if wrap_differs(held, self.long(key).expect("checked").wrap_w) {
                        self.relayout_long(key, held);
                    }
                    measured
                }
                None => {
                    let line = self.long(key).expect("checked");
                    (Size::new(line.width(), line.line_h), 1)
                }
            };
            return TextMetrics {
                width: size.w / scale,
                height: size.h / scale,
                lines,
            };
        }
        self.measure_key(key, fs, max_w)
    }

    /// `measure` for a rich-text paragraph.
    pub fn measure_rich(
        &mut self,
        spans: &[Span<'_>],
        base: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
        max_w: Option<f32>,
    ) -> TextMetrics {
        let key = self.intern_rich_any(spans, base, res, fs);
        self.measure_any(key, fs, max_w)
    }

    fn measure_key(&mut self, key: u64, fs: &mut FontSystem, max_w: Option<f32>) -> TextMetrics {
        let scale = self.scale;
        let (key, target) = self.laid_at(key, fs, max_w);
        let entry = self.run_mut(key).expect("just interned");
        let (mut m, lines) = entry.measure();
        if entry.clamp_w
            && let Some(t) = target
        {
            m.w = m.w.min(t);
        }
        TextMetrics {
            width: m.w / scale,
            height: m.h / scale,
            lines,
        }
    }

    /// Run `key` laid out at `max_w` (logical px) as layout would lay a
    /// node drawing it out, and the key of the entry that holds that
    /// layout, with its physical wrap width. A run a node has drawn keeps
    /// the rows it was drawn at: its `text_hit` and `caret_rect` read them
    /// until the next frame, which would only wrap them back. A query at
    /// another width lays out a copy at that width instead, kept for the
    /// next query there — between frames as well as within one, where
    /// RG72's claim is (backlog RG76).
    fn laid_at(&mut self, key: u64, fs: &mut FontSystem, max_w: Option<f32>) -> (u64, Option<f32>) {
        let scale = self.scale;
        let entry = self.run_mut(key).expect("just interned");
        let target = wrap_target(entry, max_w, scale);
        if entry.fixed_layout {
            return (key, target);
        }
        let key = if entry.claimed != u64::MAX && wrap_differs(entry.wrap, target) {
            self.wrap_copy(key, target, fs)
        } else {
            key
        };
        wrap_entry(self.run_mut(key).expect("just interned"), fs, target);
        (key, target)
    }

    /// Where byte `byte` of `content` in `style` lands once laid out at
    /// `max_w` (logical px; unwrapped without one), with no node drawing
    /// it: the caret rect `caret_at` would answer for a text node with
    /// that content and style wrapped at that width, from the text's own
    /// origin rather than the viewport's — zero wide, one line tall,
    /// logical px. Shaped through the text cache, as `measure` is.
    #[allow(clippy::too_many_arguments)]
    pub fn caret_in(
        &mut self,
        content: &str,
        style: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
        max_w: Option<f32>,
        byte: usize,
    ) -> Option<Rect> {
        let key = self.intern_any(content, style, res, fs);
        self.caret_in_any(key, fs, max_w, byte)
    }

    /// `caret_in` for a rich-text paragraph.
    #[allow(clippy::too_many_arguments)]
    pub fn caret_in_rich(
        &mut self,
        spans: &[Span<'_>],
        base: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
        max_w: Option<f32>,
        byte: usize,
    ) -> Option<Rect> {
        let key = self.intern_rich_any(spans, base, res, fs);
        self.caret_in_any(key, fs, max_w, byte)
    }

    /// `caret_in` for the entry under `key`, a long line or a run.
    fn caret_in_any(
        &mut self,
        key: u64,
        fs: &mut FontSystem,
        max_w: Option<f32>,
        byte: usize,
    ) -> Option<Rect> {
        let scale = self.scale;
        if self.long(key).is_some() {
            // Broken at the width and read, then the rows put back for
            // the node that drew the line, which queries read — as
            // `measure_any` does.
            let held = self.long(key).expect("checked").wrap_w;
            self.long_size(key, max_w.map(|m| m * scale));
            let line = self.long(key).expect("checked");
            let line_h = line.line_h;
            let at = self.long_caret_local(line, byte);
            if wrap_differs(held, self.long(key).expect("checked").wrap_w) {
                self.relayout_long(key, held);
            }
            let (x, y) = at?;
            return Some(Rect::new(x / scale, y / scale, 0.0, line_h / scale));
        }
        let (key, _) = self.laid_at(key, fs, max_w);
        let row = self.run(key)?;
        let (x, top, h) = row.caret_local(byte)?;
        if row.fixed_layout {
            self.caret_rows.visit(key);
        }
        Some(Rect::new(x / scale, top / scale, 0.0, h / scale))
    }

    /// Registers a rich-text paragraph for this frame. Spans shape as one
    /// flow, so wrapping crosses style boundaries correctly; past the
    /// long-line threshold the flow is chunked like a plain line's.
    pub fn add_rich(
        &mut self,
        spans: &[Span<'_>],
        base: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
    ) -> TextId {
        let key = self.intern_rich_any(spans, base, res, fs);
        let len = spans.iter().map(|s| s.text.len()).sum();
        let key = if could_be_long(len, base) {
            self.claim_long(key)
        } else {
            key
        };
        self.frame.push(FrameText {
            cache_key: key,
            color: base.color_or_default(),
        });
        TextId((self.frame.len() - 1) as u32)
    }

    fn intern_rich(
        &mut self,
        spans: &[Span<'_>],
        base: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
    ) -> u64 {
        let key = Self::rich_key(spans.iter().copied(), base, self.scale);
        self.intern_rich_keyed(key, spans, base, res, fs)
    }

    /// The cache key of a rich paragraph: the base style's, then every
    /// span's text and attributes in order. Never a plain text's key for
    /// the same content.
    fn rich_key<'a>(spans: impl Iterator<Item = Span<'a>>, base: &TextStyle, scale: f32) -> u64 {
        use crate::key::{mix_content, mix_word};

        let pair = |a: f32, b: f32| u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32);
        let mut key = Self::style_key("", base, scale) ^ 0x9e37_79b9_7f4a_7c15;
        for s in spans {
            // Frame the text explicitly. A span's attributes can otherwise
            // be indistinguishable from literal bytes in a longer span.
            key = mix_word(key, s.text.len() as u64);
            key = mix_content(key, s.text.as_bytes());
            // Highlighted editor rows have many short spans. Mix fixed
            // fields a word at a time without hashing padding or pointers.
            let flags = u64::from_le_bytes([
                s.bold as u8,
                s.italic as u8,
                s.color.is_some() as u8,
                s.underline as u8,
                s.strikethrough as u8,
                s.bg.is_some() as u8,
                s.underline_style as u8,
                s.underline_color.is_some() as u8,
            ]);
            key = mix_word(key, flags);
            key = mix_word(key, pair(s.bg_radius, s.bg_pad));
            let (tag, font) = match s.family {
                None => (0u64, 0),
                Some(FontFamily::Sans) => (1, 0),
                Some(FontFamily::Serif) => (2, 0),
                Some(FontFamily::Mono) => (3, 0),
                Some(FontFamily::Custom(id)) => (4, id.to_ffi()),
            };
            let size = s.size.map_or(0, |px| (1 << 32) | u64::from(px.to_bits()));
            key = mix_word(key, (tag << 40) | size);
            key = mix_word(key, font);
            for c in [s.color, s.bg, s.underline_color].into_iter().flatten() {
                key = mix_word(key, pair(c.r, c.g));
                key = mix_word(key, pair(c.b, c.a));
            }
        }
        key
    }

    /// [`Self::intern_rich`] under a key already computed.
    fn intern_rich_keyed(
        &mut self,
        key: u64,
        spans: &[Span<'_>],
        base: &TextStyle,
        res: &Resources,
        fs: &mut FontSystem,
    ) -> u64 {
        let frame_no = self.frame_no;
        let scale = self.scale;
        if !self.entries.contains_key(&key) {
            let family = res.family_of(base.family);
            let weights = res.weights_of(base.family);
            let features = cosmic_features(&base.features);
            // Once one span has a size of its own every span carries its
            // metrics: cosmic-text makes a line as tall as the tallest
            // glyph that names its own, so a line holding only a smaller
            // span would otherwise come out shorter than the paragraph's.
            let sized = spans.iter().any(|s| s.size.is_some());
            let mut content = String::with_capacity(spans.iter().map(|s| s.text.len()).sum());
            for span in spans {
                content.push_str(span.text);
            }
            let metrics_of = |size: Option<f32>| {
                let size = size.unwrap_or(base.size);
                let ratio = if base.size > 0.0 {
                    base.line_height / base.size
                } else {
                    1.0
                };
                shaper_metrics(size * scale, size * ratio * scale)
            };
            // Each span's index rides its glyphs as metadata, which is how
            // the decoration rects find their span after layout. A span
            // with a face of its own is shaped in it, at its weights.
            // one_paragraph preserves byte offsets, including at span boundaries.
            let mut end = 0;
            let mut storage = self.run_storage(key, &content, base, false);
            storage.buffer.set_rich_text_ranges(
                &one_paragraph(&content),
                spans.iter().enumerate().map(|(i, s)| {
                    let (family, weights) = match s.family {
                        Some(f) => (res.family_of(f), res.weights_of(f)),
                        None => (family, weights),
                    };
                    let mut attrs = s
                        .attrs(family, weights)
                        .font_features(features.clone())
                        .metadata(i);
                    // A bold paragraph's spans are bold: a span cannot be
                    // lighter than its text (backlog F150).
                    if base.bold && !s.bold {
                        attrs = weights.apply(attrs, true);
                    }
                    if sized {
                        attrs = attrs.metrics(metrics_of(s.size));
                    }
                    let start = end;
                    end += s.text.len();
                    (attrs, start..end)
                }),
                &{
                    let attrs = weights.apply(
                        Attrs::new().family(family).font_features(features.clone()),
                        base.bold,
                    );
                    if sized {
                        attrs.metrics(metrics_of(None))
                    } else {
                        attrs
                    }
                },
                Shaping::Advanced,
                None,
            );
            let mut start = 0u32;
            if storage.span_deco.capacity() == 0 {
                storage.span_deco.reserve_exact(spans.len());
            }
            storage.span_deco.extend(spans.iter().map(|s| SpanDeco {
                start: {
                    let at = start;
                    start += s.text.len() as u32;
                    at
                },
                color: s.color.map(shaped_color),
                underline: s.underline || base.underline,
                // The span's own where it says, else the paragraph's.
                underline_color: s.underline_color.or(base.underline_color),
                underline_style: if s.underline {
                    s.underline_style
                } else {
                    base.underline_style
                },
                strikethrough: s.strikethrough || base.strikethrough,
                bg: s.bg,
                bg_radius: s.bg_radius,
                bg_pad: s.bg_pad,
            }));
            let entry = CachedText::new(storage, content, base, fs, frame_no);
            self.insert(key, Entry::Run(entry));
        }
        self.entries
            .get_mut(&key)
            .expect("just inserted")
            .touch(frame_no);
        key
    }

    /// The shaped run behind one of this frame's texts; callers have
    /// already taken the long line's path when it is one.
    fn entry_mut(&mut self, id: TextId) -> &mut CachedText {
        let key = self.frame[id.0 as usize].cache_key;
        self.run_mut(key).expect("frame text missing from cache")
    }

    /// Wraps text `id`'s run to the available width during layout.
    /// The first node of a frame claims it; one
    /// asking another width the same frame moves to a copy of its own.
    fn ensure_wrap(&mut self, id: TextId, max_w_logical: f32, fs: &mut FontSystem) {
        let (scale, frame_no) = (self.scale, self.frame_no);
        let entry = self.entry_mut(id);
        if entry.fixed_layout {
            return;
        }
        let target = wrap_target(entry, Some(max_w_logical), scale);
        if entry.claimed == frame_no && wrap_differs(entry.claimed_wrap, target) {
            self.own_wrap(id, target, fs);
            return;
        }
        entry.claimed = frame_no;
        entry.claimed_wrap = target;
        wrap_entry(entry, fs, target);
    }

    /// `ensure_wrap` for a node drawing a run another node of this frame
    /// wrapped to another width — the same label in two panes: the node
    /// takes the copy of the run at its width, made the first time and
    /// found by width after, so each answers `text_hit` and `caret_rect`
    /// at its own rows and neither re-wraps the other's (a
    /// long line's twin is [`Self::claim_long`]). Off the path every other
    /// text takes: a copy costs a buffer clone once and a lookup a frame.
    #[inline(never)]
    fn own_wrap(&mut self, id: TextId, target: Option<f32>, fs: &mut FontSystem) {
        let frame_no = self.frame_no;
        let key = self.frame[id.0 as usize].cache_key;
        let copy = self.wrap_copy(key, target, fs);
        self.frame[id.0 as usize].cache_key = copy;
        let entry = self.run_mut(copy).expect("just made");
        entry.claimed = frame_no;
        entry.claimed_wrap = target;
    }

    /// The copy of run `key` laid out at `target`, made the first time a
    /// width asks for it and found by width after: what a second node
    /// drawing the run at another width ([`Self::own_wrap`]) and a
    /// `measure_text` at a width no node drew it at ([`Self::measure_key`])
    /// lay out instead of the run a node drew.
    #[inline(never)]
    fn wrap_copy(&mut self, key: u64, target: Option<f32>, fs: &mut FontSystem) -> u64 {
        let frame_no = self.frame_no;
        // By the half pixel `wrap_differs` tells widths apart by.
        let slot = target.map_or(u64::MAX, |t| (t * 2.0).round() as u64);
        let copy = crate::key::fnv(key ^ COPY_SALT, &slot.to_le_bytes());
        if self.run(copy).is_none() {
            let fork = self.run(key).expect("a run").fork(frame_no);
            self.insert(copy, Entry::Run(fork));
        }
        let entry = self.run_mut(copy).expect("just made");
        entry.last_used = frame_no;
        wrap_entry(entry, fs, target);
        copy
    }

    /// Emits positioned glyph quads for a laid-out text node.
    /// `origin` and `node` are logical; output quads are physical px. The
    /// rounded backgrounds it notes are clipped as its parent is, whatever
    /// its own box does (`JoinBg::outer`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn emit(
        &mut self,
        id: TextId,
        origin: Vec2,
        node: Size,
        clip: Clip,
        clip_id: ClipId,
        clips: &mut Vec<Clip>,
        res: &Resources,
        fs: &mut FontSystem,
        atlas: &mut GlyphAtlas,
        out: &mut Vec<Quad>,
        sel: Option<((usize, usize), Color)>,
    ) {
        let from = self.joins.len();
        self.emit_text(
            id, origin, node, clip, clip_id, clips, res, fs, atlas, out, sel,
        );
        if self.joins.len() == from {
            return;
        }
        // The box a long line or an overflowing text clips to, as
        // `emit_text` works it out.
        let key = self.frame[id.0 as usize].cache_key;
        let clamps = match self.entries.get(&key) {
            Some(Entry::Long(l)) => l.wrap == TextWrap::None,
            Some(Entry::Run(e)) => e.clamp_w,
            None => false,
        };
        let own = clamps.then(|| {
            let ox = crate::geom::snap_px(origin.x * self.scale);
            (ox, ox + (node.w * self.scale).ceil())
        });
        for j in &mut self.joins[from..] {
            j.outer = clip_id;
            j.own = own;
        }
    }

    /// `emit_text` for a long line, kept off the run's path: it draws the
    /// chunks inside the clip plus one either side, shaping them now if
    /// this is the first time they show. Layout broke its
    /// rows at the node's final width (`wrapped`), and the line is this
    /// node's alone (`claim_long`).
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn emit_long(
        &mut self,
        key: u64,
        node: Size,
        ox: f32,
        oy: f32,
        nudge: Vec2,
        color: Color,
        clip: Clip,
        clip_id: ClipId,
        clips: &mut Vec<Clip>,
        res: &Resources,
        fs: &mut FontSystem,
        atlas: &mut GlyphAtlas,
        out: &mut Vec<Quad>,
        sel: Option<((usize, usize), Color)>,
    ) {
        let scale = self.scale;
        let line = self.long(key).expect("a long line");
        // A line that does not wrap owns its box, as a run that does not
        // does; one that wraps draws under its parent's clip, as a
        // wrapped run does, so a glyph overhanging a tight row is not cut
        // (the alpha.22 regression pass: every `break-spaces` text is a
        // long line).
        let (clip, clip_id) = if line.wrap == TextWrap::None {
            let own = Rect::new(ox, oy, (node.w * scale).ceil(), (node.h * scale).ceil());
            let clip = clip.intersect(own, crate::display::SQUARE);
            let vis = clip.visible();
            if vis.w <= 0.0 || vis.h <= 0.0 {
                return;
            }
            (clip, crate::display::intern_clip(clips, clip))
        } else {
            (clip, clip_id)
        };
        // What can show, in the glyphs' own space (ADR 0043).
        let vis = clip.visible();
        if let Some(((from, to), tint)) = sel {
            let rects = self.long_highlight(line, from, to);
            push_highlight(&rects, ox, oy, nudge, tint, clip_id, out);
        }
        if let Some(w) = line.wrap_w {
            self.emit_long_rows(
                key, w, ox, oy, nudge, color, clip, clip_id, res, fs, atlas, out,
            );
            return;
        }
        let (first, last) = {
            if line.chunks.is_empty() {
                return;
            }
            let a = line.chunk_at(vis.x - ox).saturating_sub(1);
            let b = (line.chunk_at(vis.x + vis.w - ox) + 1).min(line.chunks.len() - 1);
            (a, b)
        };
        for i in first..=last {
            self.ensure_chunk(key, i, res, fs);
        }
        let frame_no = self.frame_no;
        self.long_mut(key).expect("checked").last_used = frame_no;
        for i in first..=last {
            let (chunk_key, x) = {
                let line = self.long(key).expect("checked");
                (line.chunks[i].key, line.prefix[i])
            };
            let raster = &mut self.raster;
            let entry = self
                .entries
                .get_mut(&chunk_key)
                .and_then(Entry::run_mut)
                .expect("just ensured");
            emit_entry(
                entry,
                ox + x,
                oy,
                nudge,
                color,
                clip,
                clip_id,
                raster,
                fs,
                atlas,
                out,
                &mut self.joins,
            );
        }
    }

    /// [`Self::emit`]'s body.
    #[allow(clippy::too_many_arguments)]
    fn emit_text(
        &mut self,
        id: TextId,
        origin: Vec2,
        node: Size,
        clip: Clip,
        clip_id: ClipId,
        clips: &mut Vec<Clip>,
        res: &Resources,
        fs: &mut FontSystem,
        atlas: &mut GlyphAtlas,
        out: &mut Vec<Quad>,
        // `sel`: the bytes of this run the window's selection covers and
        // the colour to paint them under (ADR 0017). Resolved by the
        // caller, the only place that knows this run's ordinal in its
        // scope.
        sel: Option<((usize, usize), Color)>,
    ) {
        let FrameText {
            cache_key: key,
            color,
        } = self.frame[id.0 as usize];
        let scale = self.scale;
        let ox = crate::geom::snap_px(origin.x * scale);
        let oy = crate::geom::snap_px(origin.y * scale);
        // Where layout put the text, less where it is drawn: what a
        // background's edges are snapped from (`on_pixels`).
        let nudge = Vec2::new(origin.x * scale - ox, origin.y * scale - oy);
        // A long line is drawn by chunks, off the run's path (backlog
        // C19).
        if self.long(key).is_some() {
            self.emit_long(
                key, node, ox, oy, nudge, color, clip, clip_id, clips, res, fs, atlas, out, sel,
            );
            return;
        }
        let raster = &mut self.raster;
        let entry = self
            .entries
            .get_mut(&key)
            .and_then(Entry::run_mut)
            .expect("frame text missing from cache");

        // Layout claims the run at the available width. The measured box
        // may be narrower (ragged lines) or wider (overflow). Claiming
        // that width again would fork a run that neither the painter nor
        // the recorded text place uses. Only unlaid runs need a width.
        if !entry.fixed_layout && entry.claimed != self.frame_no {
            let target = wrap_target(entry, Some(node.w), scale);
            entry.claimed = self.frame_no;
            entry.claimed_wrap = target;
            wrap_entry(entry, fs, target);
        }

        // Overflowing modes own their box: a line that runs past the node's
        // width is clipped there rather than painted over siblings.
        let (clip, clip_id) = if entry.clamp_w {
            let own = Rect::new(ox, oy, (node.w * scale).ceil(), (node.h * scale).ceil());
            let clip = clip.intersect(own, crate::display::SQUARE);
            (clip, crate::display::intern_clip(clips, clip))
        } else {
            (clip, clip_id)
        };
        if let Some(((from, to), tint)) = sel {
            let rects = Self::run_highlight(entry, from, to);
            push_highlight(&rects, ox, oy, nudge, tint, clip_id, out);
        }
        emit_entry(
            entry,
            ox,
            oy,
            nudge,
            color,
            clip,
            clip_id,
            raster,
            fs,
            atlas,
            out,
            &mut self.joins,
        );
    }
}

/// A text's background rect at physical (`x`, `y`) with each edge
/// snapped to a whole pixel, so it meets another text's — the next run's,
/// the next row's — on a pixel line and not inside one, where each drew
/// part of the pixel and the two left a seam. A box is drawn where layout
/// put it, so a gap between two boxes is there at any scale, unless it
/// asks for this too (`pixelSnap`), from its layout rect.
///
/// The edges are snapped from where layout put them, `nudge` (layout's
/// origin less the drawn, snapped one) past `x` and `y`, so the next
/// text's edge, snapped from its own layout origin, lands on the same
/// pixel. From the drawn origin a row's rect ended a pixel into the next
/// row wherever their pitch was not whole pixels, and the join drew
/// twice.
fn on_pixels(x: f32, y: f32, w: f32, h: f32, nudge: Vec2) -> Rect {
    Rect::new(x + nudge.x, y + nudge.y, w, h).on_pixels()
}

/// Pushes selection rects as quads at a run's origin — before its glyphs,
/// so the text stays on top of its own highlight.
fn push_highlight(
    rects: &[Rect],
    ox: f32,
    oy: f32,
    nudge: Vec2,
    tint: Color,
    clip: ClipId,
    out: &mut Vec<Quad>,
) {
    for r in rects {
        out.push(Quad {
            rect: on_pixels(ox + r.x, oy + r.y, r.w, r.h, nudge),
            color: tint,
            border_color: Color::TRANSPARENT,
            radius: [0.0; 4],
            border_w: 0.0,
            blur: 0.0,
            kind: QuadKind::Solid,
            uv: [0; 4],
            clip,
        });
    }
}

impl TextSystem {
    /// `emit` for a wrapped long line: the chunks whose rows touch the
    /// clip, plus one either side, each drawn row by row from its
    /// unwrapped templates.
    #[allow(clippy::too_many_arguments)]
    fn emit_long_rows(
        &mut self,
        key: u64,
        w: f32,
        ox: f32,
        oy: f32,
        nudge: Vec2,
        color: Color,
        clip: Clip,
        clip_id: ClipId,
        res: &Resources,
        fs: &mut FontSystem,
        atlas: &mut GlyphAtlas,
        out: &mut Vec<Quad>,
    ) {
        let vis = clip.visible();
        let (first, last) = {
            let line = self.long(key).expect("a long line");
            let ra = ((vis.y - oy) / line.line_h).floor().max(0.0) as u32;
            let rb = ((vis.y + vis.h - oy) / line.line_h).floor().max(0.0) as u32;
            let Some((a, b)) = line.chunks_on_rows(ra, rb) else {
                return;
            };
            (a.saturating_sub(1), (b + 1).min(line.chunks.len() - 1))
        };
        let mut fresh = false;
        for i in first..=last {
            fresh |= self.ensure_chunk(key, i, res, fs);
        }
        if fresh {
            // A chunk shaped now moves every row after it — and the box
            // layout gave the line, which was the estimate's.
            self.relayout_long(key, Some(w));
            let line = self.long_mut(key).expect("checked");
            let rows = line.rows();
            if rows != line.laid_rows && rows != line.asked_rows {
                line.asked_rows = rows;
                self.owed = true;
            }
        }
        let frame_no = self.frame_no;
        self.long_mut(key).expect("checked").last_used = frame_no;
        for i in first..=last {
            let chunk_key = self.long(key).expect("checked").chunks[i].key;
            // The line and the chunk's run are two entries of one map, so
            // the pair is borrowed together; a chunk's key is never the
            // line's own (`LONG_SALT`).
            let [Some(Entry::Long(line)), Some(Entry::Run(entry))] =
                self.entries.get_disjoint_mut([&key, &chunk_key])
            else {
                continue;
            };
            let (row0, head_x) = line.starts[i];
            let chunk = &line.chunks[i];
            if chunk.rows.is_empty() {
                continue;
            }
            let raster = &mut self.raster;
            emit_entry_rows(
                entry,
                ox,
                oy + row0 as f32 * line.line_h,
                nudge,
                head_x,
                &chunk.rows,
                line.line_h,
                color,
                clip,
                clip_id,
                raster,
                fs,
                atlas,
                out,
                &mut self.joins,
            );
        }
    }
}

/// `emit_entry` for one chunk of a wrapped long line: the templates are
/// the chunk's unwrapped run, and each row's glyphs are shifted back by
/// where the row starts in it and down by the row. `oy` is the chunk's
/// first row; `head_x` where that row begins.
#[allow(clippy::too_many_arguments)]
fn emit_entry_rows(
    entry: &mut CachedText,
    ox: f32,
    oy: f32,
    nudge: Vec2,
    head_x: f32,
    rows: &[RowStart],
    line_h: f32,
    color: Color,
    clip: Clip,
    clip_id: ClipId,
    raster: &mut Raster,
    fs: &mut FontSystem,
    atlas: &mut GlyphAtlas,
    out: &mut Vec<Quad>,
    joins: &mut Vec<JoinBg>,
) {
    build_templates(entry, raster, fs, atlas, clip.transform.max_factor());
    // What can show, in the glyphs' own space (ADR 0043).
    let vis = clip.visible();
    // A decoration rect spans glyphs of the unwrapped run; the row a
    // glyph is on is decided by its byte, and a rect by its x — row `r`
    // covers `rows[r].x..rows[r + 1].x` of the run — so a rect a row
    // break falls inside is cut there, one piece a row, each shifted as
    // the row's glyphs are (backlog C42: a rich chunk's spans).
    let mut row_pieces = |d: &DecoTemplate, out: &mut Vec<Quad>| {
        let (x0, x1) = (d.x, d.x + d.w);
        for r in 0..rows.len() {
            let ra = rows[r].x;
            let rb = rows.get(r + 1).map_or(f32::INFINITY, |n| n.x);
            let (a, b) = (x0.max(ra), x1.min(rb));
            if b <= a {
                continue;
            }
            let dx = if r == 0 { head_x } else { 0.0 } - ra;
            let x = ox + a + dx;
            let y = oy + d.y + r as f32 * line_h;
            if y >= vis.y + vis.h {
                break;
            }
            if y + d.h <= vis.y || x >= vis.x + vis.w || x + (b - a) <= vis.x {
                continue;
            }
            let quad = Quad {
                rect: if d.under {
                    on_pixels(x, y, b - a, d.h, nudge)
                } else {
                    Rect::new(x, y, b - a, d.h)
                },
                color: d.color.unwrap_or(color),
                border_color: Color::TRANSPARENT,
                radius: [0.0; 4],
                border_w: 0.0,
                blur: 0.0,
                kind: QuadKind::Solid,
                clip: clip_id,
                uv: [0; 4],
            };
            // A background or a solid line is its rect; a wave or dots
            // are pieces built around it, as in `emit_entry`. A rounded
            // background is noted for the join pass (backlog F101).
            if d.under && d.radius > 0.0 {
                joins.push(JoinBg {
                    quad: out.len() as u32,
                    radius: d.radius,
                    outer: clip_id,
                    own: None,
                });
            }
            if d.under || d.style == UnderlineStyle::Solid {
                out.push(quad);
            } else {
                crate::deco::push_line(
                    out,
                    d.style,
                    x,
                    y,
                    b - a,
                    d.h,
                    d.color.unwrap_or(color),
                    clip_id,
                );
            }
        }
    };
    for d in entry.deco.iter().filter(|d| d.under) {
        row_pieces(d, out);
    }
    let mut r = 0usize;
    for g in &entry.glyphs {
        while r + 1 < rows.len() && g.byte >= rows[r + 1].byte {
            r += 1;
        }
        let dx = if r == 0 { head_x } else { 0.0 } - rows[r].x;
        let x = ox + g.x + dx;
        let y = oy + g.y + r as f32 * line_h;
        // Rows only go down: past the clip's bottom nothing comes back
        // once a row starts below it. A glyph's ink does not say so — a
        // `.` starts lower than the `0` after it, so a row the clip cuts
        // through would end at its first such glyph.
        if oy + r as f32 * line_h >= vis.y + vis.h {
            break;
        }
        // Both edges are inclusive, as the x test's are: a glyph whose ink
        // ends exactly at the clip's top or starts exactly at its bottom
        // has no pixel inside it, and which glyph that is depends on the
        // face the machine resolved `Mono` to (the alpha.12 Windows round
        // saw two, after C32 moved the face).
        if y >= vis.y + vis.h || y + g.h <= vis.y || x >= vis.x + vis.w || x + g.w <= vis.x {
            continue;
        }
        out.push(Quad {
            rect: Rect::new(x, y, g.w, g.h),
            color: g.color.unwrap_or(color),
            border_color: Color::TRANSPARENT,
            radius: [0.0; 4],
            border_w: 0.0,
            blur: 0.0,
            kind: g.kind,
            clip: clip_id,
            uv: g.uv,
        });
    }
    for d in entry.deco.iter().filter(|d| !d.under) {
        row_pieces(d, out);
    }
}

/// The rows a chunk's unwrapped run breaks into at width `w` when its
/// first row starts `head_x` in: greedy, at the break opportunities UAX
/// #14 gives (what cosmic-text's `WordOrGlyph` takes) or at every glyph
/// for `Glyph`, a piece wider than a row breaking by glyph, trailing
/// whitespace hanging past the edge as cosmic-text lets it — except under
/// `BreakSpaces`, where each whitespace character is a piece of its own
/// and takes its room like ink, so one that does not fit starts the next
/// row and none hangs (CSS's `break-spaces`, a break before the run too).
/// Returns the
/// row starts — the first is the chunk's own — and the x its last row
/// ends at. Positions are read left to right: a bidi run breaks by its
/// glyph order.
fn break_rows(
    buffer: &Buffer,
    text: &str,
    wrap: TextWrap,
    w: f32,
    head_x: f32,
) -> (Vec<RowStart>, f32) {
    let mut rows = vec![RowStart { byte: 0, x: 0.0 }];
    let Some(run) = buffer.layout_runs().next() else {
        return (rows, head_x);
    };
    let glyphs = run.glyphs;
    let blank = |g: &cosmic_text::LayoutGlyph| {
        text.get(g.start..g.end)
            .is_some_and(|s| s.chars().all(char::is_whitespace))
    };
    let spaces = wrap == TextWrap::BreakSpaces;
    let mut pieces: Vec<(usize, usize)> = Vec::new();
    match wrap {
        TextWrap::Word | TextWrap::BreakSpaces => {
            let mut at = 0usize;
            let mut piece = |from: usize, to: usize| {
                if !spaces {
                    pieces.push((from, to));
                    return;
                }
                // The trailing whitespace a break follows, a piece a
                // character: the break is before each of them as well.
                let ink = text[from..to].trim_end_matches(char::is_whitespace).len();
                if ink > 0 {
                    pieces.push((from, from + ink));
                }
                for (i, c) in text[from + ink..to].char_indices() {
                    let at = from + ink + i;
                    pieces.push((at, at + c.len_utf8()));
                }
            };
            for (i, _) in unicode_linebreak::linebreaks(text) {
                if i > at {
                    piece(at, i);
                    at = i;
                }
            }
            if at < text.len() {
                piece(at, text.len());
            }
        }
        TextWrap::Glyph | TextWrap::None => {
            pieces.extend(glyphs.iter().map(|g| (g.start, g.end)));
        }
    }
    let mut row_x0 = 0.0f32;
    let mut avail = w - head_x;
    let mut gi = 0usize;
    for (s, e) in pieces {
        let g0 = gi;
        while gi < glyphs.len() && glyphs[gi].start < e {
            gi += 1;
        }
        if g0 == gi {
            continue;
        }
        let piece = &glyphs[g0..gi];
        let x0 = piece[0].x;
        let ink_end = piece
            .iter()
            .rev()
            .find(|g| spaces || !blank(g))
            .map_or(x0, |g| g.x + g.w);
        // A piece at the row's start has nowhere to go — except the
        // chunk's first, whose row is the one the previous chunk left off
        // on `head_x` in: that row holds something, so the piece can open
        // the next (the alpha.22 regression pass; the chunk's first row
        // is then empty, which the rest reads by byte).
        let opens = x0 > row_x0 || (rows.len() == 1 && head_x > 0.0);
        if ink_end - row_x0 > avail && opens {
            rows.push(RowStart {
                byte: s as u32,
                x: x0,
            });
            row_x0 = x0;
            avail = w;
        }
        if ink_end - row_x0 > avail {
            // Wider than a row on its own: by glyph.
            for g in piece {
                if g.x + g.w - row_x0 > avail && g.x > row_x0 && (spaces || !blank(g)) {
                    rows.push(RowStart {
                        byte: g.start as u32,
                        x: g.x,
                    });
                    row_x0 = g.x;
                    avail = w;
                }
            }
        }
    }
    let end = if rows.len() == 1 {
        head_x + run.line_w
    } else {
        run.line_w - row_x0
    };
    (rows, end)
}

/// Builds the entry's positioned templates if the wrap or the atlas moved
/// since they were: the steady state reuses them.
fn build_templates(
    entry: &mut CachedText,
    raster: &mut Raster,
    fs: &mut FontSystem,
    atlas: &mut GlyphAtlas,
    magnification: f32,
) {
    // Layout remains in the original space. Rasterize enlarged subtrees
    // at their output resolution, then shrink glyph quads back before
    // the clip transform draws them. Integer buckets bound atlas churn
    // during scale animation while preserving sharp fixed canvases.
    let factor = magnification.ceil().clamp(1.0, 8.0) as u32;
    let resolution = factor as f32;
    {
        // Steady state: same wrap, same atlas — reuse positioned templates.
        let built_for = (entry.wrap.map(f32::to_bits), atlas.stamp, factor);
        if entry.glyphs_built_for != Some(built_for) {
            entry.glyphs.clear();
            entry.deco.clear();
            let lines = line_cap(entry.max_lines);
            // Usually one template per laid-out glyph. Ink split across
            // colours can still grow the vector. Only count visible runs
            // on the first build, never on hits or atlas refreshes.
            if entry.glyphs.capacity() == 0 {
                let count = entry
                    .buffer
                    .layout_runs()
                    .take(lines)
                    .map(|r| r.glyphs.len())
                    .sum();
                entry.glyphs.reserve_exact(count);
            }
            let decorated = entry.span_deco.iter().any(SpanDeco::any);
            // Spans painted apart: a glyph's ink may lie over another's
            // place (backlog F162). One colour throughout costs nothing.
            let painted = entry.span_deco.windows(2).any(|w| w[0].color != w[1].color);
            let starts = if (decorated || painted) && entry.span_deco.len() > 1 {
                line_starts(&entry.buffer, &entry.content)
            } else {
                Vec::new()
            };
            let mut places = std::mem::take(&mut raster.places);
            for run in entry.buffer.layout_runs().take(lines) {
                // Where this run's templates start: moved together once
                // built, when the run is drawn away from where the buffer
                // lays it (an initial's, F164).
                let (g0, d0) = (entry.glyphs.len(), entry.deco.len());
                if decorated || painted {
                    let base = starts.get(run.line_i).copied().unwrap_or(0);
                    places.of_line(&run, base, &entry.span_deco, painted);
                }
                if decorated {
                    build_decorations(&run, &places.parts, &entry.span_deco, fs, &mut entry.deco);
                }
                for (i, glyph) in run.glyphs.iter().enumerate() {
                    let Some(physical) = physical_at(glyph, resolution) else {
                        continue;
                    };
                    let Some(slot) = raster_glyph(physical.cache_key, fs, raster, atlas) else {
                        continue;
                    };
                    let template = GlyphTemplate {
                        x: (physical.x as f32 + slot.left as f32) / resolution,
                        y: ((run.line_y * resolution).round() + physical.y as f32
                            - slot.top as f32)
                            / resolution,
                        w: slot.w as f32 / resolution,
                        h: slot.h as f32 / resolution,
                        uv: [slot.x, slot.y, slot.w, slot.h],
                        kind: glyph_kind(&slot),
                        color: glyph
                            .color_opt
                            .map(|c| Color::rgba8(c.r(), c.g(), c.b(), c.a())),
                        byte: glyph.start as u32,
                        line_y: run.line_top,
                    };
                    // A colour bitmap (an emoji) paints its own colours.
                    if painted && template.kind != QuadKind::GlyphColor {
                        places.push_painted(
                            template,
                            i,
                            run.glyphs,
                            &entry.span_deco,
                            &mut entry.glyphs,
                        );
                    } else {
                        entry.glyphs.push(template);
                    }
                }
                let (dx, dy) = entry.shift(run.line_i);
                if dx != 0.0 || dy != 0.0 {
                    for g in &mut entry.glyphs[g0..] {
                        (g.x, g.y, g.line_y) = (g.x + dx, g.y + dy, g.line_y + dy);
                    }
                    for d in &mut entry.deco[d0..] {
                        (d.x, d.y) = (d.x + dx, d.y + dy);
                    }
                }
                // The line shows from its box's top or its highest ink.
                let top = entry.glyphs[g0..]
                    .iter()
                    .fold(f32::INFINITY, |t, g| t.min(g.y).min(g.line_y));
                for g in &mut entry.glyphs[g0..] {
                    g.line_y = top;
                }
                // An initial's background is as tall as the lines it
                // drops through, as its caret and selection are, and
                // meets theirs.
                if let Some(i) = entry.initial.as_ref().filter(|_| run.line_i == 0) {
                    for d in entry.deco[d0..].iter_mut().filter(|d| d.under) {
                        (d.y, d.h) = (i.rect.y, i.rect.h);
                    }
                }
            }
            // Keep one line of scratch. An unusually large paragraph
            // or ligature should not set the high-water mark forever.
            if places.parts.capacity() <= LONG_LINE_BYTES
                && places.by_x.capacity() <= LONG_LINE_BYTES
                && places.cuts.capacity() <= LONG_LINE_BYTES
            {
                raster.places = places;
            }
            // Emission stops at the first line below the clip, so the
            // templates go line by line: an initial's run comes first and
            // reaches down beside the rows after it.
            if entry.initial.is_some() {
                entry
                    .glyphs
                    .sort_by(|a, b| a.line_y.total_cmp(&b.line_y).then(a.y.total_cmp(&b.y)));
            }
            // Rasterizing may have extended the page mid-build, which
            // keeps every slot where it was but moves the stamp: keep the
            // one we ended on.
            entry.glyphs_built_for = Some((entry.wrap.map(f32::to_bits), atlas.stamp, factor));
        }
    }
}

/// Emits one cache entry's glyphs and decorations at the physical origin
/// (`ox`, `oy`): the steady-state template walk, shared by a text node and
/// by each chunk of a long line.
#[allow(clippy::too_many_arguments)]
fn emit_entry(
    entry: &mut CachedText,
    ox: f32,
    oy: f32,
    nudge: Vec2,
    color: Color,
    clip: Clip,
    clip_id: ClipId,
    raster: &mut Raster,
    fs: &mut FontSystem,
    atlas: &mut GlyphAtlas,
    out: &mut Vec<Quad>,
    joins: &mut Vec<JoinBg>,
) {
    build_templates(entry, raster, fs, atlas, clip.transform.max_factor());
    // What can show, in the glyphs' own space (ADR 0043).
    let vis = clip.visible();
    {
        let inside = |x: f32, y: f32, w: f32, h: f32| {
            oy + y + h >= vis.y
                && oy + y <= vis.y + vis.h
                && ox + x < vis.x + vis.w
                && ox + x + w > vis.x
        };
        let deco_quad = |d: &DecoTemplate| Quad {
            rect: Rect::new(ox + d.x, oy + d.y, d.w, d.h),
            color: d.color.unwrap_or(color),
            border_color: Color::TRANSPARENT,
            radius: [0.0; 4],
            border_w: 0.0,
            blur: 0.0,
            kind: QuadKind::Solid,
            clip: clip_id,
            uv: [0; 4],
        };
        // A span's background goes under its glyphs, on whole pixels;
        // its lines go over. A rounded one is noted for the join pass,
        // which gives it its corners once every text is painted (backlog
        // F101).
        for d in entry
            .deco
            .iter()
            .filter(|d| d.under && inside(d.x, d.y, d.w, d.h))
        {
            if d.radius > 0.0 {
                joins.push(JoinBg {
                    quad: out.len() as u32,
                    radius: d.radius,
                    outer: clip_id,
                    own: None,
                });
            }
            out.push(Quad {
                rect: on_pixels(ox + d.x, oy + d.y, d.w, d.h, nudge),
                ..deco_quad(d)
            });
        }

        // Glyph templates are in layout order; skip everything outside the
        // clip and stop at the first line that starts below it (lines below
        // never come back). A glyph's own ink says nothing of the rest of
        // its line — a `.` starts lower than the `0` after it — so it is
        // skipped, not stopped at (backlog RG164). Horizontally clipped
        // glyphs (an unwrapped line) are dropped too.
        for g in entry
            .glyphs
            .iter()
            .take_while(|g| oy + g.line_y <= vis.y + vis.h)
        {
            if inside(g.x, g.y, g.w, g.h) {
                out.push(Quad {
                    rect: Rect::new(ox + g.x, oy + g.y, g.w, g.h),
                    color: g.color.unwrap_or(color),
                    border_color: Color::TRANSPARENT,
                    radius: [0.0; 4],
                    border_w: 0.0,
                    blur: 0.0,
                    kind: g.kind,
                    clip: clip_id,
                    uv: g.uv,
                });
            }
        }
        for d in entry
            .deco
            .iter()
            .filter(|d| !d.under && inside(d.x, d.y, d.w, d.h))
        {
            // A solid line is its rect; a wave or dots are pieces built
            // around it (`crate::deco`, backlog K4).
            match d.style {
                UnderlineStyle::Solid => out.push(deco_quad(d)),
                style => crate::deco::push_line(
                    out,
                    style,
                    ox + d.x,
                    oy + d.y,
                    d.w,
                    d.h,
                    d.color.unwrap_or(color),
                    clip_id,
                ),
            }
        }
    }
}

/// Whether a text of `len` bytes in `style` is shaped in chunks, by what
/// costs nothing to ask: past `LONG_LINE_BYTES`, with no `max_lines` or
/// `ellipsis`, since a line budget is a property of the whole. The
/// other half is [`has_line_break`] — and [`has_rtl`] for a text long
/// only by its `break-spaces` — asked only when the cache has not
/// seen the text — a wrapped one breaks its chunks into rows
/// ([`LongLine::starts`]), whatever its `wrap`. Plain or rich alike.
fn could_be_long(len: usize, style: &TextStyle) -> bool {
    (len >= LONG_LINE_BYTES || len > 0 && style.wrap == TextWrap::BreakSpaces)
        && style.max_lines == 0
        && !style.ellipsis
        && style.initial_letter < 2
}

/// Two counters passing the same number need not be cycling. Promote
/// a recycled number on a revisit in the same slot. Other text can
/// revisit a different slot when scrolling. This tag is an eviction
/// hint only. Layout lookups always share the complete text key.
fn label_history_tag(key: u64, slot: usize, text: &str) -> u64 {
    if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        key ^ slot as u64
    } else {
        key
    }
}

/// A carry can change every digit of a short numeric display. It
/// still benefits from recycling. Keep caret and undo policy separate.
fn related_labels(old: &str, new: &str) -> bool {
    nearby_edit(old, new)
        || (!old.is_empty()
            && !new.is_empty()
            && old != new
            && old.bytes().chain(new.bytes()).all(|b| b.is_ascii_digit()))
}

/// A small contiguous change to a caret row is a candidate for reuse.
/// This only selects storage to evict. Cache hits always use the full key.
fn nearby_edit(old: &str, new: &str) -> bool {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    // Leave at least three quarters of the shorter row in common.
    // Limit the splice on long rows so a large paste gets fresh storage.
    let limit = (a.len().min(b.len()) / 4).min(32);
    if a.len().abs_diff(b.len()) > limit || a == b {
        return false;
    }
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    a.len().max(b.len()) - prefix - suffix <= limit
}

/// Whether the content breaks lines of its own — a byte scan, since the
/// `str` pattern search is per character, 32 bytes a step with no exit
/// inside one: a loop that can stop at any byte is a loop the compiler
/// will not vectorize (backlog C57).
fn has_line_break(content: &str) -> bool {
    let (blocks, rest) = content.as_bytes().as_chunks::<32>();
    blocks.iter().any(|b| {
        b.iter()
            .fold(false, |any, &c| any | (c == b'\n') | (c == b'\r'))
    }) || rest.iter().any(|&c| c == b'\n' || c == b'\r')
}

/// Whether the content holds a right-to-left character — a strong one of
/// the right-to-left scripts' blocks, or a mark or embedding asking for
/// that direction. A text long only by its `break-spaces` and holding one
/// is shaped as the run it would otherwise be, wrapping as `word` does
/// (as one with line breaks of its own does): the long line breaks rows
/// over glyph positions left to right, which a right-to-left run's are
/// not, and a Hebrew paragraph that had to wrap would draw one glyph.
fn has_rtl(content: &str) -> bool {
    !content.is_ascii()
        && content.chars().any(|c| {
            matches!(c as u32,
                0x0590..=0x08FF
                | 0x200F | 0x202B | 0x202E | 0x2067
                | 0xFB1D..=0xFDFF
                | 0xFE70..=0xFEFF
                | 0x10800..=0x10FFF
                | 0x1E800..=0x1EFFF)
        })
}

/// One span's place on a laid-out line, physical px: a glyph's advance,
/// or the share of it one span's graphemes take when the glyph is a
/// ligature of characters from more than one span.
#[derive(Clone, Copy, Debug)]
struct Part {
    x0: f32,
    x1: f32,
    /// The span's index into the entry's `span_deco`.
    span: usize,
    /// The glyph's index into the run.
    glyph: usize,
}

/// The places of one laid-out line and what painting by them needs,
/// kept across the lines of a build so their buffers are allocated once.
#[derive(Default)]
struct Places {
    /// In glyph order, a glyph's own contiguous.
    parts: Vec<Part>,
    /// Indices into `parts` by `x0`, those with a width alone: what a
    /// point of the line is looked up in. Filled for a painted entry.
    by_x: Vec<u32>,
    /// A glyph's cut columns, reused.
    cuts: Vec<u32>,
}

impl Places {
    /// The places `run` gives its spans, in glyph order: a glyph's advance
    /// is its span's, and a glyph whose bytes run over more than one span
    /// — a ligature of two characters painted apart — shares its advance
    /// among its graphemes evenly, as a caret inside it is placed
    /// (cosmic-text's `cursor_glyph`), each share its own span's, right
    /// to left in a right-to-left glyph. `base` is the byte the run's
    /// paragraph starts at in the content, where the spans' starts are.
    fn of_line(
        &mut self,
        run: &cosmic_text::LayoutRun<'_>,
        base: usize,
        spans: &[SpanDeco],
        painted: bool,
    ) {
        use unicode_segmentation::UnicodeSegmentation;
        self.parts.clear();
        self.parts.reserve(run.glyphs.len());
        let last = spans.len().saturating_sub(1);
        for (gi, g) in run.glyphs.iter().enumerate() {
            // A glyph's metadata is the span its first byte is in.
            let span = g.metadata.min(last);
            let crosses = spans
                .get(span + 1)
                .is_some_and(|next| (next.start as usize) < base + g.end);
            let cluster = run.text.get(g.start..g.end).filter(|_| crosses);
            let Some(cluster) = cluster else {
                self.parts.push(Part {
                    x0: g.x,
                    x1: g.x + g.w,
                    span,
                    glyph: gi,
                });
                continue;
            };
            let share = g.w / cluster.graphemes(true).count().max(1) as f32;
            for (k, (i, _)) in cluster.grapheme_indices(true).enumerate() {
                let byte = base + g.start + i;
                let span = spans
                    .partition_point(|s| s.start as usize <= byte)
                    .saturating_sub(1);
                let (x0, x1) = if g.level.is_rtl() {
                    let x1 = g.x + g.w - k as f32 * share;
                    (x1 - share, x1)
                } else {
                    let x0 = g.x + k as f32 * share;
                    (x0, x0 + share)
                };
                match self.parts.last_mut() {
                    Some(p) if p.glyph == gi && p.span == span => {
                        p.x0 = p.x0.min(x0);
                        p.x1 = p.x1.max(x1);
                    }
                    _ => self.parts.push(Part {
                        x0,
                        x1,
                        span,
                        glyph: gi,
                    }),
                }
            }
        }
        self.by_x.clear();
        if painted {
            let parts = &self.parts;
            self.by_x.reserve(parts.len());
            self.by_x.extend(
                (0..parts.len() as u32).filter(|&k| parts[k as usize].x1 > parts[k as usize].x0),
            );
            // A left-to-right line is in order already.
            if !self
                .by_x
                .is_sorted_by(|&a, &b| parts[a as usize].x0 <= parts[b as usize].x0)
            {
                self.by_x
                    .sort_by(|&a, &b| parts[a as usize].x0.total_cmp(&parts[b as usize].x0));
            }
        }
    }

    /// Pushes glyph `gi`'s template painted by the places its ink lies
    /// over (backlog F162). A colour belongs to the places of the
    /// characters that carry it — a span's background is drawn over
    /// exactly those — and a glyph's ink is not always over its own: a
    /// coding font's ligature is often one glyph drawing two characters
    /// beside an empty one (`->` in Fira Code, `##` in Berkeley Mono), or
    /// one glyph for both whose advance is shared. So the colour of each
    /// column of the glyph's ink is the colour of the place under it —
    /// its own, or a neighbour's shaped with it in one face, weight, size
    /// and style (a run cosmic-text could have joined into a ligature;
    /// an italic's lean into the upright text after it keeps its own) —
    /// and where those differ the template is cut into slices at whole
    /// pixel columns, each the same quad with its rect and its uv
    /// narrowed alike. A glyph over one colour stays one template.
    fn push_painted(
        &mut self,
        t: GlyphTemplate,
        gi: usize,
        glyphs: &[cosmic_text::LayoutGlyph],
        spans: &[SpanDeco],
        out: &mut Vec<GlyphTemplate>,
    ) {
        let parts = &self.parts;
        let own = {
            let lo = parts.partition_point(|p| p.glyph < gi);
            let hi = parts.partition_point(|p| p.glyph <= gi);
            &parts[lo..hi]
        };
        if own.is_empty() || t.w < 2.0 {
            out.push(t);
            return;
        }
        let g = &glyphs[gi];
        let kin = |p: &Part| {
            let n = &glyphs[p.glyph];
            p.glyph == gi
                || n.font_id == g.font_id
                    && n.font_weight == g.font_weight
                    && n.font_size == g.font_size
                    && n.cache_key_flags == g.cache_key_flags
        };
        let color_of = |p: &Part| spans.get(p.span).and_then(|s| s.color);
        // The colour at `x`: the place under it when that is the glyph's
        // own or a kin's, else the glyph's own place nearest it.
        let at = |x: f32| {
            let k = self
                .by_x
                .partition_point(|&k| parts[k as usize].x0 <= x)
                .checked_sub(1)
                .map(|k| &parts[self.by_x[k] as usize]);
            match k {
                Some(p) if x < p.x1 && kin(p) => color_of(p),
                _ => {
                    let near = own
                        .iter()
                        .min_by(|a, b| {
                            let d = |p: &Part| (p.x0 - x).max(x - p.x1).max(0.0);
                            d(a).total_cmp(&d(b))
                        })
                        .expect("not empty");
                    color_of(near)
                }
            }
        };
        let (x0, x1) = (t.x, t.x + t.w);
        let w = t.w as u32;
        self.cuts.clear();
        let from = self
            .by_x
            .partition_point(|&k| parts[k as usize].x0 < x0)
            .saturating_sub(1);
        for &k in &self.by_x[from..] {
            let p = &parts[k as usize];
            if p.x0 >= x1 {
                break;
            }
            for edge in [p.x0, p.x1] {
                let c = (edge - x0).round();
                if c >= 1.0 && c < t.w {
                    self.cuts.push(c as u32);
                }
            }
        }
        if self.cuts.is_empty() {
            out.push(GlyphTemplate {
                color: at(x0 + t.w / 2.0),
                ..t
            });
            return;
        }
        self.cuts.sort_unstable();
        self.cuts.dedup();
        self.cuts.push(w);
        let first = out.len();
        let mut a = 0u32;
        for &b in &self.cuts {
            let color = at(x0 + (a + b) as f32 / 2.0);
            let sliced = out.len() > first;
            match out.last_mut() {
                // The slice before is the same colour: it grows.
                Some(prev) if sliced && prev.color == color => {
                    prev.w += (b - a) as f32;
                    prev.uv[2] += b - a;
                }
                _ => out.push(GlyphTemplate {
                    x: x0 + a as f32,
                    w: (b - a) as f32,
                    uv: [t.uv[0] + a, t.uv[1], b - a, t.uv[3]],
                    color,
                    ..t
                }),
            }
            a = b;
        }
    }
}

/// The decoration rects for one laid-out line: consecutive places of one
/// span ([`Places::of_line`]: a glyph's advance, or its graphemes' share
/// of a ligature's) become one background rect, one
/// underline and one strikethrough, as the span asked. Where the lines go
/// is the face's own recommendation — swash's `underline_offset`,
/// `strikeout_offset` and `stroke_size`, scaled to the glyph's size — read
/// from the run's first glyph, so a fallback glyph in the middle of a
/// span does not move the line. Neighbouring spans of one background are
/// one rect: an editor's selection is its syntax runs, a span each, and
/// a rect each drew a seam between every two of them wherever the join
/// fell inside a pixel.
fn build_decorations(
    run: &cosmic_text::LayoutRun<'_>,
    parts: &[Part],
    spans: &[SpanDeco],
    fs: &mut FontSystem,
    out: &mut Vec<DecoTemplate>,
) {
    // The background rect the last group drew, which the next one of the
    // same colour starting where it ends extends.
    let mut last_bg: Option<usize> = None;
    // Every background rect of this line, with the padding its first and
    // its last span asked for (`Span::bg_pad`), widened once the line is
    // whole.
    let mut pads: Vec<(usize, f32, f32)> = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        let span_no = parts[i].span;
        let mut j = i + 1;
        while j < parts.len() && parts[j].span == span_no {
            j += 1;
        }
        let deco = spans.get(span_no).copied().unwrap_or_default();
        if deco.any() {
            let group = &parts[i..j];
            let x0 = group.iter().map(|p| p.x0).fold(f32::INFINITY, f32::min);
            let x1 = group.iter().map(|p| p.x1).fold(f32::NEG_INFINITY, f32::max);
            let head = &run.glyphs[group[0].glyph];
            let w = (x1 - x0).max(0.0);
            match (deco.bg, last_bg.map(|k| &mut out[k])) {
                (Some(bg), Some(prev))
                    if prev.color == Some(bg)
                        && prev.radius == deco.bg_radius
                        && (prev.x + prev.w - x0).abs() < 0.01 =>
                {
                    prev.w = (x1 - prev.x).max(prev.w);
                    if let Some(p) = pads.last_mut() {
                        p.2 = deco.bg_pad;
                    }
                }
                (Some(bg), _) => {
                    // A span shorter than its line (`Span::size`, a line
                    // a larger span made taller) has a background its own
                    // height, around its glyphs, not the line's.
                    let (y, h) = match head.line_height_opt {
                        Some(lh) if lh < run.line_height - 0.01 => {
                            let g = head;
                            let (asc, desc) = fs
                                .get_font(g.font_id, g.font_weight)
                                .map(|font| {
                                    let m = font.as_swash().metrics(&[]).scale(g.font_size);
                                    (m.ascent, m.descent)
                                })
                                .unwrap_or((0.8 * g.font_size, 0.2 * g.font_size));
                            let mid = run.line_y - (asc - desc) / 2.0;
                            (mid - lh / 2.0, lh)
                        }
                        _ => (run.line_top, run.line_height),
                    };
                    last_bg = Some(out.len());
                    pads.push((out.len(), deco.bg_pad, deco.bg_pad));
                    out.push(DecoTemplate {
                        x: x0,
                        y,
                        w,
                        h,
                        color: Some(bg),
                        under: true,
                        style: UnderlineStyle::Solid,
                        radius: deco.bg_radius,
                    });
                }
                (None, _) => last_bg = None,
            }
            if deco.underline || deco.strikethrough {
                let first = head;
                let metrics = fs
                    .get_font(first.font_id, first.font_weight)
                    .map(|font| font.as_swash().metrics(&[]).scale(first.font_size));
                // Without the face (it was unloaded between frames), a
                // line under the descent and one through the x-height.
                let (under_off, strike_off, stroke) = match metrics {
                    Some(m) => (m.underline_offset, m.strikeout_offset, m.stroke_size),
                    None => (
                        -0.1 * first.font_size,
                        0.3 * first.font_size,
                        0.06 * first.font_size,
                    ),
                };
                let stroke = stroke.max(1.0).round();
                let baseline = run.line_y.round();
                if deco.underline {
                    out.push(DecoTemplate {
                        x: x0,
                        y: (baseline - under_off).round(),
                        w,
                        h: stroke,
                        color: deco.underline_color.or(deco.color),
                        under: false,
                        style: deco.underline_style,
                        radius: 0.0,
                    });
                }
                if deco.strikethrough {
                    out.push(DecoTemplate {
                        x: x0,
                        y: (baseline - strike_off).round(),
                        w,
                        h: stroke,
                        color: deco.color,
                        under: false,
                        style: UnderlineStyle::Solid,
                        radius: 0.0,
                    });
                }
            }
        } else {
            last_bg = None;
        }
        i = j;
    }
    pad_backgrounds(out, &pads);
}

/// Widens each background rect of one line by the padding its ends asked
/// for (`Span::bg_pad`), into the room beside it and no further: where it
/// meets another background on the line — another colour, another
/// radius, or a span of its own colour the merge did not join — the edge
/// they share stays where it is, so neither paints over the other; where
/// two are apart by less than they would grow into each other, each
/// takes the share of the gap its padding asks for. Worked out from the
/// rects as built, before any is widened, so the order they come in
/// (right to left in a right-to-left run) decides nothing.
fn pad_backgrounds(out: &mut [DecoTemplate], pads: &[(usize, f32, f32)]) {
    if pads.iter().all(|&(_, l, r)| l <= 0.0 && r <= 0.0) {
        return;
    }
    let span = |k: usize| (out[k].x, out[k].x + out[k].w);
    let widened: Vec<(usize, f32, f32)> = pads
        .iter()
        .map(|&(k, want_l, want_r)| {
            let (x0, x1) = span(k);
            // The nearest background on either side, with the padding it
            // would grow toward this one by.
            let (mut room_l, mut room_r) = (want_l, want_r);
            for &(n, n_l, n_r) in pads {
                if n == k {
                    continue;
                }
                let (nx0, nx1) = span(n);
                if nx1 <= x0 + 0.01 {
                    let gap = (x0 - nx1).max(0.0);
                    room_l = room_l.min(share(gap, want_l, n_r));
                } else if nx0 >= x1 - 0.01 {
                    let gap = (nx0 - x1).max(0.0);
                    room_r = room_r.min(share(gap, want_r, n_l));
                }
            }
            (k, room_l, room_r)
        })
        .collect();
    for (k, l, r) in widened {
        out[k].x -= l;
        out[k].w += l + r;
    }
}

/// What of a `gap` a padding of `mine` may take when the background across
/// it pads toward it by `theirs`: all it asks while the two fit, and its
/// share of the gap when they would overlap.
fn share(gap: f32, mine: f32, theirs: f32) -> f32 {
    if mine <= 0.0 {
        0.0
    } else if mine + theirs <= gap {
        mine
    } else {
        gap * mine / (mine + theirs)
    }
}

impl TextSystem {
    /// Records where a live text node was drawn, for the queries below,
    /// with the keys above it so a query by a `line` row or a wrapper
    /// finds the runs inside. Called beside [`Self::emit`] for the frame's
    /// own nodes and not for ghosts, which take no input.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn place(
        &mut self,
        key: Key,
        node: usize,
        ancestry: &Ancestry,
        id: TextId,
        origin: Vec2,
        scope: Option<Key>,
        drawn: bool,
    ) {
        let cache_key = self.frame[id.0 as usize].cache_key;
        self.places.push(TextPlace {
            key,
            node: node as u32,
            ancestors: ancestry.keys,
            depth: ancestry.depth.min(PLACE_ANCESTORS) as u8,
            none_at: ancestry.none_at.map_or(u8::MAX, |n| n as u8),
            cache_key,
            origin,
            scope,
            drawn,
        });
    }

    /// How many runs this frame has placed so far.
    pub(crate) fn places_len(&self) -> usize {
        self.places.len()
    }

    /// Puts the runs placed since `from` back in tree order. Emission
    /// places them as it paints, and an `over_siblings` subtree paints after its
    /// siblings; a selection reads them in reading order, which is the
    /// tree's (`scope_runs`). Stable, so one node's runs keep theirs.
    pub(crate) fn order_places(&mut self, from: usize) {
        if let Some(tail) = self.places.get_mut(from..) {
            tail.sort_by_key(|p| p.node);
        }
    }

    /// The runs `key` names, in tree order, each with its entry and the
    /// byte offset its content starts at in the concatenation — from the
    /// frame that finished (`prev`) or the one being emitted. A long line
    /// is a run among them: every `break-spaces` text is one, and a `line`
    /// row of several would otherwise answer with the last one's bytes alone.
    fn runs_of(&self, key: Key, prev: bool) -> Vec<(&TextPlace, &Entry, usize)> {
        let list = if prev {
            self.places.prev()
        } else {
            &self.places
        };
        let mut base = 0usize;
        let mut out = Vec::new();
        for place in list.iter().filter(|p| p.drawn && p.answers_to(key)) {
            let Some(entry) = self.entries.get(&place.cache_key) else {
                continue;
            };
            out.push((place, entry, base));
            base += entry.content().len();
        }
        out
    }

    /// Whether any run `key` names was cut short as it was laid out
    /// ([`CachedText::cut`]): from the frame that finished (`prev`) or
    /// the one being emitted.
    pub(crate) fn cut(&self, key: Key, prev: bool) -> bool {
        self.runs_of(key, prev)
            .iter()
            .any(|(_, entry, _)| matches!(entry, Entry::Run(e) if e.cut()))
    }

    /// How many bytes of content this frame's text `id` holds — what a
    /// selection range over it is measured against.
    pub(crate) fn content_len(&self, id: TextId) -> usize {
        let key = self.frame[id.0 as usize].cache_key;
        self.entries.get(&key).map_or(0, |e| e.content().len())
    }

    /// Every run inside the selection scope `scope`, in emission order —
    /// which is tree order, which is reading order — each with the byte
    /// offset its content starts at in the scope's concatenation.
    ///
    /// Undrawn runs are included: a scoped run the frame culled recorded
    /// a place precisely so a selection can reach past the viewport, and
    /// leaving it out here would renumber everything after it the moment
    /// it scrolled away.
    pub(crate) fn scope_runs(&self, scope: Key, prev: bool) -> Vec<ScopeRun<'_>> {
        let list = if prev {
            self.places.prev()
        } else {
            &self.places
        };
        let mut base = 0usize;
        let mut out = Vec::new();
        for place in list.iter().filter(|p| p.scope == Some(scope)) {
            let Some(text) = self.entries.get(&place.cache_key) else {
                continue;
            };
            let len = text.content().len();
            out.push(ScopeRun { place, text, base });
            base += len;
        }
        out
    }

    /// Where `point` (logical viewport px) lands in a selection scope, as
    /// the address a selection endpoint is made of: the node whose run it
    /// landed in and the byte offset inside *that node's* text. Nearest
    /// drawn run wins, vertically first, exactly as [`Self::hit_at`]
    /// resolves a point inside one node — an undrawn run is not under any
    /// pointer, so it is not a candidate.
    pub(crate) fn scope_hit(&self, scope: Key, point: Vec2, prev: bool) -> Option<(Key, usize)> {
        let runs = self.scope_runs(scope, prev);
        let px = point.x * self.scale;
        let py = point.y * self.scale;
        let gap = |r: &Rect| {
            let dy = (r.y - py).max(py - (r.y + r.h)).max(0.0);
            let dx = (r.x - px).max(px - (r.x + r.w)).max(0.0);
            (dy, dx)
        };
        let run = runs.iter().filter(|r| r.place.drawn).min_by(|a, b| {
            let ga = gap(&self.scope_box(a));
            let gb = gap(&self.scope_box(b));
            ga.partial_cmp(&gb).unwrap_or(std::cmp::Ordering::Equal)
        })?;
        let byte = self.hit_in_run(run, point)?;
        Some((run.place.key, byte))
    }

    /// A scoped run's laid-out box, physical px in viewport space.
    fn scope_box(&self, run: &ScopeRun<'_>) -> Rect {
        self.entry_box(run.place, run.text)
    }

    /// A run's laid-out box, physical px in viewport space, whichever way
    /// it was shaped. A wrapped long line is as wide as its rows were
    /// broken to — its unwrapped width would claim the text beside it in a
    /// selection scope.
    fn entry_box(&self, place: &TextPlace, entry: &Entry) -> Rect {
        match entry {
            Entry::Run(e) => self.physical_box(place, e),
            Entry::Long(l) => {
                let (ox, oy) = self.physical_origin(place);
                let w = l.wrap_w.unwrap_or_else(|| l.width());
                Rect::new(ox, oy, w, l.line_h * l.rows() as f32)
            }
        }
    }

    /// The tops of a run's visual rows, physical px in viewport space.
    fn row_tops(&self, place: &TextPlace, entry: &Entry) -> Vec<f32> {
        let (_, oy) = self.physical_origin(place);
        match entry {
            // An initial is beside the rows, not one of them.
            Entry::Run(e) => e
                .buffer
                .layout_runs()
                .skip(e.initial.is_some() as usize)
                .map(|r| oy + r.line_top + e.shift(r.line_i).1)
                .collect(),
            Entry::Long(l) => (0..l.rows()).map(|r| oy + r as f32 * l.line_h).collect(),
        }
    }

    /// Where `point` lands inside one scoped run, as a byte offset into
    /// that run's own content.
    fn hit_in_run(&self, run: &ScopeRun<'_>, point: Vec2) -> Option<usize> {
        match run.text {
            Entry::Long(l) => Some(self.long_hit(run.place, l, point)?.byte),
            Entry::Run(e) => {
                let (ox, oy) = self.physical_origin(run.place);
                let cursor = e.hit(point.x * self.scale - ox, point.y * self.scale - oy)?;
                Some(e.byte_of(cursor))
            }
        }
    }

    /// The word around `byte` in one node's own text, as a byte range in
    /// that node — what a double click (and a force click) selects.
    /// Words are runs of alphanumerics and underscores; anything else is
    /// selected as the run of like characters around it, so a double
    /// click in whitespace takes the whitespace and one in `->` takes
    /// both arrows. `None` when the node holds no text at all.
    pub(crate) fn word_at(
        &self,
        scope: Key,
        node: Key,
        byte: usize,
        prev: bool,
    ) -> Option<(usize, usize)> {
        let run = self
            .scope_runs(scope, prev)
            .into_iter()
            .find(|r| r.place.key == node)?;
        let content = run.text.content();
        Some(word_range(content, byte))
    }

    /// A selection endpoint's address — the node and a byte inside its
    /// text — as an offset in the scope's concatenation, which is what
    /// orders two endpoints against each other. `None` when that node is
    /// not (or no longer) in the scope: an address the frame cannot
    /// resolve resolves to nothing rather than to whatever took its place.
    pub(crate) fn scope_offset(
        &self,
        scope: Key,
        node: Key,
        byte: usize,
        prev: bool,
    ) -> Option<usize> {
        let run = self
            .scope_runs(scope, prev)
            .into_iter()
            .find(|r| r.place.key == node)?;
        Some(run.base + byte.min(run.text.content().len()))
    }

    /// The selection `from..to` as HTML, carrying the styling that is
    /// *the text's* rather than the theme's: bold, italic, and a span's
    /// own colour where one was declared.
    ///
    /// What it deliberately leaves behind is the node's colour. A
    /// paragraph drawn light grey on a dark card is grey because of the
    /// app's theme, not because the words are grey; pasting it into a
    /// white document as grey-on-white is how "copy with formatting"
    /// earns its reputation. A `rich_text` span that declared a colour is
    /// the other case — that colour is authored, the way a highlighted
    /// keyword is — and it travels.
    ///
    /// Runs are joined the way [`Self::scope_slice`] joins them: a `<br>`
    /// where the plain text gets a newline.
    pub(crate) fn scope_html(&self, scope: Key, from: usize, to: usize, prev: bool) -> String {
        let (from, to) = (from.min(to), from.max(to));
        let mut out = String::new();
        let mut prev_run: Option<&ScopeRun<'_>> = None;
        for run in &self.scope_runs(scope, prev) {
            let (start, end) = run.span();
            if end <= from || start >= to {
                continue;
            }
            if let Some(p) = prev_run
                && (p.place.origin.y - run.place.origin.y).abs() > f32::EPSILON
            {
                out.push_str("<br>");
            }
            let content = run.text.content();
            let lo = floor_boundary(content, from.saturating_sub(start));
            let hi = floor_boundary(content, (to - start).min(content.len()));
            match run.text {
                Entry::Long(line) => self.long_html(line, lo, hi, &mut out),
                Entry::Run(entry) => html_of_run(entry, lo, hi, &mut out),
            }
            prev_run = Some(run);
        }
        out
    }

    /// `html_of_run` for `lo..hi` of a long line: each chunk the range
    /// touches through its own shaped run, so a rich line's spans copy as
    /// a short rich text's do — every `break-spaces` text is a long line. A chunk that never
    /// showed, or whose run the cache dropped, is plain escaped text: its
    /// spans are the line's, but shaping it is not a copy's to do.
    fn long_html(&self, line: &LongLine, lo: usize, hi: usize, out: &mut String) {
        for c in &line.chunks {
            let (a, b) = (lo.max(c.start), hi.min(c.end));
            if a >= b {
                continue;
            }
            match c.width.and_then(|_| self.run(c.key)) {
                Some(e) => html_of_run(e, a - c.start, b - c.start, out),
                None => escape_into(&line.content[a..b], out),
            }
        }
    }

    /// Where a platform panel about the selection `from..to` should point:
    /// the **baseline origin of its first line**, logical viewport px.
    ///
    /// Not the box's corner, and not the union's bottom. macOS's
    /// `showDefinitionForAttributedString:atPoint:` takes the point the
    /// string's own baseline starts at and draws the term back over the
    /// text there — so a box's bottom puts the term a line low, and a
    /// multi-run selection's union puts it at the bottom of the last line
    /// while the panel shows the first.
    pub(crate) fn scope_selection_anchor(
        &self,
        scope: Key,
        from: usize,
        to: usize,
        prev: bool,
    ) -> Option<Vec2> {
        let (from, to) = (from.min(to), from.max(to));
        for run in self.scope_runs(scope, prev) {
            let (start, end) = run.span();
            if !run.place.drawn || end <= from || start >= to {
                continue;
            }
            let content = run.text.content();
            let lo = floor_boundary(content, from.saturating_sub(start));
            let hi = floor_boundary(content, (to - start).min(content.len()));
            let (ox, oy) = self.physical_origin(run.place);
            match run.text {
                Entry::Run(e) => {
                    if let Some((x, base)) = Self::run_anchor(e, lo, hi) {
                        return Some(Vec2::new((ox + x) / self.scale, (oy + base) / self.scale));
                    }
                }
                Entry::Long(l) => {
                    if let Some((x, y)) = self.long_caret_local(l, lo) {
                        return Some(Vec2::new(
                            (ox + x) / self.scale,
                            (oy + y + self.long_baseline(l)) / self.scale,
                        ));
                    }
                }
            }
        }
        None
    }

    /// The x and baseline of the first row of `lo..hi` inside one run,
    /// physical px from the run's origin.
    fn run_anchor(entry: &CachedText, lo: usize, hi: usize) -> Option<(f32, f32)> {
        let (a, b) = (entry.cursor_of(lo), entry.cursor_of(hi));
        for run in entry.buffer.layout_runs() {
            if run.line_i < a.line || run.line_i > b.line {
                continue;
            }
            if let Some((x, _)) = run.highlight(a, b).next() {
                let (dx, dy) = entry.shift(run.line_i);
                return Some((x + dx, run.line_y + dy));
            }
        }
        None
    }

    /// The box the selection `from..to` occupies in `scope`, logical
    /// viewport px: the union of the drawn runs it touches, clipped to
    /// the part of each run that is actually selected in x only where the
    /// run holds both ends. Rough on purpose — it anchors a platform
    /// panel, and a panel wants the block of text, not its outline.
    pub(crate) fn scope_selection_rect(
        &self,
        scope: Key,
        from: usize,
        to: usize,
        prev: bool,
    ) -> Option<Rect> {
        let (from, to) = (from.min(to), from.max(to));
        let mut out: Option<Rect> = None;
        for run in self.scope_runs(scope, prev) {
            let (start, end) = run.span();
            if !run.place.drawn || end <= from || start >= to {
                continue;
            }
            let content = run.text.content();
            let lo = floor_boundary(content, from.saturating_sub(start));
            let hi = floor_boundary(content, (to - start).min(content.len()));
            // The rects the *painter* would draw, not the run's box: a
            // paragraph that wraps is one run four rows tall, and its box
            // is four rows tall with it. Anchoring a panel to that puts it
            // under the whole paragraph instead of under the word, which
            // is what a reader sees as the popover pointing at nothing.
            let (ox, oy) = self.physical_origin(run.place);
            let rects = match run.text {
                Entry::Long(l) => self.long_highlight(l, lo, hi),
                Entry::Run(e) => Self::run_highlight(e, lo, hi),
            };
            for r in rects {
                let r = Rect::new(
                    (ox + r.x) / self.scale,
                    (oy + r.y) / self.scale,
                    r.w / self.scale,
                    r.h / self.scale,
                );
                out = Some(match out {
                    None => r,
                    Some(o) => o.union(&r),
                });
            }
        }
        out
    }

    /// The scope's text between two offsets in its concatenation, with a
    /// newline between two runs that were laid out on different lines and
    /// nothing between two that share one. The exact length is known before a byte
    /// is copied, so this reserves once and grows never.
    pub(crate) fn scope_slice(&self, scope: Key, from: usize, to: usize, prev: bool) -> String {
        let (from, to) = (from.min(to), from.max(to));
        let runs = self.scope_runs(scope, prev);
        let mut out = String::new();
        let mut reserved = false;
        let mut prev_run: Option<&ScopeRun<'_>> = None;
        for run in &runs {
            let (start, end) = run.span();
            if end <= from || start >= to {
                continue;
            }
            if !reserved {
                out.reserve(to - from + runs.len());
                reserved = true;
            }
            if let Some(p) = prev_run
                && (p.place.origin.y - run.place.origin.y).abs() > f32::EPSILON
            {
                out.push('\n');
            }
            let content = run.text.content();
            let lo = from.saturating_sub(start).min(content.len());
            let hi = (to - start).min(content.len());
            out.push_str(&content[floor_boundary(content, lo)..floor_boundary(content, hi)]);
            prev_run = Some(run);
        }
        out
    }

    /// `hit_at` for a long line: the chunk under the point answers through
    /// its shaped entry, an unshaped one (never on screen) by the mean
    /// advance.
    fn long_hit(&self, place: &TextPlace, line: &LongLine, point: Vec2) -> Option<TextHit> {
        let (ox, oy) = self.physical_origin(place);
        let px = point.x * self.scale - ox;
        let py = point.y * self.scale - oy;
        if line.chunks.is_empty() {
            return Some(TextHit { byte: 0, line: 0 });
        }
        if let Some(w) = line.wrap_w {
            return self.long_hit_wrapped(line, w, px, py);
        }
        if px >= line.width() {
            return Some(TextHit {
                byte: line.content.len(),
                line: 0,
            });
        }
        let i = line.chunk_at(px.max(0.0));
        let c = &line.chunks[i];
        let local = px - line.prefix[i];
        let byte = match self.run(c.key) {
            Some(_) if let Some(b) = line.placed_tab_hit(i, local) => b,
            Some(e) if c.width.is_some() => {
                let cursor = e.buffer.hit(local, py.clamp(0.0, line.line_h - 0.01))?;
                c.start + cursor.index.min(c.end - c.start)
            }
            _ => {
                let est = (local / line.avg.max(f32::EPSILON)).round() as usize;
                let mut b = (c.start + est).min(c.end);
                while !line.content.is_char_boundary(b) {
                    b -= 1;
                }
                b
            }
        };
        Some(TextHit { byte, line: 0 })
    }

    /// `long_hit` while the line is wrapped: the row under the point, the
    /// chunk on that row the point is over, and the chunk's unwrapped run
    /// asked at the x the row was shifted from.
    fn long_hit_wrapped(&self, line: &LongLine, w: f32, px: f32, py: f32) -> Option<TextHit> {
        let row = ((py / line.line_h).floor().max(0.0) as u32).min(line.rows() - 1);
        let Some((a, b)) = line.chunks_on_rows(row, row) else {
            return Some(TextHit {
                byte: line.content.len(),
                line: row,
            });
        };
        // The first chunk whose span on this row reaches past the point,
        // else the last one on it.
        let i = (a..=b)
            .find(|&j| {
                let (r1, end_x) = line.starts[j + 1];
                px < if r1 == row { end_x } else { w }
            })
            .unwrap_or(b);
        let c = &line.chunks[i];
        let (row0, head_x) = line.starts[i];
        let r = (row - row0) as usize;
        let byte = match self.run(c.key) {
            Some(e) if r < c.rows.len() => {
                let rs = c.rows[r];
                let local_x = px - if r == 0 { head_x } else { 0.0 } + rs.x;
                let lo = rs.byte as usize;
                let hi = c
                    .rows
                    .get(r + 1)
                    .map_or(c.end - c.start, |n| n.byte as usize);
                // A tab the line places, when it is on this row.
                let tab_here = (lo..hi).contains(&(c.end - c.start - 1));
                match line.placed_tab_hit(i, local_x) {
                    Some(b) if tab_here => b,
                    _ => {
                        let cursor = e.buffer.hit(local_x, line.line_h / 2.0)?;
                        c.start + cursor.index.clamp(lo, hi)
                    }
                }
            }
            _ => {
                // The inverse of `long_caret`'s estimate: rows back into
                // one linear run from the chunk's start.
                let linear = r as f32 * w + px - head_x;
                let est = (linear / line.avg.max(f32::EPSILON)).round() as usize;
                let mut b = (c.start + est).min(c.end);
                while !line.content.is_char_boundary(b) {
                    b -= 1;
                }
                b
            }
        };
        // The byte a row breaks at is the next row's first, and its caret
        // is drawn there: a point past this row's end answers the byte
        // before the row's last character, which is on this row, as a
        // `word` run's hanging space does (the alpha.22 regression pass).
        let next_row = self
            .long_caret_local(line, byte)
            .is_some_and(|(_, y)| y > (row as f32 + 0.5) * line.line_h);
        let byte = if next_row && byte > 0 {
            floor_boundary(&line.content, byte - 1)
        } else {
            byte
        };
        Some(TextHit { byte, line: row })
    }

    /// `caret_at` for a long line, exact in a shaped chunk and by the mean
    /// advance in one that never showed.
    fn long_caret(&self, place: &TextPlace, line: &LongLine, byte: usize) -> Option<Rect> {
        let (ox, oy) = self.physical_origin(place);
        let scale = self.scale;
        let (x, y) = self.long_caret_local(line, byte)?;
        Some(Rect::new(
            (ox + x) / scale,
            (oy + y) / scale,
            0.0,
            line.line_h / scale,
        ))
    }

    /// A long line's first baseline, physical px below its top: its first
    /// chunk's, shaped when the line was built, rounded as its glyphs are
    /// drawn at it — a fifth of the row above the row's foot only while
    /// that chunk is not shaped. On that estimate alone a `break-spaces`
    /// text in a baseline row would sit a pixel off a `word` one.
    fn long_baseline(&self, line: &LongLine) -> f32 {
        line.chunks
            .first()
            .and_then(|c| self.run(c.key))
            .and_then(|e| e.buffer.layout_runs().next())
            .map_or(line.line_h * 0.8, |r| r.line_y.round())
    }

    /// The caret for `byte`, in physical px from the long line's own
    /// origin: its x on its row, and that row's top. What `long_caret`
    /// places in the viewport and what a selection highlight measures
    /// between.
    fn long_caret_local(&self, line: &LongLine, byte: usize) -> Option<(f32, f32)> {
        let byte = byte.min(line.content.len());
        if let Some(w) = line.wrap_w
            && !line.chunks.is_empty()
        {
            let i = line.chunk_of_byte(byte);
            let c = &line.chunks[i];
            let local = byte - c.start;
            let (row0, head_x) = line.starts[i];
            let (r, x) = match self.run(c.key) {
                Some(e) if !c.rows.is_empty() => {
                    let r = c.rows.partition_point(|rs| rs.byte as usize <= local) - 1;
                    let run = e.buffer.layout_runs().next()?;
                    let cx = caret_x(&run, local.min(c.end - c.start)) + line.end_shift(i, local);
                    (r, cx - c.rows[r].x + if r == 0 { head_x } else { 0.0 })
                }
                _ => {
                    let linear = head_x + local as f32 * line.avg;
                    let r = (linear / w).floor();
                    (r as usize, linear - r * w)
                }
            };
            let y = (row0 as usize + r) as f32 * line.line_h;
            return Some((x, y));
        }
        let x = if line.chunks.is_empty() {
            0.0
        } else {
            let i = line.chunk_of_byte(byte);
            let c = &line.chunks[i];
            let local = byte - c.start;
            match self.run(c.key) {
                Some(e) if c.width.is_some() => {
                    let run = e.buffer.layout_runs().next()?;
                    let x = caret_x(&run, local.min(c.end - c.start));
                    line.prefix[i] + x + line.end_shift(i, local)
                }
                _ => line.prefix[i] + local as f32 * line.avg,
            }
        };
        Some((x, 0.0))
    }

    /// Selection rects for the byte range `from..to` of a long line, in
    /// physical px from the line's origin. One rect per row it covers:
    /// the first from the start caret to the row's end, whole rows
    /// between, and the last from the row's start to the end caret — the
    /// shape any selection over wrapped text has.
    fn long_highlight(&self, line: &LongLine, from: usize, to: usize) -> Vec<Rect> {
        let Some((x0, y0)) = self.long_caret_local(line, from) else {
            return Vec::new();
        };
        let Some((x1, y1)) = self.long_caret_local(line, to) else {
            return Vec::new();
        };
        let h = line.line_h;
        if (y1 - y0).abs() < f32::EPSILON {
            return vec![Rect::new(x0, y0, (x1 - x0).max(0.0), h)];
        }
        // Several rows: only a wrapped line has any, so it has a width.
        let w = line.wrap_w.unwrap_or_else(|| line.width());
        let mut out = vec![Rect::new(x0, y0, (w - x0).max(0.0), h)];
        let mut y = y0 + h;
        while y < y1 - h / 2.0 {
            out.push(Rect::new(0.0, y, w, h));
            y += h;
        }
        out.push(Rect::new(0.0, y1, x1.max(0.0), h));
        out
    }

    /// Selection rects for the byte range `from..to` of an ordinary
    /// shaped run, in physical px from the run's origin — cosmic-text's
    /// own `highlight`, which is what the editor paints with
    /// (`crates/kui-core/src/edit.rs`), so a selection over a label and
    /// one over a field are the same shape.
    fn run_highlight(entry: &CachedText, from: usize, to: usize) -> Vec<Rect> {
        let (a, b) = (entry.cursor_of(from), entry.cursor_of(to));
        let mut out = Vec::new();
        for run in entry.buffer.layout_runs() {
            if run.line_i < a.line || run.line_i > b.line {
                continue;
            }
            // The run's own height: a line holding a larger span is taller
            // than the paragraph's metric. An initial's is the lines it
            // drops through.
            let (dx, dy) = entry.shift(run.line_i);
            let (top, h) = match &entry.initial {
                Some(i) if run.line_i == 0 => (i.rect.y, i.rect.h),
                _ => (run.line_top + dy, run.line_height),
            };
            let mut any = false;
            for (x, w) in run.highlight(a, b) {
                any = true;
                out.push(Rect::new(x + dx, top, w.max(2.0), h));
            }
            // A selected newline on an empty line keeps the highlight
            // continuous, the way the editor's does.
            if !any && run.glyphs.is_empty() && b.line > run.line_i {
                out.push(Rect::new(dx, top, 2.0, h));
            }
        }
        out
    }

    /// The physical origin `emit` drew a place at: what a point is
    /// measured from and a rect is measured to.
    fn physical_origin(&self, place: &TextPlace) -> (f32, f32) {
        (
            crate::geom::snap_px(place.origin.x * self.scale),
            crate::geom::snap_px(place.origin.y * self.scale),
        )
    }

    /// A run's laid-out box, physical px in viewport space.
    fn physical_box(&self, place: &TextPlace, entry: &CachedText) -> Rect {
        let (ox, oy) = self.physical_origin(place);
        let (size, _) = entry.measure();
        Rect::new(ox, oy, size.w, size.h)
    }

    /// Where `point` (logical viewport px) lands in the text `key` drew;
    /// see `Core::text_hit`. With several runs, the run under the point,
    /// else the nearest one on the point's line, else the nearest line.
    pub(crate) fn hit_at(&self, key: Key, point: Vec2, prev: bool) -> Option<TextHit> {
        let runs = self.runs_of(key, prev);
        if runs.is_empty() {
            return None;
        }
        let px = point.x * self.scale;
        let py = point.y * self.scale;
        // Distance from a run's box: vertical first, so a point on a line
        // of runs picks among that line, then horizontal.
        let gap = |r: &Rect| {
            let dy = (r.y - py).max(py - (r.y + r.h)).max(0.0);
            let dx = (r.x - px).max(px - (r.x + r.w)).max(0.0);
            (dy, dx)
        };
        let (place, entry, base) = runs
            .iter()
            .min_by(|a, b| {
                let ga = gap(&self.entry_box(a.0, a.1));
                let gb = gap(&self.entry_box(b.0, b.1));
                ga.partial_cmp(&gb).unwrap_or(std::cmp::Ordering::Equal)
            })
            .copied()?;
        let (ox, oy) = self.physical_origin(place);
        let (byte, hit_top) = match entry {
            Entry::Long(line) => {
                let hit = self.long_hit(place, line, point)?;
                (hit.byte, oy + hit.line as f32 * line.line_h)
            }
            Entry::Run(entry) => {
                // Into the run's box vertically: the nearest run was
                // chosen for a point outside every run, and cosmic-text
                // answers a point above its first row with byte 0 whatever
                // the x — so a press in the padding above a line's text
                // placed the caret at its start (backlog C34). Clamped, it
                // hits the nearest row at that x.
                let bx = self.physical_box(place, entry);
                let py = py.clamp(bx.y, (bx.y + bx.h - 0.01).max(bx.y));
                let cursor = entry.hit(px - ox, py - oy)?;
                let row =
                    visual_line(&entry.buffer, cursor.line, cursor.index).map_or(0, |(l, _)| l);
                // An initial is on the first row.
                let top = entry.buffer.layout_runs().nth(row).map_or(0.0, |r| {
                    match entry.initial.is_some() && r.line_i == 0 {
                        true => 0.0,
                        false => r.line_top + entry.shift(r.line_i).1,
                    }
                });
                (entry.byte_of(cursor), oy + top)
            }
        };
        // The visual row within the node (AR30): the row the hit landed
        // on, placed among every row of every run the key covers by its
        // top edge, so runs side by side share a row and runs stacked
        // count in turn.
        let mut tops: Vec<f32> = runs
            .iter()
            .flat_map(|(p, e, _)| self.row_tops(p, e))
            .collect();
        tops.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        tops.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        let line = tops.iter().filter(|t| **t < hit_top - 0.5).count();
        Some(TextHit {
            byte: base + byte,
            line: line as u32,
        })
    }

    /// The caret rect for `byte` in the text `key` drew; see
    /// `Core::caret_rect`. A byte on the seam between two runs is the
    /// start of the later one, except at the very end.
    pub(crate) fn caret_at(&self, key: Key, byte: usize, prev: bool) -> Option<Rect> {
        let runs = self.runs_of(key, prev);
        let total = runs.last().map(|(_, e, base)| base + e.content().len())?;
        let byte = byte.min(total);
        let (place, entry, base) = runs
            .iter()
            .find(|(_, e, base)| byte < base + e.content().len())
            .or_else(|| runs.last())
            .copied()?;
        let byte = (byte - base).min(entry.content().len());
        let entry = match entry {
            Entry::Long(line) => return self.long_caret(place, line, byte),
            Entry::Run(entry) => entry,
        };
        let (ox, oy) = self.physical_origin(place);
        let (x, top, h) = entry.caret_local(byte)?;
        let scale = self.scale;
        Some(Rect::new(
            (ox + x) / scale,
            (oy + top) / scale,
            0.0,
            h / scale,
        ))
    }
}

/// The byte offset in `content` at which each of the buffer's paragraphs
/// starts. cosmic-text splits on every line ending it knows and keeps the
/// ending out of the paragraph's text, so each start is found by matching
/// the paragraph back onto the content and skipping the ending after it.
/// The word around `byte`: the run of like characters it sits in, where
/// "like" is one of three classes — word characters (alphanumeric or
/// `_`), whitespace, and everything else. At the very end of the text the
/// word before it, so a double click past the last character selects the
/// last word rather than nothing.
fn word_range(content: &str, byte: usize) -> (usize, usize) {
    if content.is_empty() {
        return (0, 0);
    }
    #[derive(PartialEq)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            Class::Word
        } else if c.is_whitespace() {
            Class::Space
        } else {
            Class::Other
        }
    };
    // Past the end (or on the boundary after the last character), the
    // word being pointed at is the one just passed, so step back into it.
    let at = floor_boundary(content, byte.min(content.len()));
    let at = if at >= content.len() {
        content.char_indices().next_back().map_or(0, |(i, _)| i)
    } else {
        at
    };
    let Some(here) = content[at..].chars().next().map(class) else {
        return (at, at);
    };
    let mut start = at;
    for (i, c) in content[..at].char_indices().rev() {
        if class(c) != here {
            break;
        }
        start = i;
    }
    let mut end = at;
    for (i, c) in content[at..].char_indices() {
        if class(c) != here {
            break;
        }
        end = at + i + c.len_utf8();
    }
    (start, end)
}

/// One shaped run's `lo..hi` as HTML, span by span: cosmic-text keeps the
/// attributes the text was shaped with, so the bold in a rich paragraph is
/// still readable off the buffer long after the spans that declared it are
/// gone.
fn html_of_run(entry: &CachedText, lo: usize, hi: usize, out: &mut String) {
    let starts = line_starts(&entry.buffer, &entry.content);
    for (li, line) in entry.buffer.lines.iter().enumerate() {
        let base = starts.get(li).copied().unwrap_or(0);
        let text = line.text();
        // A line an initial cut from its paragraph goes on unbroken.
        if li > 0 && !crate::initial::joined(&entry.buffer, li - 1) {
            // A newline inside one node's text is a line break in the
            // copy, the same way it is on screen.
            if base > lo && base <= hi {
                out.push_str("<br>");
            }
        }
        // `spans_iter` lists only the ranges something *changed* — a
        // plain paragraph has none at all and reads its line's defaults —
        // so this walks the line and asks per character, coalescing runs
        // that answer the same. `get_span` falls back to the defaults
        // itself, which is exactly the case a rich paragraph's gaps are.
        let attrs_list = line.attrs_list();
        let mut spans: Vec<(usize, usize, cosmic_text::AttrsOwned)> = Vec::new();
        for (i, _) in text.char_indices() {
            let a = cosmic_text::AttrsOwned::new(&attrs_list.get_span(i));
            match spans.last_mut() {
                Some((_, end, prev)) if *prev == a && *end == i => {
                    *end = i + text[i..].chars().next().map_or(1, char::len_utf8);
                }
                _ => spans.push((i, i + text[i..].chars().next().map_or(1, char::len_utf8), a)),
            }
        }
        for (start, end, attrs) in &spans {
            let (s, e) = (base + start, base + end);
            let (s, e) = (s.max(lo), e.min(hi));
            if s >= e {
                continue;
            }
            let piece = &entry.content[s..e];
            // Heavier than the line's default, which is the family's
            // regular (F100): a family whose bold face is its SemiBold
            // bolds at 600, and one whose only face is 700 is regular
            // there.
            let bold = attrs.weight > attrs_list.defaults().weight
                || attrs
                    .cache_key_flags
                    .contains(crate::weights::SYNTHETIC_BOLD);
            let italic = attrs.style != cosmic_text::Style::Normal;
            if let Some(c) = attrs.color_opt {
                let _ = std::fmt::Write::write_fmt(
                    out,
                    format_args!(
                        "<span style=\"color:#{:02x}{:02x}{:02x}\">",
                        c.r(),
                        c.g(),
                        c.b()
                    ),
                );
            }
            if bold {
                out.push_str("<b>");
            }
            if italic {
                out.push_str("<i>");
            }
            escape_into(piece, out);
            if italic {
                out.push_str("</i>");
            }
            if bold {
                out.push_str("</b>");
            }
            if attrs.color_opt.is_some() {
                out.push_str("</span>");
            }
        }
    }
}

/// HTML-escapes into `out`. The four that matter in element content and
/// nothing else: a clipboard flavour is not a document, and over-escaping
/// is what turns a copied apostrophe into `&#39;` in someone's email.
fn escape_into(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
}

/// The nearest char boundary at or below `i`, so a slice taken from a/// The
/// nearest char boundary at or below `i`, so a slice taken from a
/// selection never splits a character. A selection's ends come from
/// shaping and are boundaries already; this is for the arithmetic around
/// them (a clamp, a saturating subtraction) that has no such guarantee.
fn floor_boundary(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn line_starts(buffer: &Buffer, content: &str) -> Vec<usize> {
    paragraph_starts(buffer, content).collect()
}

/// Where each of `buffer`'s paragraphs starts in `content`, in order.
/// cosmic-text splits the text at line endings and keeps the pieces, so
/// the ending bytes between two paragraphs are found again in `content`
/// — any of the four spellings — and skipped. No allocation: the two
/// conversions below walk this once and stop.
fn paragraph_starts<'a>(buffer: &'a Buffer, content: &'a str) -> impl Iterator<Item = usize> + 'a {
    let mut at = 0usize;
    buffer.lines.iter().map(move |line| {
        let start = at.min(content.len());
        at += line.text().len();
        let rest = &content[at.min(content.len())..];
        for ending in ["\r\n", "\n\r", "\n", "\r"] {
            if rest.starts_with(ending) {
                at += ending.len();
                break;
            }
        }
        start
    })
}

/// The visual line (0-based over every wrapped line of the buffer) that
/// byte `index` of paragraph `line_i` lays out on, and that run's ordinal
/// in `layout_runs()` (the same number, kept apart for reading): the run
/// whose glyphs cover the byte, else the last run that starts before it —
/// a byte with no glyph inside the paragraph is whitespace a `Word` break
/// swallowed, which ends the row it broke, and the end of the paragraph
/// ends its last — else the paragraph's last run, for a paragraph with no
/// glyphs. The paragraph's last run whatever the byte, as it was, put a
/// caret on a swallowed space at the end of the whole paragraph.
fn visual_line(buffer: &Buffer, line_i: usize, index: usize) -> Option<(usize, usize)> {
    let mut last_of_line = None;
    let mut before = None;
    for (n, run) in buffer.layout_runs().enumerate() {
        if run.line_i != line_i {
            if last_of_line.is_some() {
                break;
            }
            continue;
        }
        last_of_line = Some(n);
        if run.glyphs.iter().any(|g| g.start <= index && index < g.end) {
            return Some((n, n));
        }
        if run
            .glyphs
            .iter()
            .map(|g| g.start)
            .min()
            .is_some_and(|s| s <= index)
        {
            before = Some(n);
        }
    }
    before.or(last_of_line).map(|n| (n, n))
}

/// Where the caret sits for byte `index` inside `run`, physical px from the
/// text origin: the leading edge of the glyph covering it — its right edge
/// in a right-to-left run — and past the last glyph at the run's end.
fn caret_x(run: &cosmic_text::LayoutRun<'_>, index: usize) -> f32 {
    if let Some(g) = run
        .glyphs
        .iter()
        .find(|g| g.start <= index && index < g.end)
    {
        // Use the same equal grapheme shares as Places when a ligature
        // spans several characters. An interior byte of a grapheme
        // stays at its leading edge, even inside a UTF-8 scalar.
        use unicode_segmentation::UnicodeSegmentation;
        let offset = if index == g.start {
            0.0
        } else {
            let cluster = &run.text[g.start..g.end];
            let mut before = 0;
            let mut total = 0;
            for (start, _) in cluster.grapheme_indices(true) {
                if g.start + start <= index {
                    before = total;
                }
                total += 1;
            }
            g.w / total.max(1) as f32 * before as f32
        };
        return if g.level.is_rtl() {
            g.x + g.w - offset
        } else {
            g.x + offset
        };
    }
    match run.glyphs.last() {
        Some(g) if !g.level.is_rtl() => g.x + g.w,
        Some(g) => g.x,
        None => 0.0,
    }
}

impl Default for TextSystem {
    fn default() -> Self {
        Self::new(true)
    }
}

/// The physical wrap width an entry needs for a logical `max_w`: none when
/// the unwrapped text already fits (or no width was given).
fn wrap_target(entry: &CachedText, max_w_logical: Option<f32>, scale: f32) -> Option<f32> {
    let max_w = max_w_logical?;
    let intrinsic_fits = entry.intrinsic.w <= max_w * scale + 0.5;
    (!intrinsic_fits).then_some(max_w * scale)
}

/// Re-lays the entry's buffer out at `target` (physical px) if it is not
/// already there.
/// Whether a buffer laid out at `current` needs laying out again for
/// `target`: a wrap width that moved by half a physical pixel or less is
/// the same wrap, which is what keeps a box that jitters by float error
/// from reshaping its text every frame. The one rule for the text cache
/// and the editors alike.
pub(crate) fn wrap_differs(current: Option<f32>, target: Option<f32>) -> bool {
    match (current, target) {
        (None, None) => false,
        (Some(a), Some(b)) => (a - b).abs() > 0.5,
        _ => true,
    }
}

fn wrap_entry(entry: &mut CachedText, fs: &mut FontSystem, target: Option<f32>) {
    if wrap_differs(entry.wrap, target) {
        if let Some(i) = &mut entry.initial {
            i.uncut(&mut entry.buffer);
        }
        entry.access.take();
        entry.buffer.set_size(target, None);
        entry.buffer.shape_until_scroll(fs, false);
        entry.wrap = target;
        if let Some(i) = &mut entry.initial {
            i.place(&mut entry.buffer, fs);
        }
    }
}

impl CachedText {
    /// The byte offset in `content` that `cursor` (a paragraph and an
    /// index into it) names, clamped to the content.
    fn byte_of(&self, cursor: cosmic_text::Cursor) -> usize {
        let start = paragraph_starts(&self.buffer, &self.content)
            .nth(cursor.line)
            .unwrap_or(0);
        (start + cursor.index).min(self.content.len())
    }

    /// The cursor at `byte`: the paragraph starting at or before it — the
    /// last one that does — and the offset inside that paragraph's own
    /// text, clamped to it. The inverse of [`Self::byte_of`]; the one
    /// place the byte ↔ paragraph arithmetic lives, where three copies
    /// used to (`run_anchor`, `run_highlight`, `caret_at`).
    fn cursor_of(&self, byte: usize) -> cosmic_text::Cursor {
        let mut li = 0;
        let mut start = 0;
        for (i, s) in paragraph_starts(&self.buffer, &self.content).enumerate() {
            if s <= byte {
                (li, start) = (i, s);
            } else {
                break;
            }
        }
        let len = self.buffer.lines.get(li).map_or(0, |l| l.text().len());
        cosmic_text::Cursor::new(li, (byte - start).min(len))
    }

    /// The caret for byte `byte` of the run as it is laid out, physical px
    /// from the text's origin: its x, its row's top and the row's height.
    /// What `caret_at` places in the viewport and `caret_in` answers for a
    /// text no node drew.
    fn caret_local(&self, byte: usize) -> Option<(f32, f32, f32)> {
        let cursor = self.cursor_of(byte);
        let (_, run_no) = visual_line(&self.buffer, cursor.line, cursor.index)?;
        let run = self.buffer.layout_runs().nth(run_no)?;
        let (dx, dy) = self.shift(run.line_i);
        let x = caret_x(&run, cursor.index) + dx;
        // Beside an initial the caret is as tall as the letter.
        let (top, h) = match &self.initial {
            Some(i) if run.line_i == 0 => (i.rect.y, i.rect.h),
            _ => (run.line_top + dy, run.line_height),
        };
        Some((x, top, h))
    }

    /// How far the runs of buffer line `line_i` are drawn from where the
    /// buffer lays them, physical px: nothing, but for a text with an
    /// initial ([`Initial::shift`]).
    fn shift(&self, line_i: usize) -> (f32, f32) {
        self.initial
            .as_ref()
            .map_or((0.0, 0.0), |i| i.shift(line_i))
    }

    /// The buffer's hit test at a point drawn where `shift` draws its
    /// runs, physical px from the text's origin.
    fn hit(&self, x: f32, y: f32) -> Option<cosmic_text::Cursor> {
        match &self.initial {
            Some(i) => {
                let (x, y) = i.to_buffer(x, y);
                self.buffer.hit(x, y)
            }
            None => self.buffer.hit(x, y),
        }
    }

    /// Whether the text, as laid out, is short of its content: a line
    /// past its budget, or the ellipsis the shaper puts where it cut —
    /// the one glyph whose byte range is empty, pinned to the seam
    /// between what shows and what does not. A long line has no budget.
    fn cut(&self) -> bool {
        let cap = line_cap(self.max_lines);
        self.buffer
            .layout_runs()
            .enumerate()
            .any(|(i, run)| i >= cap || run.glyphs.iter().any(|g| g.start == g.end))
    }

    /// The text's size and rows as laid out: [`measure_run`].
    fn measure(&self) -> (Size, u32) {
        measure_run(&self.buffer, self.max_lines, self.initial.as_deref())
    }

    fn new(
        storage: RunStorage,
        content: String,
        style: &TextStyle,
        fs: &mut FontSystem,
        frame_no: u64,
    ) -> Self {
        let RunStorage {
            mut buffer,
            glyphs: templates,
            deco,
            span_deco,
        } = storage;
        let fixed_layout = if style.initial_letter < 2 {
            buffer.layout_for_display(fs)
        } else {
            buffer.shape_until_scroll(fs, false);
            false
        };
        let max_lines = line_budget(style);
        // A drop cap where the text asks for one and can have it: not
        // under a line budget, which counts the lines it moves, and not
        // right to left.
        let gap = buffer.metrics().font_size * INITIAL_GAP;
        let initial = (style.initial_letter >= 2 && max_lines == 0 && !has_rtl(&content))
            .then(|| Initial::cut(&mut buffer, fs, style.initial_letter, gap))
            .flatten()
            .map(Box::new);
        let (intrinsic, _) = measure_run(&buffer, max_lines, initial.as_deref());
        let glyphs: usize = buffer.layout_runs().map(|r| r.glyphs.len()).sum();
        let glyph_bytes = if fixed_layout {
            FIXED_GLYPH_BYTES
        } else {
            ENTRY_GLYPH_BYTES
        };
        // An edit can repeatedly shorten a row. Its vectors keep their
        // high-water capacity, so charge at least the storage we carry.
        let retained = if let [line] = &buffer.lines[..] {
            line.layout_opt()
                .and_then(|layout| layout.first())
                .map_or(0, |l| {
                    l.glyphs.capacity() * size_of::<cosmic_text::LayoutGlyph>()
                })
                + templates.capacity() * size_of::<GlyphTemplate>()
                + deco.capacity() * size_of::<DecoTemplate>()
                + span_deco.capacity() * size_of::<SpanDeco>()
        } else {
            0
        };
        Self {
            buffer,
            bytes: ENTRY_BASE_BYTES + content.len() + (glyph_bytes * glyphs).max(retained),
            content,
            wrap: None,
            intrinsic,
            max_lines,
            clamp_w: style.wrap == TextWrap::None || style.ellipsis,
            fixed_layout,
            last_used: frame_no,
            label_use: LabelUse::Ordinary,
            glyphs: templates,
            deco,
            span_deco,
            access: Default::default(),
            glyphs_built_for: None,
            claimed: u64::MAX,
            claimed_wrap: None,
            breaks_anywhere: style.wrap == TextWrap::Glyph,
            min_content: None,
            initial,
        }
    }

    /// A copy laid out as this one is, for a second node that draws the
    /// same text at another width ([`TextSystem::own_wrap`]): the shaped
    /// buffer, not the templates, which the copy builds when drawn.
    fn fork(&self, frame_no: u64) -> Self {
        Self {
            buffer: self.buffer.clone(),
            content: self.content.clone(),
            wrap: self.wrap,
            intrinsic: self.intrinsic,
            max_lines: self.max_lines,
            clamp_w: self.clamp_w,
            fixed_layout: self.fixed_layout,
            last_used: frame_no,
            label_use: LabelUse::Ordinary,
            bytes: self.bytes,
            glyphs: Vec::new(),
            deco: Vec::new(),
            span_deco: self.span_deco.clone(),
            access: Default::default(),
            glyphs_built_for: None,
            claimed: u64::MAX,
            claimed_wrap: None,
            breaks_anywhere: self.breaks_anywhere,
            min_content: self.min_content,
            initial: self.initial.clone(),
        }
    }

    /// The widest stretch of this text that no break opportunity falls
    /// inside, physical px — CSS's min-content: the longest word under
    /// `word` and `break-spaces` (a word longer than the box still breaks
    /// between glyphs when drawn, as `overflow-wrap: break-word` does in
    /// CSS, which leaves the min-content alone), the widest glyph under
    /// `glyph`, and the whole line under `none` or an ellipsis, which
    /// never wrap. Trailing whitespace hangs, as in CSS. Read off the
    /// shaped glyphs of whatever width the buffer was last laid out at —
    /// a glyph's advance is the same at every width — with the breaks
    /// `unicode-linebreak` finds, so asking lays nothing out.
    fn min_content(&mut self) -> f32 {
        if let Some(w) = self.min_content {
            return w;
        }
        let w = if self.clamp_w {
            self.intrinsic.w
        } else {
            // Beside an initial a row is narrower by its indent.
            widest_unbreakable(&self.buffer, self.breaks_anywhere)
                + self.initial.as_ref().map_or(0.0, |i| i.indent)
        };
        self.min_content = Some(w);
        w
    }
}

/// [`CachedText::min_content`]'s walk: every run of a line in order, a
/// stretch closing at each glyph a break falls before, and a stretch's
/// width up to its last glyph that is not whitespace.
fn widest_unbreakable(buffer: &Buffer, anywhere: bool) -> f32 {
    let mut widest = 0.0f32;
    let mut line = usize::MAX;
    let mut breaks: Vec<usize> = Vec::new();
    let (mut run_w, mut ink) = (0.0f32, 0.0f32);
    for run in buffer.layout_runs() {
        if run.line_i != line {
            widest = widest.max(ink);
            (run_w, ink) = (0.0, 0.0);
            line = run.line_i;
            breaks.clear();
            if !anywhere {
                breaks.extend(unicode_linebreak::linebreaks(run.text).map(|(i, _)| i));
            }
        }
        for g in run.glyphs {
            if anywhere || breaks.binary_search(&g.start).is_ok() {
                widest = widest.max(ink);
                (run_w, ink) = (0.0, 0.0);
            }
            run_w += g.w;
            let blank = run
                .text
                .get(g.start..g.end)
                .is_some_and(|t| t.chars().all(char::is_whitespace));
            if !blank {
                ink = run_w;
            }
        }
    }
    widest.max(ink)
}

/// The shaper's metrics for a font size and line height in physical px,
/// each at least one pixel: cosmic-text asserts a line height is not 0,
/// which aborted a Node or Lua process over `lineHeight = 0` (or a size
/// under 0.4, whose derived height rounds to 0), and a negative one spun
/// its layout without end. A NaN or an infinity is a pixel too. Every
/// buffer kui shapes into is made through here.
pub(crate) fn shaper_metrics(size: f32, line_height: f32) -> Metrics {
    let px = |v: f32| if v.is_finite() { v.max(1.0) } else { 1.0 };
    Metrics::new(px(size), px(line_height))
}

/// `s` as the shaper can take it: one bidi paragraph a line (backlog
/// FZ6). cosmic-text breaks lines at `\n` and `\r` alone, but Unicode's
/// bidi algorithm ends a paragraph at every character of class B — the
/// information separators U+001C–U+001E, NEL (U+0085) and the paragraph
/// separator (U+2029) too — and cosmic-text asserts that each paragraph
/// it is handed in one line runs the way the first does: `a\u{1e}א`
/// panicked the shaper. Each is swapped for a character of the same
/// length in UTF-8 that ends nothing, so every byte offset into the text
/// — a caret's, a selection's, a span's — still lands where it did: the
/// unit separator (U+001F) for the other three, a C1 control (U+0080) for
/// NEL, the line separator (U+2028) for the paragraph one. They draw as
/// what they are, nothing. Borrowed when there is none, which is always
/// but for text that carries them.
pub(crate) fn one_paragraph(s: &str) -> std::borrow::Cow<'_, str> {
    let ends = |c: char| matches!(c, '\u{1c}'..='\u{1e}' | '\u{85}' | '\u{2029}');
    if !s.contains(ends) {
        return std::borrow::Cow::Borrowed(s);
    }
    std::borrow::Cow::Owned(
        s.chars()
            .map(|c| match c {
                '\u{1c}'..='\u{1e}' => '\u{1f}',
                '\u{85}' => '\u{80}',
                '\u{2029}' => '\u{2028}',
                c => c,
            })
            .collect(),
    )
}

/// A buffer set up for the style's line breaking: cosmic-text's wrap mode,
/// plus tail ellipsizing at the line budget when asked for.
fn new_buffer(style: &TextStyle, scale: f32) -> Buffer {
    let metrics = shaper_metrics(style.size * scale, style.line_height * scale);
    let mut buffer = Buffer::new_empty(metrics);
    buffer.set_wrap(match style.wrap {
        TextWrap::Word | TextWrap::BreakSpaces => Wrap::WordOrGlyph,
        TextWrap::Glyph => Wrap::Glyph,
        TextWrap::None => Wrap::None,
    });
    if style.ellipsis {
        let lines = line_budget(style).max(1);
        buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(lines)));
    }
    buffer.set_size(None, None);
    buffer
}

/// The line budget a style implies: `max_lines`, or one line when only
/// `ellipsis` is set (0 = unlimited).
fn line_budget(style: &TextStyle) -> usize {
    if style.max_lines > 0 {
        style.max_lines as usize
    } else if style.ellipsis {
        1
    } else {
        0
    }
}

fn line_cap(max_lines: usize) -> usize {
    if max_lines == 0 {
        usize::MAX
    } else {
        max_lines
    }
}

/// The room after an initial letter, in ems of the text's size.
const INITIAL_GAP: f32 = 0.25;

/// [`measure_buffer`] for a text node's run: with an initial, its rows
/// where they are drawn and the letter's box, which is as tall as the
/// lines it drops through however few rows are beside it. The letter is
/// not a row of its own.
fn measure_run(buffer: &Buffer, max_lines: usize, initial: Option<&Initial>) -> (Size, u32) {
    let Some(i) = initial else {
        return measure_buffer(buffer, max_lines);
    };
    let (mut w, mut h, mut rows) = (i.rect.w, i.rect.h, 0u32);
    for run in buffer.layout_runs().skip(1) {
        let (dx, dy) = i.shift(run.line_i);
        w = w.max(dx + run.line_w);
        h = h.max(run.line_top + dy + run.line_height);
        rows += 1;
    }
    (Size::new(w, h), rows.max(i.lines))
}

/// Physical size of the laid-out buffer plus its line count (both capped
/// by the line budget).
/// The widest laid-out line and the line count of `buffer`, up to
/// `max_lines` of them (0 = all), as physical px: what a text node and an
/// editor both measure themselves by.
pub(crate) fn measure_buffer(buffer: &Buffer, max_lines: usize) -> (Size, u32) {
    let mut w = 0.0f32;
    let mut lines = 0u32;
    // Lines as tall as their tallest span (`Span::size`): the sum of the
    // runs' own heights, and the metric times the count when every run is
    // the metric's, exactly as before.
    let lh = buffer.metrics().line_height;
    let (mut sum, mut uniform) = (0.0f32, true);
    for run in buffer.layout_runs().take(line_cap(max_lines)) {
        w = w.max(run.line_w);
        lines += 1;
        sum += run.line_height;
        uniform &= run.line_height == lh;
    }
    (
        Size::new(w, if uniform { lines as f32 * lh } else { sum }),
        lines,
    )
}

impl TextSystem {
    pub(crate) fn intrinsic(&mut self, id: TextId) -> Size {
        let scale = self.scale;
        if let Some(line) = self.long_of(id) {
            return Size::new(line.width() / scale, line.line_h / scale);
        }
        let e = self.entry_mut(id);
        Size::new(e.intrinsic.w / scale, e.intrinsic.h / scale)
    }

    /// Text `id`'s min-content width, logical px: see
    /// [`CachedText::min_content`]. A long line is 0 — its rows are broken
    /// to any width, and measuring its words would shape what C19 exists
    /// not to.
    pub(crate) fn min_content(&mut self, id: TextId) -> f32 {
        let scale = self.scale;
        if self.long_of(id).is_some() {
            return 0.0;
        }
        self.entry_mut(id).min_content() / scale
    }

    /// The long line behind one of this frame's texts, if it is one.
    fn long_of(&self, id: TextId) -> Option<&LongLine> {
        self.long(self.frame[id.0 as usize].cache_key)
    }

    pub(crate) fn wrapped(&mut self, id: TextId, max_w: f32, fs: &mut FontSystem) -> Size {
        let scale = self.scale;
        if self.long_of(id).is_some() {
            // The box, not the line, is the node's width: emission clips a
            // single row to it, or the rows are broken to it.
            let key = self.frame[id.0 as usize].cache_key;
            let (size, rows) = self.long_size(key, Some(max_w * scale));
            self.long_mut(key).expect("a long line").laid_rows = rows;
            return Size::new(size.w / scale, size.h / scale);
        }
        self.ensure_wrap(id, max_w, fs);
        let e = self.entry_mut(id);
        let (mut m, _) = e.measure();
        if e.clamp_w {
            // The line may run past the box; the box, not the line, is
            // the node's width (emission clips to it).
            m.w = m.w.min(max_w * scale);
        }
        Size::new(m.w / scale, m.h / scale)
    }
}

impl TextSystem {
    /// The first line's baseline of text `id` as `wrapped` last laid it
    /// out, logical px below its top. A run's `line_y`, rounded as the glyphs are drawn at
    /// it; a long line's is [`Self::long_baseline`]. An empty text is one
    /// line of its own metrics.
    pub(crate) fn baseline(&mut self, id: TextId) -> f32 {
        let scale = self.scale;
        if let Some(line) = self.long_of(id) {
            return self.long_baseline(line) / scale;
        }
        let e = self.entry_mut(id);
        // Past an initial, the first row's: the letter's foot is lines down.
        let b = e
            .buffer
            .layout_runs()
            .find(|r| e.initial.is_none() || r.line_i > 0)
            .map_or(e.buffer.metrics().line_height * 0.8, |r| {
                r.line_y.round() + e.shift(r.line_i).1
            });
        b / scale
    }
}

/// The generic families resolve to a face that is what its name says:
/// upright, and monospaced for `Mono`.
#[cfg(test)]
mod default_families {
    fn fixture() -> FontSystem {
        let mut db = cosmic_text::fontdb::Database::new();
        for (family, fixed_pitch) in [
            ("Noto Sans", false),
            ("Noto Serif", false),
            ("Noto Sans Mono", true),
        ] {
            db.load_font_data(crate::stock_face::build(&crate::stock_face::Face {
                family,
                fixed_pitch,
                ..crate::stock_face::Face::LIGA
            }));
        }
        font_system_with("en-US".into(), db)
    }

    use super::*;
    use cosmic_text::Family;
    use cosmic_text::fontdb::FaceInfo;

    /// The face `M` shapes with under `family`, on the database as
    /// `new_font_system` set it up.
    fn resolved(fs: &mut FontSystem, family: Family<'_>) -> Option<FaceInfo> {
        let mut buffer = Buffer::new(fs, Metrics::new(14.0, 18.0));
        buffer.set_text("M", &Attrs::new().family(family), Shaping::Advanced, None);
        buffer.shape_until_scroll(fs, false);
        let id = buffer.layout_runs().next()?.glyphs.first()?.font_id;
        fs.db().face(id).cloned()
    }

    #[test]
    fn mono_is_an_upright_monospaced_face() {
        let mut fs = fixture();
        if !fs.db().faces().any(|f| f.monospaced) {
            eprintln!("skipped: no monospaced face installed");
            return;
        }
        let face = resolved(&mut fs, Family::Monospace).expect("M shapes in Mono");
        let mono = default_families(&fs)[2].to_string();
        assert_eq!(
            face.style,
            cosmic_text::Style::Normal,
            "Mono ({mono}) resolved to {:?}",
            face.post_script_name
        );
        assert!(
            face.monospaced,
            "Mono ({mono}) resolved to {:?}, which is not monospaced",
            face.post_script_name
        );
    }

    #[test]
    fn sans_and_serif_are_upright_and_not_monospaced() {
        let mut fs = fixture();
        if fs.db().faces().next().is_none() {
            eprintln!("skipped: no face installed");
            return;
        }
        let [sans, serif, _] = default_families(&fs).map(str::to_string);
        for (family, name) in [(Family::SansSerif, sans), (Family::Serif, serif)] {
            let face = resolved(&mut fs, family).expect("M shapes");
            assert_eq!(
                face.style,
                cosmic_text::Style::Normal,
                "{name} resolved to {:?}",
                face.post_script_name
            );
            assert!(
                !face.monospaced,
                "{name} resolved to {:?}, which is monospaced",
                face.post_script_name
            );
        }
    }

    /// Every name pinned is one an installed face answers to, so
    /// `Family::Name(pinned)` and the generic family agree.
    #[test]
    fn pinned_names_are_installed_or_cosmic_texts_own() {
        let fs = fixture();
        let db = fs.db();
        for (name, list) in default_families(&fs).into_iter().zip(BUNDLED_FAMILIES) {
            let installed = db
                .faces()
                .any(|f| f.families.iter().any(|(fam, _)| fam == name));
            let on_list = list.contains(&name);
            assert!(
                installed == on_list,
                "{name}: installed {installed}, on the platform list {on_list}"
            );
        }
    }
}

/// A face whose glyph advances cannot be measured never reaches the shaper.
/// macOS's GB18030 Bitmap has no `head`, `hhea` or `hmtx`;
/// it says it is fixed-pitch and maps the ideographs, so Han text in
/// `Mono` fell back to it, and its advances came out infinite: every glyph
/// after one was placed at infinity, and a debug build overflowed in
/// `LayoutGlyph::physical`. The fixture faces stand in for it here.
#[cfg(test)]
mod unmeasurable_faces {
    use super::*;
    use crate::testing::{font_face, han_face, unmeasurable_face};
    use cosmic_text::Family;
    use cosmic_text::fontdb::{Database, Source};

    /// A session font system over the fixture faces alone: a monospaced
    /// family without Han, pinned as `Mono`, the face without metrics that
    /// maps 字 and says it is fixed-pitch, and a proportional face that
    /// maps it too.
    fn font_system() -> FontSystem {
        let mut db = Database::new();
        for bytes in [
            font_face("Kui Mono", 400, false, true),
            unmeasurable_face("Kui Bitmap"),
            han_face("Kui Han"),
        ] {
            db.load_font_source(Source::Binary(std::sync::Arc::new(bytes)));
        }
        let mut fs = font_system_with("en-US".into(), db);
        fs.db_mut().set_monospace_family("Kui Mono");
        fs
    }

    fn family(fs: &FontSystem, id: cosmic_text::fontdb::ID) -> String {
        fs.db()
            .face(id)
            .map_or_else(String::new, |f| f.families[0].0.clone())
    }

    #[test]
    fn a_face_without_metrics_is_not_in_the_database() {
        let fs = font_system();
        let families: Vec<String> = fs.db().faces().map(|f| family(&fs, f.id)).collect();
        assert_eq!(families, ["Kui Mono", "Kui Han"]);
    }

    /// "字 a" in `Mono`: 字 from the face that can say how wide it is, the
    /// space and the `a` from the monospaced family after it, every glyph
    /// at a finite place.
    #[test]
    fn han_in_mono_falls_back_to_a_face_that_measures() {
        let mut fs = font_system();
        let mut buffer = Buffer::new(&mut fs, Metrics::new(14.0, 21.0));
        let attrs = Attrs::new().family(Family::Monospace);
        buffer.set_text("字 a", &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fs, false);
        let run = buffer.layout_runs().next().expect("one line");
        let glyphs: Vec<(&str, f32, f32, String)> = run
            .glyphs
            .iter()
            .map(|g| (&run.text[g.start..g.end], g.x, g.w, family(&fs, g.font_id)))
            .collect();
        for &(text, x, w, _) in &glyphs {
            assert!(x.is_finite() && w.is_finite(), "{text:?} at {x}, {w} wide");
        }
        let faces: Vec<(&str, &str)> = glyphs.iter().map(|g| (g.0, g.3.as_str())).collect();
        assert_eq!(
            faces,
            [("字", "Kui Han"), (" ", "Kui Mono"), ("a", "Kui Mono")]
        );
        // The fixture's advance is half an em, 7 px at 14.
        let xs: Vec<f32> = glyphs.iter().map(|g| g.1).collect();
        assert_eq!(xs, [0.0, 7.0, 14.0]);
        for glyph in run.glyphs {
            glyph.physical((0.0, 0.0), 1.0);
        }
    }
}

/// The long-line scans searched from the end they are nearest (backlog
/// C57) answer what the forward walks they replaced answered.
#[cfg(test)]
mod scans {
    use super::*;

    /// `chunk_ranges` as it was: every second half walked forwards for its
    /// first and last tab and its last whitespace, and every window for
    /// its last grapheme boundary.
    fn chunk_ranges_forwards(content: &str) -> Vec<(usize, usize)> {
        use unicode_segmentation::UnicodeSegmentation;
        if content.len() < LONG_LINE_BYTES {
            return vec![(0, content.len())];
        }
        let bytes = content.as_bytes();
        let mut out = Vec::new();
        let mut start = 0usize;
        while start < content.len() {
            let mut window_end = (start + CHUNK_BYTES).min(content.len());
            while !content.is_char_boundary(window_end) {
                window_end -= 1;
            }
            let window = &content[start..window_end];
            let mut from = (CHUNK_BYTES / 2).min(window.len());
            while !window.is_char_boundary(from) {
                from += 1;
            }
            let off_stops = start > 0 && bytes[start - 1] != b'\t';
            let early_tab = match off_stops {
                true => window[..from].find('\t'),
                false => None,
            };
            let end = if let Some(t) = early_tab {
                start + t + 1
            } else if window_end == content.len() && !(off_stops && window[from..].contains('\t')) {
                window_end
            } else {
                let (mut first_tab, mut last_tab, mut space) = (None, None, None);
                for (i, c) in window[from..].char_indices() {
                    if c.is_whitespace() {
                        let end = from + i + c.len_utf8();
                        space = Some(end);
                        if c == '\t' {
                            first_tab = first_tab.or(Some(end));
                            last_tab = Some(end);
                        }
                    }
                }
                let tab = if off_stops { first_tab } else { last_tab };
                match tab.or(space) {
                    Some(i) => start + i,
                    None => {
                        let mut cut = 0usize;
                        for (i, _) in window.grapheme_indices(true) {
                            if i == 0 {
                                continue;
                            }
                            cut = i;
                        }
                        if cut == 0 { window_end } else { start + cut }
                    }
                }
            };
            out.push((start, end));
            start = end;
        }
        out
    }

    /// A line of `len` bytes or more drawn from `pieces`, by a fixed
    /// sequence so a failure names its seed.
    fn line(seed: u64, len: usize, pieces: &[&str]) -> String {
        let mut s = seed | 1;
        let mut out = String::new();
        while out.len() < len {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            out.push_str(pieces[(s % pieces.len() as u64) as usize]);
        }
        out
    }

    #[test]
    fn a_long_line_is_cut_where_the_forward_walk_cut_it() {
        let kinds: [&[&str]; 6] = [
            // Prose, a space within a word or two.
            &["lorem", "ipsum", " ", "dolor", " ", "sit", "amet,", " "],
            // Code indented and aligned by tabs, on and off the stops.
            &[
                "\t",
                "fn",
                " ",
                "x",
                "\t\t",
                "let",
                "abcdefghijklmnopqrstuvwxyz0123456789",
            ],
            // Minified: no whitespace at all, the grapheme fallback.
            &["{\"a\":1,", "\"bb\":[2,3],", "\"c\":\"d\"}", "é", "字"],
            // Whitespace past ASCII: no-break, ideographic, em space.
            &["слово", "\u{a0}", "漢字", "\u{3000}", "x", "\u{2003}"],
            // Clusters a byte cut would split: combining marks, flags, ZWJ.
            &["e\u{301}", "🇺🇦", "🇯🇵", "👩\u{200d}💻", "a", "\u{fe0f}"],
            // A tab between long tab-free stretches, so chunks start off the stops.
            &["\t", &"y".repeat(700), "z z", "🇺🇦"],
        ];
        for (k, pieces) in kinds.iter().enumerate() {
            for seed in 0..12u64 {
                let content = line(
                    seed * 7919 + k as u64,
                    LONG_LINE_BYTES * 3 + seed as usize * 97,
                    pieces,
                );
                assert_eq!(
                    chunk_ranges(&content),
                    chunk_ranges_forwards(&content),
                    "kind {k}, seed {seed}"
                );
            }
        }
    }

    /// The block scan finds a break at every offset of a block and of the
    /// tail after the last one, and none where there is none.
    #[test]
    fn a_line_break_is_found_at_every_offset() {
        for len in [0, 1, 31, 32, 33, 64, 100] {
            let plain = "a".repeat(len);
            assert!(!has_line_break(&plain), "len {len}");
            for at in 0..len {
                for brk in ['\n', '\r'] {
                    let mut s = plain.clone().into_bytes();
                    s[at] = brk as u8;
                    let s = String::from_utf8(s).unwrap();
                    assert!(has_line_break(&s), "len {len}, at {at}, {brk:?}");
                }
            }
        }
    }
}

/// A system with no font the shaper can read — a container with nothing
/// installed — gets the last-resort face, so text shapes instead of
/// cosmic-text panicking for want of a default font.
#[cfg(test)]
mod no_system_fonts {
    use super::*;
    use cosmic_text::Family;
    use cosmic_text::fontdb::Database;

    #[test]
    fn catalogs_share_faces_until_a_session_mutates_the_database() {
        let mut db = Database::new();
        let bytes = std::sync::Arc::new(crate::stock_face::build(&crate::stock_face::Face::LIGA));
        db.load_font_source(fontdb::Source::SharedFile("installed.ttf".into(), bytes));
        let catalog = std::sync::Arc::new(FontCatalog::from_db("en-US".into(), db));
        let session = crate::Session::with_font_catalog(catalog.clone());
        let id = catalog.db.faces().next().unwrap().id;
        let mut state = session.state();
        let fonts = &mut state.fonts;
        assert!(fonts.get_font(id, fontdb::Weight::NORMAL).is_some());
        assert!(std::ptr::eq(fonts.db(), &*catalog.db));
        fonts.db_mut().remove_face(id);
        assert!(fonts.db().face(id).is_none());
        assert!(catalog.db.face(id).is_some());
    }

    #[test]
    fn a_catalog_defers_the_file_index_until_a_reload() {
        let mut db = Database::new();
        let bytes = std::sync::Arc::new(crate::stock_face::build(&crate::stock_face::Face::LIGA));
        db.load_font_source(fontdb::Source::SharedFile("installed.ttf".into(), bytes));
        let catalog = FontCatalog::from_db("en-US".into(), db);
        assert!(catalog.same_faces(&catalog));
        assert!(catalog.faces.get().is_none());

        let fresh = FontCatalog::from_db("en-US".into(), (*catalog.db).clone());
        assert!(catalog.same_faces(&fresh));
        assert!(catalog.contains_face(fresh.db.faces().next().unwrap()));
        assert_eq!(catalog.faces.get().unwrap().len(), 1);
    }

    #[test]
    fn an_empty_system_shapes_text_in_the_last_resort_face() {
        let system = FontCatalog::from_db("en-US".into(), Database::new());
        assert!(system.last_resort);
        let families: Vec<String> = system.db.faces().map(|f| f.families[0].0.clone()).collect();
        assert_eq!(families, [LAST_RESORT_FAMILY]);
        let mut fs = FontSystem::new_with_locale_and_db(
            system.locale,
            std::sync::Arc::unwrap_or_clone(system.db),
        );
        for family in [Family::SansSerif, Family::Serif, Family::Monospace] {
            let mut buffer = Buffer::new(&mut fs, Metrics::new(14.0, 21.0));
            buffer.set_text(
                "Hi, café 字",
                &Attrs::new().family(family),
                Shaping::Advanced,
                None,
            );
            buffer.shape_until_scroll(&mut fs, false);
            let run = buffer.layout_runs().next().expect("one line");
            for g in run.glyphs {
                assert!(g.x.is_finite() && g.w.is_finite(), "{family:?}: {g:?}");
            }
            // The face's ASCII advance is half an em: `H` is 7 px at 14.
            assert_eq!(run.glyphs[0].w, 7.0, "{family:?}");
        }
    }

    #[test]
    fn a_system_with_a_face_does_not_need_it() {
        let mut db = Database::new();
        db.load_font_data(crate::stock_face::build(&crate::stock_face::Face {
            family: "Installed",
            ..crate::stock_face::Face::LIGA
        }));
        let system = FontCatalog::from_db("en-US".into(), db);
        assert!(!system.last_resort);
        assert!(
            system
                .db
                .faces()
                .all(|f| f.families[0].0 != LAST_RESORT_FAMILY)
        );
    }
}

#[cfg(test)]
mod label_edits {
    use super::*;

    fn fonts() -> FontSystem {
        let mut db = cosmic_text::fontdb::Database::new();
        db.load_font_data(crate::stock_face::build(&crate::stock_face::Face::LIGA));
        font_system_with("en-US".into(), db)
    }

    fn shape(fs: &mut FontSystem, text: &str) -> Buffer {
        let mut b = Buffer::new_empty(Metrics::new(14., 18.));
        b.set_text(text, &Attrs::new(), Shaping::Advanced, None);
        b.shape_until_scroll(fs, false);
        b
    }

    #[test]
    fn fresh_short_words_store_only_their_glyphs_on_cache_miss_and_hit() {
        let mut fs = fonts();
        for _ in 0..2 {
            let label = shape(&mut fs, "A B");
            let spans = &label.lines[0].shape_opt().unwrap().spans;
            assert_eq!(spans.capacity(), 1);
            let words = &spans[0].words;
            assert_eq!(words.len(), 3);
            for word in words {
                assert_eq!(word.glyphs.len(), 1);
                assert_eq!(word.glyphs.capacity(), 1);
            }
        }
    }

    #[test]
    fn changing_a_word_matches_full_shaping_even_when_a_ligature_changes() {
        let mut fs = fonts();
        let mut edited = shape(&mut fs, "file  090 jobs");
        for text in [
            "fall  090 jobs",
            "fine  090 jobs",
            "fine  100 jobs",
            "fine  100 done",
        ] {
            assert!(edited.lines[0].try_update_label(&mut fs, text, &Attrs::new()));
            assert!(edited.lines[0].layout_opt().is_none());
            let mut full = shape(&mut fs, text);
            for width in [None, Some(51.), Some(11.)] {
                let layout = |b: &mut Buffer, fs: &mut FontSystem| {
                    b.set_size(width, None);
                    b.shape_until_scroll(fs, false);
                    format!("{:?}", b.lines[0].layout_opt().unwrap())
                };
                assert_eq!(layout(&mut edited, &mut fs), layout(&mut full, &mut fs));
            }
        }
    }

    #[test]
    fn invalid_label_edits_leave_the_original_shape_intact() {
        let mut fs = fonts();
        for (old, new) in [
            ("A  2", "B  3"),
            ("A  2", "A  B"),
            ("A  2", "A  23"),
            ("A  2", "A -2"),
            ("A\t2", "A\t3"),
            ("é 2", "é 3"),
            ("אב 2", "אב 3"),
        ] {
            let mut b = shape(&mut fs, old);
            let line = &mut b.lines[0];
            assert!(!line.try_update_label(&mut fs, new, &Attrs::new()));
            assert_eq!(line.text(), old);
            assert!(line.layout_opt().is_some());
        }
        let mut b = shape(&mut fs, "A  2");
        let bold = Attrs::new().weight(cosmic_text::Weight::BOLD);
        assert!(!b.lines[0].try_update_label(&mut fs, "A  3", &bold));
    }
}
