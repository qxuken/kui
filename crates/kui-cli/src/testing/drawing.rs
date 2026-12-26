//! Portable render-only packets. Resource handles are reminted on import;
//! historical resources cannot alias the inspector's live renderer caches.
use super::artifact;
use kui_core::display::{
    Clip, DisplayList, FragmentDraw, FragmentImage, Quad, QuadKind, TextureDraw, TexturePixels,
};
use kui_core::geom::Transform;
use kui_core::{Color, Core, Rect, Size};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::path::Path;
use std::sync::Arc;

const MAX_PACKET_BYTES: usize = 64 * 1024 * 1024;
// Geometry lives outside the JSON packet. Count each distinct uncompressed
// sprite blob once, including its frame-count header, on save and replay.
const MAX_SPRITE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Q {
    rect: [f32; 4],
    color: [f32; 4],
    border: [f32; 4],
    radius: [f32; 4],
    border_w: f32,
    blur: f32,
    kind: usize,
    clip: u32,
    uv: [u32; 4],
}
#[derive(Serialize, Deserialize)]
struct C {
    rect: [f32; 4],
    radius: [f32; 4],
    transform: [f32; 7],
    inner: [f32; 4],
    inner_radius: [f32; 4],
}
#[derive(Serialize, Deserialize)]
struct F {
    id: u64,
    params: [f32; 16],
    image_kind: u8,
    image_index: u32,
    image_uv: [u32; 4],
    source: ShaderSource,
}
#[derive(Serialize, Deserialize)]
struct T {
    id: u64,
    uv: [u32; 4],
    width: u32,
    height: u32,
    pixels: String,
}
#[derive(Serialize, Deserialize)]
struct Sprite {
    data: String,
    shader: ShaderSource,
    params: [f32; 16],
    texture: Option<u32>,
    uv: [u32; 4],
}

// Early packets wrote the full source for every draw. Keep the
// string form for a shader's first use. Further draws point backwards
// into the same array, so decoding never needs recursion or a fixup pass.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum ShaderSource {
    Inline(String),
    Earlier(usize),
}

impl ShaderSource {
    // The display list owns each string throughout encoding. Key by
    // allocation so a shared program is only read once, even for a long run.
    fn record(seen: &mut HashMap<*const str, usize>, index: usize, source: &str) -> Self {
        match seen.entry(std::ptr::from_ref(source)) {
            Entry::Occupied(e) => Self::Earlier(*e.get()),
            Entry::Vacant(e) => {
                e.insert(index);
                Self::Inline(source.to_owned())
            }
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Packet {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sprites: Vec<Sprite>,
    version: u32,
    quads: Vec<Q>,
    clips: Vec<C>,
    fragments: Vec<F>,
    textures: Vec<T>,
    viewport: [f32; 2],
    scale: f32,
    time: f32,
    background: [f32; 4],
    atlas_size: u32,
    atlas: String,
}

struct PacketWriter {
    bytes: Vec<u8>,
    limit: usize,
}

impl std::io::Write for PacketWriter {
    fn write(&mut self, chunk: &[u8]) -> std::io::Result<usize> {
        if chunk.len() > self.limit - self.bytes.len() {
            return Err(std::io::Error::other(format!(
                "drawing packet exceeds {} bytes",
                self.limit
            )));
        }
        self.bytes.extend_from_slice(chunk);
        Ok(chunk.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Packet {
    fn encode(&self, limit: usize) -> Result<Vec<u8>, String> {
        let mut writer = PacketWriter {
            bytes: Vec::new(),
            limit,
        };
        serde_json::to_writer(&mut writer, self).map_err(|e| e.to_string())?;
        Ok(writer.bytes)
    }
}

thread_local! {static ATLASES:std::cell::RefCell<std::collections::HashMap<(std::path::PathBuf,u64,u64,u64),String>>=std::cell::RefCell::new(std::collections::HashMap::new());}
fn atlas_blob(root: &Path, atlas: &kui_core::atlas::GlyphAtlas) -> Result<String, String> {
    let key = (root.to_path_buf(), atlas.id(), atlas.epoch, atlas.rev);
    if let Some(name) = ATLASES
        .with(|c| c.borrow().get(&key).cloned())
        .filter(|n| root.join(n).is_file())
    {
        return Ok(name);
    }
    let name = artifact::blob(root, &atlas.pixels)?;
    ATLASES.with(|c| {
        let mut cache = c.borrow_mut();
        if cache.len() > 32 {
            cache.clear();
        }
        cache.insert(key, name.clone());
    });
    Ok(name)
}
fn rect(r: Rect) -> [f32; 4] {
    [r.x, r.y, r.w, r.h]
}
fn color(c: Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}
fn r(v: [f32; 4]) -> Rect {
    Rect::new(v[0], v[1], v[2], v[3])
}
fn c(v: [f32; 4]) -> Color {
    Color {
        r: v[0],
        g: v[1],
        b: v[2],
        a: v[3],
    }
}
// One cache per resource type per packet. Share the payload while keeping
// the crop, uniforms and position in paint order specific to each draw.
fn shared<K: Eq + std::hash::Hash, V: Clone>(
    cache: &mut HashMap<K, V>,
    key: K,
    create: impl FnOnce(&K) -> Result<V, String>,
) -> Result<V, String> {
    match cache.entry(key) {
        Entry::Occupied(e) => Ok(e.get().clone()),
        Entry::Vacant(e) => {
            let value = create(e.key())?;
            Ok(e.insert(value).clone())
        }
    }
}

pub fn save(root: &Path, core: &Core) -> Result<String, String> {
    save_with(root, core, MAX_SPRITE_BYTES, |bytes| {
        artifact::blob(root, bytes)
    })
}

fn save_with(
    root: &Path,
    core: &Core,
    mut sprite_bytes_left: usize,
    mut store: impl FnMut(&[u8]) -> Result<String, String>,
) -> Result<String, String> {
    let (dl, atlas) = core.drawn();
    let quads = dl
        .quads
        .iter()
        .map(|q| Q {
            rect: rect(q.rect),
            color: color(q.color),
            border: color(q.border_color),
            radius: q.radius,
            border_w: q.border_w,
            blur: q.blur,
            kind: q.kind as usize,
            clip: q.clip,
            uv: q.uv,
        })
        .collect();
    let clips = dl
        .clips
        .iter()
        .map(|v| C {
            rect: rect(v.rect),
            radius: v.radius,
            transform: [
                v.transform.angle,
                v.transform.scale,
                v.transform.tx,
                v.transform.ty,
                v.transform.sx,
                v.transform.sy,
                v.transform.shear,
            ],
            inner: rect(v.inner),
            inner_radius: v.inner_radius,
        })
        .collect();
    let mut sources = HashMap::new();
    let fragments: Vec<_> = dl
        .fragments
        .iter()
        .zip(&dl.fragment_sources)
        .enumerate()
        .map(|(index, (f, source))| {
            let (image_kind, image_index) = match f.image {
                FragmentImage::None => (0, 0),
                FragmentImage::Atlas(_) => (1, 0),
                FragmentImage::Texture { index, .. } => (2, index),
            };
            F {
                id: f.id.to_ffi(),
                params: f.params,
                image_kind,
                image_index,
                image_uv: f.image.uv(),
                source: ShaderSource::record(&mut sources, index, source),
            }
        })
        .collect();
    // The borrowed display list keeps both allocations alive for this save.
    // Use pointer identity so even the hash never scans a repeated payload.
    let mut pixels = HashMap::new();
    let textures = dl
        .textures
        .iter()
        .zip(&dl.texture_pixels)
        .map(|(t, p)| {
            Ok(T {
                id: t.id.to_ffi(),
                uv: t.uv,
                width: p.width,
                height: p.height,
                pixels: shared(&mut pixels, Arc::as_ptr(&p.rgba), |_| store(&p.rgba))?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut sprites = Vec::new();
    let mut geometry = HashMap::new();
    let mut stored_geometry = HashSet::new();
    let mut shaders = HashMap::new();
    for sprite in &dl.sprite_draws {
        let draw = &sprite.draw;
        let shader = ShaderSource::record(&mut shaders, sprites.len(), draw.shader.source());
        sprites.push(Sprite {
            data: shared(&mut geometry, Arc::as_ptr(&draw.buffer), |_| {
                let bytes = draw.buffer.encode();
                let name = store(&bytes)?;
                // Separate allocations with identical contents share a
                // blob, just as they share one decoded buffer on replay.
                if stored_geometry.insert(name.clone()) {
                    sprite_bytes_left = sprite_bytes_left
                        .checked_sub(bytes.len())
                        .ok_or("drawing exceeds the sprite geometry budget")?;
                }
                Ok(name)
            })?,
            shader,
            params: draw.params,
            texture: match sprite.image {
                FragmentImage::Texture { index, .. } => Some(index),
                _ => None,
            },
            uv: sprite.image.uv(),
        });
    }
    // Keep writing version 1 when every shader is inline.
    let references = fragments.len() > sources.len() || sprites.len() > shaders.len();
    let packet = Packet {
        sprites,
        version: if references { 2 } else { 1 },
        quads,
        clips,
        fragments,
        textures,
        viewport: [dl.viewport.w, dl.viewport.h],
        scale: dl.scale,
        time: dl.time,
        background: color(core.theme().bg),
        atlas_size: atlas.size,
        atlas: atlas_blob(root, atlas)?,
    };
    store(&packet.encode(MAX_PACKET_BYTES)?)
}
pub fn render(root: &Path, name: &str) -> Result<kui_native::Capture, String> {
    let (dl, atlas, background) = load(root, name)?;
    kui_native::capture_drawing(&dl, &atlas, background)
}

fn load(
    root: &Path,
    name: &str,
) -> Result<(DisplayList, kui_core::atlas::GlyphAtlas, Color), String> {
    load_with_geometry_limit(root, name, MAX_SPRITE_BYTES)
}

fn load_with_geometry_limit(
    root: &Path,
    name: &str,
    mut sprite_bytes_left: usize,
) -> Result<(DisplayList, kui_core::atlas::GlyphAtlas, Color), String> {
    let bytes = artifact::read_blob(root, name, MAX_PACKET_BYTES)?;
    let p: Packet = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if !matches!(p.version, 1 | 2) {
        return Err("unsupported drawing packet version".into());
    }
    if p.atlas_size == 0
        || p.atlas_size > 16384
        || p.viewport
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0 || *v > 16384.0)
        || !p.scale.is_finite()
        || p.scale <= 0.0
    {
        return Err("invalid drawing dimensions".into());
    }
    let mut dl = DisplayList {
        viewport: Size::new(p.viewport[0], p.viewport[1]),
        scale: p.scale,
        time: p.time,
        ..Default::default()
    };
    for q in p.quads {
        let kind = *QuadKind::ALL.get(q.kind).ok_or("invalid quad kind")?;
        if q.clip as usize >= p.clips.len() {
            return Err("invalid clip reference".into());
        }
        dl.quads.push(Quad {
            rect: r(q.rect),
            color: c(q.color),
            border_color: c(q.border),
            radius: q.radius,
            border_w: q.border_w,
            blur: q.blur,
            kind,
            clip: q.clip,
            uv: q.uv,
        });
    }
    dl.clips = p
        .clips
        .into_iter()
        .map(|v| {
            let t = v.transform;
            Clip {
                rect: r(v.rect),
                radius: v.radius,
                transform: Transform {
                    angle: t[0],
                    scale: t[1],
                    tx: t[2],
                    ty: t[3],
                    sx: t[4],
                    sy: t[5],
                    shear: t[6],
                },
                inner: r(v.inner),
                inner_radius: v.inner_radius,
            }
        })
        .collect();
    static NEXT: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0x8000_0000_0000_0001);
    let mut ids = HashMap::new();
    let mut pixels = HashMap::new();
    for t in p.textures {
        if t.width == 0 || t.height == 0 || t.width > 16384 || t.height > 16384 {
            return Err("invalid texture size".into());
        }
        let id = *ids.entry(t.id).or_insert_with(|| {
            kui_core::ImageId::from_ffi(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        });
        let size = t.width as usize * t.height as usize * 4;
        let rgba = shared(&mut pixels, t.pixels, |name| {
            artifact::read_blob(root, name, size).map(Arc::new)
        })?;
        if rgba.len() != size {
            return Err("invalid texture data length".into());
        }
        dl.textures.push(TextureDraw { id, uv: t.uv });
        dl.texture_pixels.push(TexturePixels {
            width: t.width,
            height: t.height,
            rev: 1,
            rgba,
        });
    }
    let mut fragments = HashMap::new();
    let mut sources = HashMap::new();
    for f in p.fragments {
        let source = match f.source {
            ShaderSource::Inline(text) => {
                shared(&mut sources, text, |s| Ok(Arc::<str>::from(s.as_str())))?
            }
            ShaderSource::Earlier(index) => dl
                .fragment_sources
                .get(index)
                .ok_or("invalid fragment shader reference")?
                .clone(),
        };
        let id = *fragments.entry(f.id).or_insert_with(|| {
            kui_core::FragmentId::from_ffi(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        });
        let image = match f.image_kind {
            0 => FragmentImage::None,
            1 => FragmentImage::Atlas(f.image_uv),
            2 if (f.image_index as usize) < dl.textures.len() => FragmentImage::Texture {
                index: f.image_index,
                uv: f.image_uv,
            },
            _ => return Err("invalid fragment image".into()),
        };
        dl.fragments.push(FragmentDraw {
            id,
            params: f.params,
            image,
        });
        dl.fragment_sources.push(source);
    }
    let mut geometry = HashMap::new();
    let mut shaders = HashMap::new();
    for s in p.sprites {
        let shader = match s.shader {
            ShaderSource::Inline(source) => shared(&mut shaders, source, |source| {
                kui_core::VertexShader::new(source)
            })?,
            ShaderSource::Earlier(index) => dl
                .sprite_draws
                .get(index)
                .ok_or("invalid sprite shader reference")?
                .draw
                .shader
                .clone(),
        };
        let image = match s.texture {
            None => FragmentImage::Atlas(s.uv),
            Some(index) if (index as usize) < dl.textures.len() => {
                FragmentImage::Texture { index, uv: s.uv }
            }
            _ => return Err("invalid sprite image".into()),
        };
        let buffer = shared(&mut geometry, s.data, |name| {
            let limit = sprite_bytes_left.min(kui_core::SpriteBuffer::MAX_ENCODED_BYTES);
            let bytes = artifact::read_blob(root, name, limit)
                .map_err(|e| format!("sprite geometry ({limit} bytes available): {e}"))?;
            sprite_bytes_left -= bytes.len();
            let buffer = kui_core::SpriteBuffer::decode(&bytes).map_err(|e| e.to_string())?;
            Ok(Arc::new(buffer))
        })?;
        dl.sprite_draws.push(kui_core::display::SpriteDraw {
            image,
            draw: kui_core::canvas::BufferDraw {
                buffer,
                params: s.params,
                shader,
            },
        });
    }
    for q in &dl.quads {
        if q.kind == QuadKind::Sprites && q.uv[0] as usize >= dl.sprite_draws.len()
            || q.kind == QuadKind::Fragment && q.uv[0] as usize >= dl.fragments.len()
            || q.kind == QuadKind::Texture && q.uv[0] as usize >= dl.textures.len()
        {
            return Err("invalid quad resource reference".into());
        }
    }
    let size = p.atlas_size as usize * p.atlas_size as usize * 4;
    let bytes = artifact::read_blob(root, &p.atlas, size)?;
    if bytes.len() != size {
        return Err("invalid atlas data length".into());
    }
    let mut atlas = kui_core::atlas::GlyphAtlas::with_size(p.atlas_size);
    atlas.pixels = bytes;
    atlas.dirty = true;
    atlas.rev = 1;
    Ok((dl, atlas, c(p.background)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_sprite_draws_share_sheet_and_geometry_through_replay() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut core = Core::new();
        let sheet = core.resources.add_image(2, 1, vec![0; 8]);
        // Updating an image promotes it to a standalone texture. Each
        // streamed crop now has its own texture slot in the display list.
        let rgba = vec![255, 0, 0, 255, 0, 255, 0, 255];
        assert!(core.update_image(sheet, 2, 1, rgba.clone()));
        let frames = [0., 0., 1., 1., 4., 4., 1., 0., 1., 1., 4., 4.];
        let items = [0., 0., 0., 1., 4., 0.];
        let buffer = Arc::new(kui_core::SpriteBuffer::from_flat(&frames, &items).unwrap());
        let layer = kui_core::Drawing::record(|pen| {
            pen.sprites_flat(sheet, &frames, &items);
            for value in [1., 2.] {
                pen.buffer(sheet, buffer.clone(), Default::default(), [value; 16]);
            }
        })
        .unwrap();
        let mut ui = core.frame(Size::new(8., 4.), 1.);
        ui.canvas(&[layer], kui_core::NodeSpec::row().fill());
        ui.finish();
        let encoded = buffer.encode();
        let (mut sheets, mut buffers) = (0, 0);
        let name = save_with(root, &core, MAX_SPRITE_BYTES, |bytes| {
            if bytes == rgba.as_slice() {
                sheets += 1;
            }
            if bytes == encoded.as_slice() {
                buffers += 1;
            }
            artifact::blob(root, bytes)
        })
        .unwrap();
        assert_eq!((sheets, buffers), (1, 1));
        drop(core);

        let (dl, _, _) = load(root, &name).unwrap();
        assert_eq!(dl.textures.len(), 4);
        assert_eq!(dl.textures[0].uv, [0, 0, 1, 1]);
        assert_eq!(dl.textures[1].uv, [1, 0, 1, 1]);
        assert!(
            dl.texture_pixels
                .iter()
                .all(|p| Arc::ptr_eq(&p.rgba, &dl.texture_pixels[0].rgba))
        );
        let first = &dl.sprite_draws[0].draw;
        let second = &dl.sprite_draws[1].draw;
        assert!(Arc::ptr_eq(&first.buffer, &second.buffer));
        assert!(std::ptr::eq(first.shader.source(), second.shader.source()));
        assert_eq!(first.params, [1.; 16]);
        assert_eq!(second.params, [2.; 16]);

        // A repeated blob still has to match each draw's declared size.
        let bytes = artifact::read_blob(root, &name, 1024 * 1024).unwrap();
        let mut packet: Packet = serde_json::from_slice(&bytes).unwrap();
        packet.textures[1].width += 1;
        let bad = artifact::blob(root, &serde_json::to_vec(&packet).unwrap()).unwrap();
        assert!(matches!(load(root, &bad), Err(e) if e == "invalid texture data length"));
    }

    #[test]
    fn sprite_geometry_budget_counts_distinct_blobs_on_save_and_replay() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut core = Core::new();
        let sheet = core.resources.add_image(1, 1, vec![255; 4]);
        let buffer = |x| {
            let frames = [0., 0., 1., 1., 4., 4.];
            Arc::new(kui_core::SpriteBuffer::from_flat(&frames, &[0., x, 0.]).unwrap())
        };
        let first = buffer(0.);
        let last = buffer(4.);
        let limit = first.encode().len() + last.encode().len();
        let layer = kui_core::Drawing::record(|pen| {
            for geometry in [first.clone(), first, buffer(0.), last] {
                pen.buffer(sheet, geometry, Default::default(), [0.; 16]);
            }
        })
        .unwrap();
        let mut ui = core.frame(Size::new(8., 4.), 1.);
        ui.canvas(&[layer], kui_core::NodeSpec::row().fill());
        ui.finish();

        let write = |budget| save_with(root, &core, budget, |bytes| artifact::blob(root, bytes));
        let name = write(limit).unwrap();
        let (dl, _, _) = load_with_geometry_limit(root, &name, limit).unwrap();
        assert_eq!(dl.sprite_draws.len(), 4);
        let draws = &dl.sprite_draws;
        assert!(Arc::ptr_eq(&draws[0].draw.buffer, &draws[2].draw.buffer));
        assert!(!Arc::ptr_eq(&draws[0].draw.buffer, &draws[3].draw.buffer));
        assert!(write(limit - 1).unwrap_err().contains("sprite geometry"));
        assert!(matches!(
            load_with_geometry_limit(root, &name, limit - 1),
            Err(e) if e.contains("sprite geometry")
        ));
    }

    #[test]
    fn area_polygons_store_one_fragment_source_and_read_inline_packets() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut core = Core::new();
        let points: Vec<_> = (0..12).map(|i| kui_core::Vec2::new(i as f32, 1.)).collect();
        let area = kui_core::Drawing::record(|p| p.area(points, 8., Color::WHITE)).unwrap();
        let mut ui = core.frame(Size::new(16., 10.), 1.);
        ui.canvas(&[area], kui_core::NodeSpec::row().fill());
        ui.finish();
        let name = save(root, &core).unwrap();
        let bytes = artifact::read_blob(root, &name, MAX_PACKET_BYTES).unwrap();
        let mut packet: Packet = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(packet.version, 2);
        assert_eq!(packet.fragments.len(), 3);
        let ShaderSource::Inline(source) = &packet.fragments[0].source else {
            panic!("first polygon must carry the WGSL");
        };
        let source = source.clone();
        let check = |name: &str| {
            let (dl, _, _) = load(root, name).unwrap();
            assert_eq!(dl.fragment_sources[0].as_ref(), source.as_str());
            assert!(
                dl.fragment_sources
                    .iter()
                    .all(|s| Arc::ptr_eq(s, &dl.fragment_sources[0]))
            );
            assert_ne!(dl.fragments[0].params, dl.fragments[2].params);
        };
        check(&name);
        for f in &mut packet.fragments[1..] {
            assert!(matches!(f.source, ShaderSource::Earlier(0)));
            f.source = ShaderSource::Inline(source.clone());
        }
        packet.version = 1;
        let write = |packet: &Packet| {
            artifact::blob(root, &packet.encode(MAX_PACKET_BYTES).unwrap()).unwrap()
        };
        check(&write(&packet));
        packet.version = 2;
        packet.fragments[0].source = ShaderSource::Earlier(0);
        assert!(
            matches!(load(root, &write(&packet)), Err(e) if e == "invalid fragment shader reference")
        );
    }

    #[test]
    fn sprite_packets_share_wgsl_and_accept_legacy_inline_sources() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut core = Core::new();
        let sheet = core.resources.add_image(1, 1, vec![255; 4]);
        let buffer = Arc::new(
            kui_core::SpriteBuffer::from_flat(&[0., 0., 1., 1., 4., 4.], &[0., 0., 0.]).unwrap(),
        );
        let source = "fn vertex(v: SpriteVertex, p: array<vec4<f32>, 4>) -> SpriteVertex {
            var result = v;
            result.position.x += p[0].x;
            return result;
        }";
        let shader = kui_core::VertexShader::new(source).unwrap();
        let layer = kui_core::Drawing::record(|pen| {
            pen.buffer(sheet, buffer.clone(), Default::default(), [0.; 16]);
            pen.buffer(sheet, buffer.clone(), shader.clone(), [1.; 16]);
            pen.buffer(sheet, buffer.clone(), shader, [2.; 16]);
        })
        .unwrap();
        let mut ui = core.frame(Size::new(8., 4.), 1.);
        ui.canvas(&[layer], kui_core::NodeSpec::row().fill());
        ui.finish();
        let name = save(root, &core).unwrap();
        let bytes = artifact::read_blob(root, &name, MAX_PACKET_BYTES).unwrap();
        let mut packet: Packet = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(packet.version, 2);
        assert!(matches!(&packet.sprites[1].shader, ShaderSource::Inline(s) if s == source));
        assert!(matches!(packet.sprites[2].shader, ShaderSource::Earlier(1)));
        assert_eq!(packet.encode(bytes.len()).unwrap(), bytes);
        assert!(packet.encode(bytes.len() - 1).is_err());

        let check = |name: &str| {
            let (dl, _, _) = load(root, name).unwrap();
            let first = &dl.sprite_draws[1].draw;
            let second = &dl.sprite_draws[2].draw;
            assert_eq!(first.shader.source(), source);
            assert!(std::ptr::eq(first.shader.source(), second.shader.source()));
            assert_eq!(second.params, [2.; 16]);
        };
        check(&name);
        let write = |packet: &Packet| {
            artifact::blob(root, &packet.encode(MAX_PACKET_BYTES).unwrap()).unwrap()
        };
        packet.sprites[2].shader = ShaderSource::Inline(source.to_owned());
        packet.version = 1;
        check(&write(&packet));

        // Neither the current draw nor a future draw can supply a shader.
        packet.version = 2;
        for index in [1, 2, usize::MAX] {
            packet.sprites[1].shader = ShaderSource::Earlier(index);
            assert!(
                matches!(load(root, &write(&packet)), Err(e) if e == "invalid sprite shader reference")
            );
        }
    }

    #[test]
    fn drawing_packet_reconstructs_pixels_without_a_live_core() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = Core::new_in(&kui_core::Session::with_fonts(
            "en-US",
            [include_bytes!("../../assets/fonts/NotoSans-Regular.ttf").to_vec()],
        ));
        let id = core.resources.add_image(2, 2, vec![255; 16]);
        core.update_image(
            id,
            2,
            2,
            vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
            ],
        );
        let fragment=core.add_fragment("fn fragment(in: FragmentIn, params: array<vec4<f32>, 4>) -> vec4<f32> {return kui_sample(in.local / max(in.size,vec2<f32>(1.0))) * vec4<f32>(params[0].xyz,1.0);}").unwrap();
        core.set_time(0.375);
        let mut ui = core.frame(Size::new(140.0, 100.0), 1.0);
        ui.with(
            kui_core::NodeSpec::column()
                .size(140.0, 100.0)
                .clip()
                .radius(6.0)
                .bg(Color::hex(0x345678ff)),
            |ui| {
                let sprites = kui_core::SpriteBuffer::new(
                    [kui_core::SpriteFrame {
                        src: [0, 0, 2, 2],
                        size: Size::new(10., 10.),
                    }],
                    [kui_core::SpriteInstance {
                        frame: 0,
                        position: kui_core::Vec2::ZERO,
                    }],
                )
                .unwrap();
                let shader = kui_core::VertexShader::new(
                    "fn vertex(v: SpriteVertex, p: array<vec4<f32>, 4>) -> SpriteVertex {
                        var result = v;
                        result.position.x += v.time * p[3].w;
                        return result;
                    }",
                )
                .unwrap();
                let layer = kui_core::Drawing::record(|p| {
                    let mut params = [0.; 16];
                    params[15] = 8.;
                    p.buffer(id, Arc::new(sprites), shader, params)
                })
                .unwrap();
                ui.canvas(&[layer], kui_core::NodeSpec::row().size(10., 10.));
                ui.text("recorded", kui_core::TextStyle::new(14.0));
                ui.image(
                    id,
                    kui_core::NodeSpec::row().size(40.0, 40.0).label("texture"),
                );
                ui.fragment(
                    fragment.with_image(id),
                    &[0.5, 0.75, 1.0, 0.0],
                    kui_core::NodeSpec::row()
                        .size(30.0, 20.0)
                        .label("shader texture"),
                );
            },
        );
        ui.finish();
        let _ = core.output();
        let original = kui_native::capture(&core).unwrap();
        let packet = save(dir.path(), &core).unwrap();
        drop(core);
        let replay = render(dir.path(), &packet).unwrap();
        assert_eq!(original, replay);
        assert!(artifact::safe_join(dir.path(), "../escape").is_err());
    }
}
