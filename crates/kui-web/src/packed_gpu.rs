//! Draw data shared by the packed app's WASI module and its WebGPU module.
//! The app sends one display list per frame and uploads only changed pixels.
use kui_core::display::{Clip, DisplayList, FragmentImage, Quad, QuadKind, TextureDraw};
use kui_core::geom::Transform;
use kui_core::{Color, Rect};
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
struct Frame {
    viewport: [f32; 2],
    scale: f32,
    time: f32,
    background: [f32; 4],
    quads: Vec<QuadData>,
    clips: Vec<ClipData>,
    textures: Vec<TextureData>,
    fragments: Vec<FragmentData>,
    sprites: Vec<SpriteData>,
    reset_sprites: bool,
    dropped_sprites: Vec<u64>,
    dropped_textures: Vec<u64>,
    dropped_fragments: Vec<u64>,
}

#[cfg(all(target_os = "wasi", not(feature = "rust-wgpu")))]
impl Frame {
    fn record(&mut self, list: &DisplayList, background: [f32; 4]) {
        self.viewport = [list.viewport.w, list.viewport.h];
        self.scale = list.scale;
        self.time = list.time;
        self.background = background;
        self.quads.clear();
        self.quads.extend(list.quads.iter().map(QuadData::from));
        self.clips.clear();
        self.clips.extend(list.clips.iter().map(ClipData::from));
        self.textures.clear();
        self.textures
            .extend(list.textures.iter().map(TextureData::from));
        self.fragments.clear();
        self.fragments
            .extend(list.fragments.iter().map(|f| FragmentData {
                id: f.id.to_ffi(),
                params: f.params,
                image: f.image.into(),
            }));
        self.dropped_textures.clear();
        self.dropped_textures
            .extend(list.dropped_textures.iter().map(|id| id.to_ffi()));
        self.dropped_fragments.clear();
        self.dropped_fragments
            .extend(list.dropped_fragments.iter().map(|id| id.to_ffi()));
    }
}

#[derive(Serialize, Deserialize)]
struct QuadData {
    rect: [f32; 4],
    color: [f32; 4],
    border_color: [f32; 4],
    radius: [f32; 4],
    border_w: f32,
    blur: f32,
    kind: u8,
    clip: u32,
    uv: [u32; 4],
}

impl From<&Quad> for QuadData {
    fn from(q: &Quad) -> Self {
        Self {
            rect: rect(q.rect),
            color: color(q.color),
            border_color: color(q.border_color),
            radius: q.radius,
            border_w: q.border_w,
            blur: q.blur,
            kind: q.kind as u8,
            clip: q.clip,
            uv: q.uv,
        }
    }
}

impl TryFrom<QuadData> for Quad {
    type Error = &'static str;

    fn try_from(q: QuadData) -> Result<Self, Self::Error> {
        Ok(Self {
            rect: unpack_rect(q.rect),
            color: unpack_color(q.color),
            border_color: unpack_color(q.border_color),
            radius: q.radius,
            border_w: q.border_w,
            blur: q.blur,
            kind: *QuadKind::ALL
                .get(q.kind as usize)
                .ok_or("unknown quad kind")?,
            clip: q.clip,
            uv: q.uv,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct ClipData {
    rect: [f32; 4],
    radius: [f32; 4],
    transform: [f32; 7],
    inner: [f32; 4],
    inner_radius: [f32; 4],
}

impl From<&Clip> for ClipData {
    fn from(c: &Clip) -> Self {
        let Transform {
            angle,
            scale,
            tx,
            ty,
            sx,
            sy,
            shear,
        } = c.transform;
        Self {
            rect: rect(c.rect),
            radius: c.radius,
            transform: [angle, scale, tx, ty, sx, sy, shear],
            inner: rect(c.inner),
            inner_radius: c.inner_radius,
        }
    }
}

impl From<ClipData> for Clip {
    fn from(c: ClipData) -> Self {
        let [angle, scale, tx, ty, sx, sy, shear] = c.transform;
        Self {
            rect: unpack_rect(c.rect),
            radius: c.radius,
            transform: Transform {
                angle,
                scale,
                tx,
                ty,
                sx,
                sy,
                shear,
            },
            inner: unpack_rect(c.inner),
            inner_radius: c.inner_radius,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct TextureData {
    id: u64,
    uv: [u32; 4],
}

impl From<&TextureDraw> for TextureData {
    fn from(t: &TextureDraw) -> Self {
        Self {
            id: t.id.to_ffi(),
            uv: t.uv,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct SpriteData {
    id: u64,
    geometry: Option<Vec<u8>>,
    shader: String,
    params: [f32; 16],
    image: FragmentImageData,
}

#[cfg(any(feature = "rust-wgpu", test))]
impl SpriteData {
    fn resolve(
        &mut self,
        uploaded: &mut std::collections::HashMap<u64, std::sync::Arc<kui_core::SpriteBuffer>>,
    ) -> Result<std::sync::Arc<kui_core::SpriteBuffer>, String> {
        if let Some(data) = self.geometry.take() {
            let buffer = kui_core::SpriteBuffer::decode(&data).map_err(|e| e.to_string())?;
            uploaded.insert(self.id, std::sync::Arc::new(buffer));
        }
        uploaded
            .get(&self.id)
            .cloned()
            .ok_or_else(|| "missing sprite upload".into())
    }
}

#[derive(Serialize, Deserialize)]
struct FragmentData {
    id: u64,
    params: [f32; 16],
    image: FragmentImageData,
}

#[derive(Serialize, Deserialize)]
enum FragmentImageData {
    None,
    Atlas([u32; 4]),
    Texture { index: u32, uv: [u32; 4] },
}

impl From<FragmentImage> for FragmentImageData {
    fn from(image: FragmentImage) -> Self {
        match image {
            FragmentImage::None => Self::None,
            FragmentImage::Atlas(uv) => Self::Atlas(uv),
            FragmentImage::Texture { index, uv } => Self::Texture { index, uv },
        }
    }
}

impl From<FragmentImageData> for FragmentImage {
    fn from(image: FragmentImageData) -> Self {
        match image {
            FragmentImageData::None => Self::None,
            FragmentImageData::Atlas(uv) => Self::Atlas(uv),
            FragmentImageData::Texture { index, uv } => Self::Texture { index, uv },
        }
    }
}

fn rect(r: Rect) -> [f32; 4] {
    [r.x, r.y, r.w, r.h]
}

fn unpack_rect([x, y, w, h]: [f32; 4]) -> Rect {
    Rect::new(x, y, w, h)
}

fn color(c: Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

fn unpack_color([r, g, b, a]: [f32; 4]) -> Color {
    Color { r, g, b, a }
}

#[cfg(all(target_os = "wasi", not(feature = "rust-wgpu")))]
mod sender {
    use super::*;
    use kui_core::{Core, FragmentId, ImageId};
    use std::collections::{HashMap, HashSet};

    #[link(wasm_import_module = "kui_gpu")]
    unsafe extern "C" {
        fn upload_atlas(size: u32, x: u32, y: u32, w: u32, h: u32, pixels: *const u8, len: usize);
        fn upload_texture(id: u64, rev: u32, w: u32, h: u32, pixels: *const u8, len: usize);
        fn upload_fragment(id: u64, source: *const u8, len: usize);
        fn render(frame: *const u8, len: usize) -> u32;
    }

    #[derive(Default)]
    pub(crate) struct Sender {
        frame: Frame,
        bytes: Vec<u8>,
        atlas_rows: Vec<u8>,
        textures: HashMap<ImageId, u32>,
        fragments: HashSet<FragmentId>,
        // Pin allocation identities until the receiver retires them.
        sprites: HashMap<u64, std::sync::Weak<kui_core::SpriteBuffer>>,
    }

    impl Sender {
        // A hidden layer can own the same geometry for many frames.
        // Retire it only once its last application reference disappears.
        fn record_sprites(&mut self, list: &DisplayList) {
            self.frame.sprites.clear();
            self.frame.dropped_sprites.clear();
            if self.frame.reset_sprites {
                self.sprites.clear();
            }
            self.sprites.retain(|id, owner| {
                if owner.strong_count() > 0 {
                    return true;
                }
                self.frame.dropped_sprites.push(*id);
                false
            });
            for sprite in &list.sprite_draws {
                let draw = &sprite.draw;
                let id = std::sync::Arc::as_ptr(&draw.buffer) as u64;
                let mut geometry = None;
                self.sprites.entry(id).or_insert_with(|| {
                    geometry = Some(draw.buffer.encode());
                    std::sync::Arc::downgrade(&draw.buffer)
                });
                self.frame.sprites.push(SpriteData {
                    id,
                    geometry,
                    shader: draw.shader.source().to_owned(),
                    params: draw.params,
                    image: sprite.image.into(),
                });
            }
        }

        pub fn present(&mut self, core: &mut Core) -> u32 {
            let background = color(core.theme().bg);
            let (list, atlas) = core.output();
            self.frame.record(list, background);
            self.record_sprites(list);
            self.bytes.clear();
            let Ok(bytes) = postcard::to_extend(&self.frame, std::mem::take(&mut self.bytes))
            else {
                self.frame.reset_sprites = true;
                return 2;
            };
            self.bytes = bytes;

            // The browser copies each borrowed slice synchronously and catches
            // renderer errors before returning to the app's Wasm stack.
            unsafe {
                if let Some([x, y, w, h]) = atlas.dirty_rect() {
                    let pixels = if x == 0 && w == atlas.size {
                        let start = (y * atlas.size * 4) as usize;
                        &atlas.pixels[start..start + (w * h * 4) as usize]
                    } else {
                        self.atlas_rows.clear();
                        for row in y..y + h {
                            let start = ((row * atlas.size + x) * 4) as usize;
                            self.atlas_rows
                                .extend_from_slice(&atlas.pixels[start..start + (w * 4) as usize]);
                        }
                        &self.atlas_rows
                    };
                    upload_atlas(atlas.size, x, y, w, h, pixels.as_ptr(), pixels.len());
                }
                for id in &list.dropped_textures {
                    self.textures.remove(id);
                }
                for id in &list.dropped_fragments {
                    self.fragments.remove(id);
                }
                for (draw, pixels) in list.textures.iter().zip(&list.texture_pixels) {
                    if self.textures.insert(draw.id, pixels.rev) != Some(pixels.rev) {
                        upload_texture(
                            draw.id.to_ffi(),
                            pixels.rev,
                            pixels.width,
                            pixels.height,
                            pixels.rgba.as_ptr(),
                            pixels.rgba.len(),
                        );
                    }
                }
                for (draw, source) in list.fragments.iter().zip(&list.fragment_sources) {
                    if self.fragments.insert(draw.id) {
                        upload_fragment(draw.id.to_ffi(), source.as_ptr(), source.len());
                    }
                }
                let status = render(self.bytes.as_ptr(), self.bytes.len());
                self.frame.reset_sprites = status == 2;
                if status != 2 {
                    atlas.mark_uploaded();
                }
                status
            }
        }
    }

    #[test]
    fn sprite_upload_survives_hidden_frames_and_retires_with_its_owner() {
        use kui_core::{SpriteBuffer, canvas::BufferDraw, display::SpriteDraw};
        use std::sync::Arc;
        let mut sender = Sender::default();
        let mut uploaded = HashMap::new();
        let mut dl = DisplayList::default();
        let sprite = SpriteDraw {
            image: FragmentImage::None,
            draw: BufferDraw {
                buffer: Arc::new(
                    SpriteBuffer::from_flat(&[0., 0., 1., 1., 2., 2.], &[0., 0., 0.]).unwrap(),
                ),
                shader: Default::default(),
                params: [0.; 16],
            },
        };
        dl.sprite_draws.push(sprite.clone());
        sender.record_sprites(&dl);
        let id = sender.frame.sprites[0].id;
        let first = sender.frame.sprites[0].resolve(&mut uploaded).unwrap();
        dl.clear();
        sender.record_sprites(&dl);
        assert!(sender.frame.dropped_sprites.is_empty());
        dl.sprite_draws.push(sprite);
        sender.record_sprites(&dl);
        assert!(sender.frame.sprites[0].geometry.is_none());
        let again = sender.frame.sprites[0].resolve(&mut uploaded).unwrap();
        assert!(Arc::ptr_eq(&first, &again));

        sender.frame.reset_sprites = true;
        sender.record_sprites(&dl);
        assert!(sender.frame.sprites[0].geometry.is_some());
        sender.frame.reset_sprites = false;
        dl.clear();
        sender.record_sprites(&dl);
        assert_eq!(sender.frame.dropped_sprites, [id]);
    }
}

#[cfg(all(target_os = "wasi", not(feature = "rust-wgpu")))]
pub(crate) use sender::Sender;

#[cfg(feature = "rust-wgpu")]
mod receiver {
    use super::*;
    use crate::WgpuPainter;
    use kui_core::display::{FragmentDraw, TexturePixels};
    use kui_core::{FragmentId, ImageId, Size};
    use std::{collections::HashMap, sync::Arc};
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    pub struct PackedRenderer {
        painter: WgpuPainter,
        frame: DisplayList,
        textures: HashMap<ImageId, TexturePixels>,
        fragments: HashMap<FragmentId, Arc<str>>,
        sprites: HashMap<u64, Arc<kui_core::SpriteBuffer>>,
        shaders: HashMap<String, kui_core::VertexShader>,
    }

    #[wasm_bindgen]
    impl PackedRenderer {
        pub async fn attach(
            canvas: web_sys::HtmlCanvasElement,
            device_lost: js_sys::Function,
        ) -> Result<PackedRenderer, JsValue> {
            let painter = WgpuPainter::new(canvas)
                .await
                .map_err(|err| JsValue::from_str(&err.to_string()))?;
            painter.on_device_lost(move |message| {
                let _ = device_lost.call1(&JsValue::UNDEFINED, &JsValue::from_str(&message));
            });
            Ok(Self {
                painter,
                frame: DisplayList::default(),
                textures: HashMap::new(),
                fragments: HashMap::new(),
                sprites: HashMap::new(),
                shaders: HashMap::new(),
            })
        }

        pub fn upload_atlas(
            &mut self,
            size: u32,
            x: u32,
            y: u32,
            w: u32,
            h: u32,
            rgba: &[u8],
        ) -> Result<(), JsValue> {
            self.painter
                .upload_atlas(size, [x, y, w, h], rgba)
                .map_err(|err| JsValue::from_str(&err.to_string()))
        }

        pub fn upload_texture(
            &mut self,
            id: u64,
            rev: u32,
            width: u32,
            height: u32,
            rgba: Vec<u8>,
        ) {
            self.textures.insert(
                ImageId::from_ffi(id),
                TexturePixels {
                    width,
                    height,
                    rev,
                    rgba: Arc::new(rgba),
                },
            );
        }

        pub fn upload_fragment(&mut self, id: u64, source: &str) {
            self.fragments
                .insert(FragmentId::from_ffi(id), Arc::from(source));
        }

        pub fn render(&mut self, bytes: &[u8], width: u32, height: u32) -> Result<u32, JsValue> {
            let packet: Frame =
                postcard::from_bytes(bytes).map_err(|err| JsValue::from_str(&err.to_string()))?;
            let frame = &mut self.frame;
            frame.clear();
            frame.viewport = Size::new(packet.viewport[0], packet.viewport[1]);
            frame.scale = packet.scale;
            frame.time = packet.time;
            for quad in packet.quads {
                frame
                    .quads
                    .push(quad.try_into().map_err(JsValue::from_str)?);
            }
            frame.clips.extend(packet.clips.into_iter().map(Clip::from));
            for id in packet.dropped_textures {
                let id = ImageId::from_ffi(id);
                self.textures.remove(&id);
                frame.dropped_textures.push(id);
            }
            for id in packet.dropped_fragments {
                let id = FragmentId::from_ffi(id);
                self.fragments.remove(&id);
                frame.dropped_fragments.push(id);
            }
            for draw in packet.textures {
                let id = ImageId::from_ffi(draw.id);
                let pixels = self
                    .textures
                    .get(&id)
                    .ok_or_else(|| JsValue::from_str("missing texture upload"))?;
                frame.textures.push(TextureDraw { id, uv: draw.uv });
                frame.texture_pixels.push(pixels.clone());
            }
            for draw in packet.fragments {
                let id = FragmentId::from_ffi(draw.id);
                let source = self
                    .fragments
                    .get(&id)
                    .ok_or_else(|| JsValue::from_str("missing fragment upload"))?;
                frame.fragments.push(FragmentDraw {
                    id,
                    params: draw.params,
                    image: draw.image.into(),
                });
                frame.fragment_sources.push(source.clone());
            }
            if packet.reset_sprites {
                self.sprites.clear();
            }
            for id in packet.dropped_sprites {
                self.sprites.remove(&id);
            }
            let mut shaders = HashMap::new();
            for mut sprite in packet.sprites {
                let buffer = sprite
                    .resolve(&mut self.sprites)
                    .map_err(|e| JsValue::from_str(&e))?;
                let shader = match shaders
                    .get(&sprite.shader)
                    .or_else(|| self.shaders.get(&sprite.shader))
                {
                    Some(shader) => shader.clone(),
                    None => kui_core::VertexShader::new(&sprite.shader)
                        .map_err(|e| JsValue::from_str(&e))?,
                };
                shaders.insert(sprite.shader, shader.clone());
                frame.sprite_draws.push(kui_core::display::SpriteDraw {
                    image: sprite.image.into(),
                    draw: kui_core::canvas::BufferDraw {
                        buffer,
                        shader,
                        params: sprite.params,
                    },
                });
            }
            // As in the native renderer, retain a few inactive programs
            // so blinking layers don't have to validate WGSL again.
            shaders.extend(self.shaders.drain().take(8));
            self.shaders = shaders;
            self.painter
                .paint_uploaded(frame, unpack_color(packet.background), [width, height])
                .map(u32::from)
                .map_err(|err| JsValue::from_str(&err.to_string()))
        }
    }
}

#[cfg(feature = "rust-wgpu")]
pub use receiver::PackedRenderer;
