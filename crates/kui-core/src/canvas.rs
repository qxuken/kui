//! A canvas is a single layout and input node. Its layers are immutable
//! drawings in local logical pixels. Recording runs during view construction
//! (or earlier), never during layout, paint or replay.
//!
//! ```
//! use kui_core::{Color, Core, Drawing, NodeSpec, Rect, Size};
//! let scene = Drawing::record(|p| {
//!     p.rect(Rect::new(4., 5., 16., 16.), Color::WHITE)
//! }).unwrap();
//! let mut core = Core::new();
//! let mut ui = core.frame(Size::new(100., 100.), 1.);
//! ui.canvas(&[scene], NodeSpec::row().fill());
//! ui.finish();
//! assert_eq!(core.output().0.quads.len(), 1);
//! ```

use crate::{Color, ImageId, Rect, Size, Vec2};
use std::sync::Arc;

/// Cheap to clone. Images are resolved at paint time, so replacing a
/// sheet's pixels does not require recording a new drawing.
#[derive(Clone, Debug, Default)]
pub struct Drawing {
    pub(crate) commands: Arc<Vec<Command>>,
    batch_bytes: usize,
    pub(crate) has_area: bool,
}

/// A reusable crop in sheet texels, with its output size in logical pixels.
#[derive(Clone, Copy, Debug)]
pub struct SpriteFrame {
    pub src: [u32; 4],
    pub size: Size,
}

/// One placement in a sprite batch. Rust frame indices start at zero.
#[derive(Clone, Copy, Debug)]
pub struct SpriteInstance {
    pub frame: u32,
    pub position: Vec2,
}

impl SpriteInstance {
    pub(crate) fn destination(self, frame: SpriteFrame) -> Rect {
        Rect::new(self.position.x, self.position.y, frame.size.w, frame.size.h)
    }
}

#[derive(Debug)]
pub struct SpriteBuffer {
    pub(crate) frames: Box<[SpriteFrame]>,
    pub(crate) instances: Box<[SpriteInstance]>,
    digest: std::sync::OnceLock<u64>,
}

pub(crate) type Layers = Arc<[Drawing]>;

#[derive(Debug)]
pub(crate) enum Command {
    Rect(Rect, Color, f32),
    #[cfg(feature = "devtools")]
    Columns {
        count: usize,
        inset: f32,
        rects: Box<[ColumnRect]>,
    },
    Segment(Vec2, Vec2, f32, Color),
    Area(Box<[Vec2]>, f32, Color),
    Sprite(ImageId, [u32; 4], Rect),
    Sprites(ImageId, Arc<SpriteBuffer>),
    Buffer(ImageId, Box<BufferDraw>),
}

/// A rectangle in an equal-width column. Its horizontal bounds follow
/// the current layout, including the first frame after resizing.
#[cfg(feature = "devtools")]
#[derive(Debug)]
pub(crate) struct ColumnRect {
    pub slot: usize,
    pub y: f32,
    pub height: f32,
    pub color: Color,
}

/// A write-only list of primitives in paint order. Invalid input rejects
/// the entire drawing. Only the first error is reported.
#[derive(Default)]
pub struct Recorder {
    commands: Vec<Command>,
    error: Option<DrawError>,
    operations: usize,
    frame_count: usize,
    has_area: bool,
    batch_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawError {
    /// One-based operation number.
    pub operation: usize,
    pub reason: &'static str,
}

impl std::fmt::Display for DrawError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "drawing operation {}: {}", self.operation, self.reason)
    }
}
impl std::error::Error for DrawError {}

impl Drawing {
    /// Bytes reserved by the shared command buffer. Bindings with a
    /// garbage collector can account for this once at creation time.
    pub fn allocated_bytes(&self) -> usize {
        self.commands.capacity() * std::mem::size_of::<Command>() + self.batch_bytes
    }

    pub fn record(draw: impl FnOnce(&mut Recorder)) -> Result<Self, DrawError> {
        let mut recorder = Recorder::default();
        draw(&mut recorder);
        recorder.finish()
    }
}

fn valid_rect(rect: Rect) -> bool {
    rect.w >= 0. && rect.h >= 0. && [rect.x, rect.y, rect.w, rect.h].into_iter().all(valid)
}

// Leave ample room for bounds, scale and the shader's distance calculations.
fn valid(n: f32) -> bool {
    n.abs() <= 1.0e12
}

fn valid_crop([x, y, w, h]: [u32; 4]) -> bool {
    w > 0 && h > 0 && x.checked_add(w).is_some() && y.checked_add(h).is_some()
}

// Keep the endpoints of spans with width. A vertical step can have two
// different heights, but an excursion and return at one x encloses no
// fill. Leaving it in would antialias an edge inside the filled region.
fn area_outline(points: Box<[Vec2]>) -> Box<[Vec2]> {
    let mut points = points.into_vec();
    let mut written = 0;
    for i in 1..points.len() {
        let (a, b) = (points[i - 1], points[i]);
        if a.x == b.x {
            continue;
        }
        if written == 0 || points[written - 1] != a {
            points[written] = a;
            written += 1;
        }
        // A flat section only needs its endpoints. Redundant samples
        // here can force a strip boundary right next to a vertical edge.
        if written >= 2 && points[written - 2].y == a.y && a.y == b.y {
            written -= 1;
        }
        points[written] = b;
        written += 1;
    }
    points.truncate(written);
    points.into_boxed_slice()
}

impl Recorder {
    /// Applies to primitives (including each sprite) and, separately,
    /// to the total number of frame definitions in one drawing.
    pub const LIMIT: usize = 1_000_000;

    fn push(&mut self, op: Command, valid: bool, reason: &'static str) {
        if self.error.is_some() {
            return;
        }
        let full = self.operations >= Self::LIMIT;
        if !valid || full {
            self.error = Some(DrawError {
                operation: self.operations + 1,
                reason: if full { "too many operations" } else { reason },
            });
        } else {
            self.commands.push(op);
            self.operations += 1;
        }
    }

    pub fn rect(&mut self, rect: Rect, color: Color) {
        self.rounded_rect(rect, color, 0.);
    }

    /// Record left to right so paint can walk the columns once.
    #[cfg(feature = "devtools")]
    pub(crate) fn columns(&mut self, count: usize, inset: f32, rects: Vec<ColumnRect>) {
        if rects.is_empty() || self.error.is_some() {
            return;
        }
        let n = rects.len();
        let valid = count <= Self::LIMIT
            && n <= Self::LIMIT - self.operations
            && rects.is_sorted_by_key(|r| r.slot)
            && rects
                .iter()
                .all(|r| r.slot < count && valid_rect(Rect::new(inset, r.y, 0., r.height)));
        self.push(
            Command::Columns {
                count,
                inset,
                rects: rects.into_boxed_slice(),
            },
            valid,
            "invalid column batch",
        );
        if valid {
            self.operations += n - 1;
            self.batch_bytes += n * std::mem::size_of::<ColumnRect>();
        }
    }

    pub fn rounded_rect(&mut self, rect: Rect, color: Color, radius: f32) {
        self.push(
            Command::Rect(rect, color, radius),
            valid_rect(rect) && valid(radius) && radius >= 0.,
            "invalid rectangle or radius",
        );
    }

    pub fn segment(&mut self, from: Vec2, to: Vec2, width: f32, color: Color) {
        self.push(
            Command::Segment(from, to, width, color),
            [from.x, from.y, to.x, to.y, width].into_iter().all(valid) && width >= 0.,
            "invalid segment or width",
        );
    }

    /// Fill the strip between a polyline and a horizontal baseline. Supply
    /// points in nondecreasing x order and record a separate area for each
    /// run separated by missing values. The points count toward the limit.
    pub fn area(&mut self, points: impl Into<Box<[Vec2]>>, baseline: f32, color: Color) {
        let points = points.into();
        let n = points.len();
        if self.error.is_some() {
            return;
        }
        let mut repeated_x = false;
        let valid = n <= Self::LIMIT - self.operations
            && valid(baseline)
            && points.iter().all(|p| valid(p.x) && valid(p.y))
            && points.windows(2).all(|pair| {
                repeated_x |= pair[0].x == pair[1].x;
                pair[0].x <= pair[1].x
            });
        let points = if valid && repeated_x {
            area_outline(points)
        } else {
            points
        };
        // A short run has no fill, but each validated point still counts.
        if points.len() < 2 && valid {
            self.operations += n;
            return;
        }
        let bytes = std::mem::size_of_val(&*points);
        self.push(
            Command::Area(points, baseline, color),
            valid,
            "invalid area or too many points",
        );
        if valid {
            self.has_area = true;
            self.operations += n - 1;
            self.batch_bytes += bytes;
        }
    }

    /// A nearest-sampled crop [x, y, width, height] in sheet texels.
    /// Crops outside the current image are skipped, including after a resize.
    pub fn sprite(&mut self, sheet: ImageId, src: [u32; 4], dest: Rect) {
        self.push(
            Command::Sprite(sheet, src, dest),
            valid_rect(dest) && valid_crop(src),
            "invalid sprite crop or destination",
        );
    }

    /// Record many sprites from one sheet in the order supplied. Each
    /// instance stores only a frame index and a position. Passing owned
    /// vectors transfers their storage to the drawing.
    pub fn sprites(
        &mut self,
        sheet: ImageId,
        frames: impl Into<Box<[SpriteFrame]>>,
        instances: impl Into<Box<[SpriteInstance]>>,
    ) {
        self.record_sprites(sheet, SpriteBuffer::new(frames, instances))
    }

    /// Record dense, zero-based frame and placement rows from a foreign slice.
    pub fn sprites_flat(&mut self, sheet: ImageId, frames: &[f32], instances: &[f32]) {
        self.record_sprites(sheet, SpriteBuffer::from_flat(frames, instances))
    }

    fn record_sprites(&mut self, sheet: ImageId, sprites: Result<SpriteBuffer, DrawError>) {
        match sprites {
            Ok(buffer) if self.reserve(&buffer) => {
                self.batch_bytes += buffer.allocated_bytes();
                self.commands
                    .push(Command::Sprites(sheet, Arc::new(buffer)));
            }
            Err(mut error) if self.error.is_none() => {
                error.operation += self.operations;
                self.error = Some(error);
            }
            _ => {}
        }
    }

    fn reserve(&mut self, buffer: &SpriteBuffer) -> bool {
        if self.error.is_some() {
            return false;
        }
        if buffer.instances.len() > Self::LIMIT - self.operations {
            self.error = Some(DrawError {
                operation: Self::LIMIT + 1,
                reason: "too many operations",
            });
            return false;
        }
        if buffer.frames.len() > Self::LIMIT - self.frame_count {
            self.error = Some(DrawError {
                operation: self.operations + 1,
                reason: "too many sprite frames",
            });
            return false;
        }
        self.operations += buffer.instances.len();
        self.frame_count += buffer.frames.len();
        // Empty submissions still supplied and validated their frame table.
        !buffer.instances.is_empty()
    }

    /// Place a persistent GPU buffer. Only per-draw parameters and canvas
    /// state change on subsequent frames. Use a new Arc to replace geometry.
    pub fn buffer(
        &mut self,
        sheet: ImageId,
        buffer: Arc<SpriteBuffer>,
        shader: crate::VertexShader,
        params: crate::vertex::SpriteParams,
    ) {
        // Validate the draw even when the buffer has no placements.
        if !params.into_iter().all(f32::is_finite) {
            self.error.get_or_insert(DrawError {
                operation: self.operations + 1,
                reason: "non-finite sprite parameter",
            });
            return;
        }
        if !self.reserve(&buffer) {
            return;
        }
        self.batch_bytes += std::mem::size_of::<BufferDraw>();
        self.commands.push(Command::Buffer(
            sheet,
            Box::new(BufferDraw {
                buffer,
                shader,
                params,
            }),
        ));
    }

    pub fn finish(self) -> Result<Drawing, DrawError> {
        if let Some(err) = self.error {
            return Err(err);
        }
        Ok(Drawing {
            commands: Arc::new(self.commands),
            batch_bytes: self.batch_bytes,
            has_area: self.has_area,
        })
    }
}

#[derive(Clone, Debug)]
pub struct BufferDraw {
    pub buffer: Arc<SpriteBuffer>,
    pub shader: crate::VertexShader,
    pub params: crate::vertex::SpriteParams,
}

impl SpriteBuffer {
    pub fn new(
        frames: impl Into<Box<[SpriteFrame]>>,
        instances: impl Into<Box<[SpriteInstance]>>,
    ) -> Result<Self, DrawError> {
        let frames = frames.into();
        let instances = instances.into();
        if instances.len() > Recorder::LIMIT {
            return Err(DrawError {
                operation: Recorder::LIMIT + 1,
                reason: "too many operations",
            });
        }
        if frames.len() > Recorder::LIMIT {
            return Err(DrawError {
                operation: 1,
                reason: "too many sprite frames",
            });
        }
        for f in &frames {
            if !valid_crop(f.src) || !valid_rect(Rect::new(0., 0., f.size.w, f.size.h)) {
                return Err(DrawError {
                    operation: 1,
                    reason: "invalid sprite frame",
                });
            }
        }
        for (i, item) in instances.iter().enumerate() {
            if item.frame as usize >= frames.len()
                || !valid(item.position.x)
                || !valid(item.position.y)
            {
                return Err(DrawError {
                    operation: i + 1,
                    reason: "invalid sprite frame index or position",
                });
            }
        }
        Ok(Self {
            frames,
            instances,
            digest: Default::default(),
        })
    }

    /// Only a tracing host pays for reading the immutable geometry, once.
    pub(crate) fn digest(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        *self.digest.get_or_init(|| {
            let mut h = rustc_hash::FxHasher::default();
            h.write_usize(self.frames.len());
            for frame in &self.frames {
                frame.src.hash(&mut h);
                h.write_u32(frame.size.w.to_bits());
                h.write_u32(frame.size.h.to_bits());
            }
            h.write_usize(self.instances.len());
            for item in &self.instances {
                h.write_u32(item.frame);
                h.write_u32(item.position.x.to_bits());
                h.write_u32(item.position.y.to_bits());
            }
            h.finish()
        })
    }

    /// Six floats per frame (crop x, y, width, height and destination
    /// width, height), three per instance (zero-based frame, x, y).
    pub fn from_flat(frames: &[f32], instances: &[f32]) -> Result<Self, DrawError> {
        let (frames, a) = frames.as_chunks::<6>();
        let (instances, b) = instances.as_chunks::<3>();
        if !a.is_empty()
            || !b.is_empty()
            || frames.len() > Recorder::LIMIT
            || instances.len() > Recorder::LIMIT
        {
            return Err(DrawError {
                operation: 1,
                reason: "expected up to one million frame and instance rows of 6 and 3 floats",
            });
        }
        fn uint(v: f32, operation: usize) -> Result<u32, DrawError> {
            if (0. ..u32::MAX as f32).contains(&v) && v.fract() == 0. {
                Ok(v as u32)
            } else {
                Err(DrawError {
                    operation,
                    reason: "expected a nonnegative integer crop or frame index",
                })
            }
        }
        let mut defs = Vec::with_capacity(frames.len());
        for &[x, y, w, h, dw, dh] in frames {
            defs.push(SpriteFrame {
                src: [uint(x, 1)?, uint(y, 1)?, uint(w, 1)?, uint(h, 1)?],
                size: Size::new(dw, dh),
            });
        }
        let mut items = Vec::with_capacity(instances.len());
        for (i, &[frame, x, y]) in instances.iter().enumerate() {
            items.push(SpriteInstance {
                frame: uint(frame, i + 1)?,
                position: Vec2::new(x, y),
            });
        }
        Self::new(defs, items)
    }

    pub fn frames(&self) -> &[SpriteFrame] {
        &self.frames
    }
    pub fn instances(&self) -> &[SpriteInstance] {
        &self.instances
    }
    pub fn allocated_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + std::mem::size_of_val(&*self.frames)
            + std::mem::size_of_val(&*self.instances)
    }
}

impl SpriteBuffer {
    const FRAME_BYTES: usize = 24;
    const INSTANCE_BYTES: usize = 12;

    /// Maximum packet size for hosts that limit reads before decoding.
    pub const MAX_ENCODED_BYTES: usize =
        4 + (Self::FRAME_BYTES + Self::INSTANCE_BYTES) * Recorder::LIMIT;

    /// Portable drawing packets and the WebGPU bridge transfer the source
    /// data once. Little-endian words, independent of Rust and GPU layouts.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(
            4 + Self::FRAME_BYTES * self.frames.len() + Self::INSTANCE_BYTES * self.instances.len(),
        );
        bytes.extend((self.frames.len() as u32).to_le_bytes());
        for f in &self.frames {
            for v in f.src {
                bytes.extend(v.to_le_bytes());
            }
            bytes.extend(f.size.w.to_le_bytes());
            bytes.extend(f.size.h.to_le_bytes());
        }
        for i in &self.instances {
            bytes.extend(i.frame.to_le_bytes());
            bytes.extend(i.position.x.to_le_bytes());
            bytes.extend(i.position.y.to_le_bytes());
        }
        bytes
    }

    /// Validate sizes before allocation, then apply the normal geometry checks.
    pub fn decode(bytes: &[u8]) -> Result<Self, DrawError> {
        let error = DrawError {
            operation: 1,
            reason: "invalid sprite buffer length",
        };
        let (n, data) = bytes.split_first_chunk::<4>().ok_or(error)?;
        let n = u32::from_le_bytes(*n) as usize;
        if n > Recorder::LIMIT || data.len() < n * Self::FRAME_BYTES {
            return Err(error);
        }
        let (frames, items) = data.split_at(n * Self::FRAME_BYTES);
        if !items.len().is_multiple_of(Self::INSTANCE_BYTES)
            || items.len() / Self::INSTANCE_BYTES > Recorder::LIMIT
        {
            return Err(error);
        }
        let word = |b: &[u8], i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let float = |b: &[u8], i| f32::from_bits(word(b, i));
        Self::new(
            frames
                .as_chunks::<{ Self::FRAME_BYTES }>()
                .0
                .iter()
                .map(|b| SpriteFrame {
                    src: [word(b, 0), word(b, 4), word(b, 8), word(b, 12)],
                    size: Size::new(float(b, 16), float(b, 20)),
                })
                .collect::<Vec<_>>(),
            items
                .as_chunks::<{ Self::INSTANCE_BYTES }>()
                .0
                .iter()
                .map(|b| SpriteInstance {
                    frame: word(b, 0),
                    position: Vec2::new(float(b, 4), float(b, 8)),
                })
                .collect::<Vec<_>>(),
        )
    }
}
