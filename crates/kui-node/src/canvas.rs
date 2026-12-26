//! The frame stream carries layer ranges. Native drawings keep the data
//! alive through redraws, even after the JavaScript model has moved on.
use crate::{count, err, parse_u64};
use kui_core::{Color, ImageId, Rect, Vec2};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::sync::Arc;

pub(super) struct Frame {
    pub stream: Vec<f64>,
    pub strings: Vec<u8>,
    pub layers: Vec<kui_core::Drawing>,
}

pub(super) fn retire_closed(
    trees: &mut std::collections::HashMap<String, Frame>,
    live: &[(kui_core::WindowId, std::rc::Rc<str>)],
) {
    trees.retain(|name, _| live.iter().any(|(_, open)| open.as_ref() == name));
}

// V8 sees only the small handles. Account for array storage once per
// object, never for each layer placement or retained redraw.
#[napi(custom_finalize)]
pub struct Drawing {
    inner: kui_core::Drawing,
}

pub(super) fn collect(layers: Option<Vec<ClassInstance<'_, Drawing>>>) -> Vec<kui_core::Drawing> {
    layers
        .unwrap_or_default()
        .iter()
        .map(|d| d.inner.clone())
        .collect()
}

impl ObjectFinalize for Drawing {
    fn finalize(self, env: Env) -> Result<()> {
        env.adjust_external_memory(-(self.inner.allocated_bytes() as i64))?;
        Ok(())
    }
}

#[napi(custom_finalize)]
pub struct SpriteBuffer {
    inner: Arc<kui_core::SpriteBuffer>,
}

impl ObjectFinalize for SpriteBuffer {
    fn finalize(self, env: Env) -> Result<()> {
        env.adjust_external_memory(-(self.inner.allocated_bytes() as i64))?;
        Ok(())
    }
}

#[napi]
impl SpriteBuffer {
    #[napi(constructor)]
    pub fn new(env: Env, frames: Float32Array, instances: Float32Array) -> Result<Self> {
        let data = kui_core::SpriteBuffer::from_flat(&frames, &instances)
            .map_err(|e| err(e.to_string()))?;
        env.adjust_external_memory(data.allocated_bytes() as i64)?;
        Ok(Self {
            inner: Arc::new(data),
        })
    }
}

#[napi]
pub struct VertexShader {
    inner: kui_core::VertexShader,
}

#[napi]
impl VertexShader {
    #[napi(constructor)]
    pub fn new(source: String) -> Result<Self> {
        Ok(Self {
            inner: kui_core::VertexShader::new(&source).map_err(err)?,
        })
    }
}

#[napi]
#[derive(Default)]
pub struct Recorder {
    pen: Option<kui_core::Recorder>,
}

fn image(id: &str) -> Result<ImageId> {
    Ok(ImageId::from_ffi(parse_u64(id)?))
}

#[napi]
impl Recorder {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            pen: Some(Default::default()),
        }
    }

    fn record(&mut self, op: impl FnOnce(&mut kui_core::Recorder) -> Result<()>) -> Result<()> {
        let pen = self
            .pen
            .as_mut()
            .ok_or_else(|| err("drawing recorder expired"))?;
        let result = op(pen);
        if result.is_err() {
            self.pen = None;
        }
        result
    }

    #[napi]
    #[allow(clippy::too_many_arguments)]
    pub fn rect(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        rgba: f64,
        radius: Option<f64>,
    ) -> Result<()> {
        self.record(|pen| {
            pen.rounded_rect(
                Rect::new(x as _, y as _, w as _, h as _),
                Color::hex(count(rgba, "rgba")?),
                radius.unwrap_or_default() as _,
            );
            Ok(())
        })
    }

    #[napi]
    #[allow(clippy::too_many_arguments)]
    pub fn segment(&mut self, x: f64, y: f64, u: f64, v: f64, width: f64, rgba: f64) -> Result<()> {
        self.record(|pen| {
            pen.segment(
                Vec2::new(x as _, y as _),
                Vec2::new(u as _, v as _),
                width as _,
                Color::hex(count(rgba, "rgba")?),
            );
            Ok(())
        })
    }

    #[napi]
    #[allow(clippy::too_many_arguments)]
    pub fn sprite(
        &mut self,
        id: String,
        sx: f64,
        sy: f64,
        sw: f64,
        sh: f64,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    ) -> Result<()> {
        self.record(|pen| {
            pen.sprite(
                image(&id)?,
                [
                    count(sx, "sx")?,
                    count(sy, "sy")?,
                    count(sw, "sw")?,
                    count(sh, "sh")?,
                ],
                Rect::new(x as _, y as _, w as _, h as _),
            );
            Ok(())
        })
    }

    #[napi]
    pub fn sprites(
        &mut self,
        id: String,
        frames: Float32Array,
        instances: Float32Array,
    ) -> Result<()> {
        self.record(|pen| {
            pen.sprites_flat(image(&id)?, &frames, &instances);
            Ok(())
        })
    }

    #[napi]
    pub fn buffer(
        &mut self,
        id: String,
        buffer: &SpriteBuffer,
        shader: Option<&VertexShader>,
        params: Option<Vec<f64>>,
    ) -> Result<()> {
        self.record(|pen| {
            let mut values = kui_core::vertex::SpriteParams::default();
            let params = params.unwrap_or_default();
            if params.len() > values.len() {
                return Err(err("expected up to 16 shader parameters"));
            }
            for (out, v) in values.iter_mut().zip(params) {
                *out = v as f32;
            }
            pen.buffer(
                image(&id)?,
                buffer.inner.clone(),
                shader.map(|s| s.inner.clone()).unwrap_or_default(),
                values,
            );
            Ok(())
        })
    }

    #[napi]
    pub fn finish(&mut self, env: Env) -> Result<Drawing> {
        let pen = self
            .pen
            .take()
            .ok_or_else(|| err("drawing recorder expired"))?;
        let inner = pen.finish().map_err(|e| err(e.to_string()))?;
        env.adjust_external_memory(inner.allocated_bytes() as i64)?;
        Ok(Drawing { inner })
    }
    #[napi]
    pub fn cancel(&mut self) {
        self.pen = None;
    }
}

#[test]
fn closing_a_window_releases_its_sprite_layers() {
    use kui_core::{Drawing, SpriteBuffer, VertexShader, WindowId};
    let mut trees = std::collections::HashMap::new();
    let core = kui_core::Core::new();
    let image = core.resources.add_image(1, 1, vec![255; 4]);
    let buffer = std::sync::Arc::new(
        SpriteBuffer::from_flat(&[0., 0., 1., 1., 1., 1.], &[0., 0., 0.]).unwrap(),
    );
    let weak = std::sync::Arc::downgrade(&buffer);
    let layer =
        Drawing::record(|p| p.buffer(image, buffer, VertexShader::default(), [0.; 16])).unwrap();
    trees.insert(
        "document".into(),
        Frame {
            stream: vec![],
            strings: vec![],
            layers: vec![layer],
        },
    );
    retire_closed(&mut trees, &[(WindowId(2), "document".into())]);
    assert!(weak.upgrade().is_some());
    retire_closed(&mut trees, &core.windows());
    assert!(weak.upgrade().is_none());
}
