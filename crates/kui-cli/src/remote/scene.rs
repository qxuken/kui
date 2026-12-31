//! Wire records have explicit fields. Never reinterpret incoming bytes as Rust enums.
use super::atlas::{Cache, Upload};
use super::{MAX_FRAME, Viewport, invalid, packet};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use kui_core::display::{
    Clip, DisplayList, FragmentDraw, FragmentImage, Quad, QuadKind, TextureDraw, TexturePixels,
};
use kui_core::geom::Transform;
use kui_core::{Color, Core, FragmentId, ImageId, Rect, Size, atlas::GlyphAtlas};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::Arc;

const MAX_RAW: usize = 80 << 20;
const MAX_QUADS: usize = 250_000;
type Four = [f32; 4];
fn rect(r: Rect) -> Four {
    [r.x, r.y, r.w, r.h]
}
fn unpack([x, y, w, h]: Four) -> Rect {
    Rect::new(x, y, w, h)
}
fn color(c: Color) -> Four {
    [c.r, c.g, c.b, c.a]
}
fn rgba([r, g, b, a]: Four) -> Color {
    Color { r, g, b, a }
}

#[derive(Serialize, Deserialize)]
struct Literal {
    rect: Four,
    color: Four,
    border: Four,
    radius: Four,
    width: f32,
    blur: f32,
    kind: u8,
    clip: u32,
    uv: [u32; 4],
}

impl From<&Quad> for Literal {
    fn from(q: &Quad) -> Self {
        Self {
            rect: rect(q.rect),
            color: color(q.color),
            border: color(q.border_color),
            radius: q.radius,
            width: q.border_w,
            blur: q.blur,
            kind: q.kind as u8,
            clip: q.clip,
            uv: q.uv,
        }
    }
}

#[derive(Serialize, Deserialize)]
enum Run {
    Copy { count: u32, dx: f32, dy: f32 },
    New(Literal),
}

// Copy aligned runs, including pure translations. Both sides count over the
// reconstructed list, so inserting an element can only cost extra literals.
fn diff(old: &[Quad], now: &[Quad]) -> Vec<Run> {
    let mut runs = Vec::new();
    for (i, q) in now.iter().enumerate() {
        if let Some(p) = old.get(i) {
            let dx = q.rect.x - p.rect.x;
            let dy = q.rect.y - p.rect.y;
            if p.rect.x + dx == q.rect.x
                && p.rect.y + dy == q.rect.y
                && p.rect.w == q.rect.w
                && p.rect.h == q.rect.h
                && p.kind == q.kind
                && p.clip == q.clip
                && p.color == q.color
                && p.radius == q.radius
                && p.border_color == q.border_color
                && p.border_w == q.border_w
                && p.blur == q.blur
                && p.uv == q.uv
            {
                if let Some(Run::Copy {
                    count,
                    dx: x,
                    dy: y,
                }) = runs.last_mut()
                    && *x == dx
                    && *y == dy
                {
                    *count += 1;
                } else {
                    runs.push(Run::Copy { count: 1, dx, dy });
                }
                continue;
            }
        }
        runs.push(Run::New(q.into()));
    }
    runs
}

#[derive(Serialize, Deserialize)]
struct ClipData(Four, Four, [f32; 7], Four, Four);
#[derive(Serialize, Deserialize)]
struct Texture {
    id: u64,
    rev: u32,
    width: u32,
    height: u32,
    uv: [u32; 4],
    pixels: Option<Vec<u8>>,
}
#[derive(Serialize, Deserialize)]
enum Image {
    None,
    Atlas([u32; 4]),
    Texture(u32, [u32; 4]),
}
#[derive(Serialize, Deserialize)]
struct Fragment {
    id: u64,
    source: String,
    params: [f32; 16],
    image: Image,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Frame {
    pub id: u64,
    pub layout: u64,
    pub view: Viewport,
    pub stamp: u64,
    pub cursor: String,
    pub ime: Option<Four>,
    pub background: Four,
    time: f32,
    runs: Vec<Run>,
    clips: Vec<ClipData>,
    atlas: Option<Upload>,
    textures: Vec<Texture>,
    fragments: Vec<Fragment>,
}

// One encoder per reliable stream. Record only when there is send credit.
// Resource references come from the selected frame, even after skipped turns.
#[derive(Default)]
pub(super) struct Encoder {
    last: Vec<Quad>,
    atlas: Cache,
    textures: HashMap<u64, u32>,
}

// A conservative guard against clicking through a layout change while the
// old picture is still on screen. Only the server resolves actual handlers.
pub(super) fn layout(core: &Core) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    for hit in core.interaction.hits() {
        hit.key.hash(&mut h);
        rect(hit.rect).map(f32::to_bits).hash(&mut h);
        rect(hit.clip).map(f32::to_bits).hash(&mut h);
        // Node rectangles are in local space. A transform alone can put
        // a different target under a stationary pointer.
        if let Some(turn) = &hit.turn {
            let Transform {
                angle,
                scale,
                tx,
                ty,
                sx,
                sy,
                shear,
            } = turn.transform;
            [angle, scale, tx, ty, sx, sy, shear]
                .map(f32::to_bits)
                .hash(&mut h);
            rect(turn.inner).map(f32::to_bits).hash(&mut h);
        }
    }
    h.finish()
}

impl Encoder {
    pub fn record(
        &mut self,
        core: &Core,
        view: Viewport,
        id: u64,
        stamp: u64,
    ) -> io::Result<Frame> {
        let background = color(core.theme().bg);
        let cursor = core.cursor_shape().name().to_owned();
        let ime = core.ime_rect().map(rect);
        let (dl, a) = core.drawn();
        if dl.quads.len() > MAX_QUADS || !dl.sprite_draws.is_empty() {
            return Err(invalid(
                "remote demo supports up to 250k quads and no sprite batches",
            ));
        }
        let atlas = self.atlas.record(dl, a)?;
        let runs = diff(&self.last, &dl.quads);
        self.last.clone_from(&dl.quads);
        let clips = dl
            .clips
            .iter()
            .map(|c| {
                let t = c.transform;
                ClipData(
                    rect(c.rect),
                    c.radius,
                    [t.angle, t.scale, t.tx, t.ty, t.sx, t.sy, t.shear],
                    rect(c.inner),
                    c.inner_radius,
                )
            })
            .collect();
        let mut live = HashMap::new();
        let textures = dl
            .textures
            .iter()
            .zip(&dl.texture_pixels)
            .map(|(t, p)| {
                let id = t.id.to_ffi();
                let first = live.insert(id, p.rev).is_none();
                let pixels = (first && self.textures.get(&id) != Some(&p.rev))
                    .then(|| p.rgba.as_ref().clone());
                Texture {
                    id,
                    rev: p.rev,
                    width: p.width,
                    height: p.height,
                    uv: t.uv,
                    pixels,
                }
            })
            .collect();
        self.textures = live;
        let fragments = dl
            .fragments
            .iter()
            .zip(&dl.fragment_sources)
            .map(|(f, s)| Fragment {
                id: f.id.to_ffi(),
                params: f.params,
                source: s.to_string(),
                image: match f.image {
                    FragmentImage::None => Image::None,
                    FragmentImage::Atlas(uv) => Image::Atlas(uv),
                    FragmentImage::Texture { index, uv } => Image::Texture(index, uv),
                },
            })
            .collect();
        Ok(Frame {
            id,
            layout: layout(core),
            view,
            stamp,
            cursor,
            ime,
            background,
            time: dl.time,
            runs,
            clips,
            atlas,
            textures,
            fragments,
        })
    }
}

impl Frame {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let raw = postcard::to_extend(self, Vec::new()).map_err(invalid)?;
        if raw.len() > MAX_RAW {
            return Err(invalid("drawing too large"));
        }
        let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
        z.write_all(&raw)?;
        packet(&z.finish()?, MAX_FRAME)
    }

    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        let mut raw = Vec::new();
        ZlibDecoder::new(bytes)
            .take((MAX_RAW + 1) as u64)
            .read_to_end(&mut raw)?;
        if raw.len() > MAX_RAW {
            return Err(invalid("inflated drawing too large"));
        }
        postcard::from_bytes(&raw).map_err(invalid)
    }
}

#[derive(Default)]
pub(super) struct Scene {
    pub list: DisplayList,
    pub layout: u64,
    pub atlas: GlyphAtlas,
    pub id: u64,
    textures: HashMap<u64, TexturePixels>,
}

impl Scene {
    pub fn apply(&mut self, frame: Frame) -> io::Result<()> {
        if frame.id != self.id + 1 || (self.id == 0 && frame.atlas.is_none()) {
            return Err(invalid("missing drawing base"));
        }
        let mut list = DisplayList {
            viewport: Size::new(frame.view.width as f32, frame.view.height as f32),
            scale: frame.view.scale,
            time: frame.time,
            ..Default::default()
        };
        for ClipData(r, radius, [angle, scale, tx, ty, sx, sy, shear], inner, inner_radius) in
            frame.clips
        {
            list.clips.push(Clip {
                rect: unpack(r),
                radius,
                transform: Transform {
                    angle,
                    scale,
                    tx,
                    ty,
                    sx,
                    sy,
                    shear,
                },
                inner: unpack(inner),
                inner_radius,
            });
        }
        let mut live = HashMap::new();
        for t in frame.textures {
            if let Some(data) = t.pixels {
                if !(1..=8192).contains(&t.width)
                    || !(1..=8192).contains(&t.height)
                    || data.len() != (t.width * t.height * 4) as usize
                {
                    return Err(invalid("invalid texture"));
                }
                self.textures.insert(
                    t.id,
                    TexturePixels {
                        width: t.width,
                        height: t.height,
                        rev: t.rev,
                        rgba: Arc::new(data),
                    },
                );
            }
            let pixels = self
                .textures
                .get(&t.id)
                .filter(|p| p.rev == t.rev)
                .ok_or_else(|| invalid("missing texture revision"))?;
            live.insert(t.id, pixels.clone());
            list.textures.push(TextureDraw {
                id: ImageId::from_ffi(t.id),
                uv: t.uv,
            });
            list.texture_pixels.push(pixels.clone());
        }
        for f in frame.fragments {
            let image = match f.image {
                Image::None => FragmentImage::None,
                Image::Atlas(uv) => FragmentImage::Atlas(uv),
                Image::Texture(index, uv) if (index as usize) < list.textures.len() => {
                    FragmentImage::Texture { index, uv }
                }
                _ => return Err(invalid("missing fragment image")),
            };
            list.fragments.push(FragmentDraw {
                id: FragmentId::from_ffi(f.id),
                params: f.params,
                image,
            });
            list.fragment_sources.push(Arc::from(f.source));
        }
        for run in frame.runs {
            let start = list.quads.len();
            match run {
                Run::New(q) => list.quads.push(Quad {
                    rect: unpack(q.rect),
                    color: rgba(q.color),
                    border_color: rgba(q.border),
                    radius: q.radius,
                    border_w: q.width,
                    blur: q.blur,
                    kind: *QuadKind::ALL
                        .get(q.kind as usize)
                        .ok_or_else(|| invalid("unknown quad"))?,
                    clip: q.clip,
                    uv: q.uv,
                }),
                Run::Copy { count, dx, dy } => {
                    let slice = self
                        .list
                        .quads
                        .get(start..start + count as usize)
                        .ok_or_else(|| invalid("invalid quad run"))?;
                    list.quads.extend(slice.iter().copied().map(|mut q| {
                        q.rect.x += dx;
                        q.rect.y += dy;
                        q
                    }));
                }
            }
            if list.quads.len() > MAX_QUADS {
                return Err(invalid("too many quads"));
            }
        }
        for q in &list.quads {
            if q.clip as usize >= list.clips.len()
                || match q.kind {
                    QuadKind::Fragment => q.uv[0] as usize >= list.fragments.len(),
                    QuadKind::Texture => q.uv[0] as usize >= list.textures.len(),
                    QuadKind::Sprites => true,
                    QuadKind::GroupBegin | QuadKind::GroupEnd => {
                        q.uv[0] as usize >= list.quads.len()
                    }
                    _ => false,
                }
            {
                return Err(invalid("invalid quad reference"));
            }
        }
        if let Some(a) = frame.atlas {
            a.apply(&mut self.atlas, self.id == 0)?;
        }
        self.textures = live;
        self.list = list;
        self.id = frame.id;
        self.layout = frame.layout;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kui_core::{NodeSpec, TextStyle};
    const VIEW: Viewport = Viewport {
        serial: 0,
        width: 320,
        height: 200,
        scale: 1.0,
    };
    #[test]
    fn moving_cards_without_reflow_invalidates_the_press_guard() {
        let mut core = Core::new();
        let mut cards = |dx: f32| {
            let mut ui = core.frame(Size::new(320., 200.), 1.);
            ui.configure_root(NodeSpec::row().fill());
            for (name, offset) in [("first", dx), ("second", -dx)] {
                ui.leaf_keyed(
                    name,
                    NodeSpec::row().size(40., 20.).dx(offset).on_click(name),
                );
            }
            ui.finish();
            layout(&core)
        };
        let initial = cards(0.);
        assert_ne!(initial, cards(40.));
        assert_eq!(initial, cards(0.));
    }

    #[test]
    fn round_trip_skips_unpublished_frames_and_resets_the_atlas() {
        let mut core = Core::new();
        let font = core
            .add_font_data(include_bytes!("../../assets/fonts/NotoSansMono-Regular.ttf").to_vec())
            .unwrap();
        let mut encoder = Encoder::default();
        let mut scene = Scene::default();
        for (i, text) in ["abc", "discarded", "cba123", "123abc", "123abc"]
            .into_iter()
            .enumerate()
        {
            if i == 3 {
                core.output().1.clear();
            }
            let mut ui = core.frame(Size::new(320., 200.), 1.);
            ui.text(text, TextStyle::new(16.).font(font));
            ui.finish();
            if i == 1 {
                continue;
            }
            let view = Viewport {
                serial: i as u64,
                ..VIEW
            };
            let frame = encoder.record(&core, view, scene.id + 1, 0).unwrap();
            if i == 4 {
                assert!(frame.atlas.is_none());
                assert!(matches!(frame.runs.as_slice(), [Run::Copy { .. }]));
            }
            let bytes = frame.encode().unwrap();
            let decoded = Frame::decode(&bytes[4..]).unwrap();
            assert_eq!(decoded.view, view);
            if i > 0 {
                assert_ne!(
                    decoded.view, VIEW,
                    "a previous viewport with the same size is stale"
                );
            }
            scene.apply(decoded).unwrap();
            let (dl, a) = core.drawn();
            assert!(!dl.quads.is_empty());
            assert_eq!(dl.quads.len(), scene.list.quads.len());
            for (q, r) in dl.quads.iter().zip(&scene.list.quads) {
                assert_eq!(q.uv, r.uv);
                assert_eq!(q.rect, r.rect);
                assert_eq!(q.kind, r.kind);
                assert_eq!(q.color, r.color);
                let [x, y, w, h] = q.uv;
                if q.kind == QuadKind::GlyphMask {
                    for line in y..y + h {
                        let from = ((line * a.size + x) * 4) as usize;
                        let range = from..from + (w * 4) as usize;
                        assert_eq!(a.pixels[range.clone()], scene.atlas.pixels[range]);
                    }
                }
            }
        }
        let gap = encoder.record(&core, VIEW, scene.id + 2, 0).unwrap();
        assert!(scene.apply(gap).is_err());
        assert!(Frame::decode(b"truncated").is_err());
    }

    #[test]
    fn texture_revision_travels_once_and_again_after_reattach() {
        let mut core = Core::new();
        let image = core.resources.add_image(2, 2, vec![255; 16]);
        let mut encoder = Encoder::default();
        let mut scene = Scene::default();
        for (i, shade) in [42, 42, 77, 77].into_iter().enumerate() {
            if i == 0 || i == 2 {
                assert!(core.update_image(image, 2, 2, vec![shade; 16]));
            }
            if i == 3 {
                encoder = Encoder::default();
                scene = Scene::default();
            }
            let mut ui = core.frame(Size::new(320., 200.), 1.);
            ui.image(image, NodeSpec::row().size(10., 10.));
            ui.finish();
            let view = Viewport {
                serial: i as u64,
                ..VIEW
            };
            let frame = encoder.record(&core, view, scene.id + 1, 0).unwrap();
            assert_eq!(frame.textures[0].pixels.is_some(), i != 1);
            scene.apply(frame).unwrap();
            assert_eq!(scene.list.texture_pixels[0].rgba.as_slice(), &[shade; 16]);
        }
    }
}
