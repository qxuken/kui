//! Immutable geometry per GPU device. A weak reference keeps the allocation's
//! identity unique without keeping the CPU data alive after the last layer.
use super::*;
use kui_core::{SpriteBuffer, VertexShader};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

// The shared dynamic binding holds a canvas instance plus 16 floats.
pub(super) const UNIFORM_SIZE: usize =
    size_of::<Instance>() + size_of::<kui_core::vertex::SpriteParams>();

pub(super) type Buffer = Arc<OnceLock<wgpu::Buffer>>;

#[derive(Default)]
pub(super) struct Geometry {
    buffers: Mutex<HashMap<usize, (Weak<SpriteBuffer>, Buffer)>>,
    occupied: AtomicBool,
    #[cfg(test)]
    uploads: std::sync::atomic::AtomicUsize,
}

impl Geometry {
    // One lookup per slot. Never hold the device-wide map lock while
    // allocating, uploading, compiling a shader or encoding a render pass.
    fn resolve(&self, dl: &DisplayList) -> Vec<Buffer> {
        if dl.sprite_draws.is_empty() && !self.occupied.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let mut buffers = self.buffers.lock().unwrap_or_else(|e| e.into_inner());
        buffers.retain(|_, (owner, _)| owner.strong_count() != 0);
        let slots = dl
            .sprite_draws
            .iter()
            .map(|sprite| {
                let buffer = &sprite.draw.buffer;
                let (_, slot) = buffers
                    .entry(Arc::as_ptr(buffer) as usize)
                    .or_insert_with(|| (Arc::downgrade(buffer), Default::default()));
                slot.clone()
            })
            .collect();
        self.occupied.store(!buffers.is_empty(), Ordering::Relaxed);
        slots
    }

    #[cfg(test)]
    pub(super) fn uploads(&self) -> usize {
        self.uploads.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(super) fn live_buffers(&self) -> usize {
        self.buffers.lock().unwrap().len()
    }
}

#[derive(Default)]
pub(super) struct Cache {
    pipelines: HashMap<VertexShader, (wgpu::RenderPipeline, bool)>,
    #[cfg(test)]
    pub compilations: usize,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Item {
    position: [f32; 2],
    size: [f32; 2],
    crop: [f32; 4],
    frame: u32,
}

pub(super) fn buffer_size(buffer: &SpriteBuffer) -> u64 {
    buffer.instances().len() as u64 * size_of::<Item>() as u64
}

fn upload(device: &wgpu::Device, buffer: &SpriteBuffer) -> wgpu::Buffer {
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("kui.sprites"),
        size: buffer_size(buffer),
        usage: wgpu::BufferUsages::VERTEX,
        mapped_at_creation: true,
    });
    {
        let mut mapped = buf
            .slice(..)
            .get_mapped_range_mut()
            .expect("new sprite buffer is mapped");
        let (items, _) = mapped.slice(..).into_chunks::<{ size_of::<Item>() }>();
        items.write_iter(buffer.instances().iter().map(|item| {
            let f = buffer.frames()[item.frame as usize];
            bytemuck::cast(Item {
                position: [item.position.x, item.position.y],
                size: [f.size.w, f.size.h],
                crop: f.src.map(|v| v as f32),
                frame: item.frame,
            })
        }));
    }
    buf.unmap();
    buf
}

fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    shader: &VertexShader,
) -> wgpu::RenderPipeline {
    // Match the ordinary image pipeline's rounding at fractional edges.
    // Image coverage is scalar, so premultiplied alpha gives the same
    // result as dual-source output without a second blend source.
    let premultiply = device
        .features()
        .contains(wgpu::Features::DUAL_SOURCE_BLENDING);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("kui.sprite_vertex"),
        source: wgpu::ShaderSource::Wgsl(shader.module_source().into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("kui.sprites"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("sprite_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Item>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0=>Float32x2,1=>Float32x2,2=>Float32x4,3=>Uint32],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("sprite_fragment"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("KUI_KIND", 3.), ("KUI_PREMULTIPLY", f64::from(premultiply))],
                ..Default::default()
            },
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(if premultiply {
                    wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING
                } else {
                    wgpu::BlendState::ALPHA_BLENDING
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        multisample: Default::default(),
        depth_stencil: None,
        multiview_mask: None,
        cache: None,
    })
}

impl Cache {
    // Keep a bounded set of unused pipelines for blinking or clipped
    // layers. Pipelines referenced by the current frame must all survive.
    fn trim(&mut self) {
        let mut idle = 0;
        self.pipelines.retain(|_, (_, used)| {
            if std::mem::take(used) {
                return true;
            }
            idle += 1;
            idle <= 8
        });
    }
}

impl Renderer {
    pub(super) fn prepare_sprites(&mut self, dl: &DisplayList) -> Vec<Buffer> {
        let geometry = &self.gpu.0.sprite_geometry;
        let slots = geometry.resolve(dl);
        if dl.sprite_draws.is_empty() {
            self.sprites.trim();
            return slots;
        }
        let align = self.uniform_align as usize;
        self.fragment_bytes
            .resize((dl.fragments.len() + dl.sprite_draws.len()) * align, 0);
        let device = self.gpu.device();
        let layout = &self.bindings.get(&self.gpu).fragment_layouts.pipeline;
        for (index, q) in dl.quads.iter().enumerate() {
            if q.kind != QuadKind::Sprites {
                continue;
            }
            let slot = q.uv[0] as usize;
            let Some(sprite) = dl.sprite_draws.get(slot) else {
                continue;
            };
            let buffer = &sprite.draw.buffer;
            if buffer.instances().is_empty() {
                continue;
            }
            slots[slot].get_or_init(|| {
                #[cfg(test)]
                geometry.uploads.fetch_add(1, Ordering::Relaxed);
                upload(device, buffer)
            });
            let (_, used) = self
                .sprites
                .pipelines
                .entry(sprite.draw.shader.clone())
                .or_insert_with(|| {
                    #[cfg(test)]
                    {
                        self.sprites.compilations += 1;
                    }
                    (
                        pipeline(device, layout, self.config.format, &sprite.draw.shader),
                        false,
                    )
                });
            *used = true;
            // Group planning may already have folded opacity into this marker.
            let mut canvas = self
                .instances
                .get(index)
                .copied()
                .unwrap_or_else(|| instance_of(q, &dl.clips, &dl.textures));
            // Older capture packets only stored the physical rectangle.
            canvas.pos = if q.uv[3] != 0 {
                [f32::from_bits(q.uv[1]), f32::from_bits(q.uv[2])]
            } else {
                [q.rect.x / dl.scale, q.rect.y / dl.scale]
            };
            canvas.size = [q.rect.w, q.rect.h];
            canvas.params = [0., 1., 3., 0.];
            // Sprites have no border. Use its four floats for the same
            // pre-transform cull rectangle as ordinary image quads. A
            // custom vertex can move any corner, so disable this shortcut.
            canvas.border_color = if sprite.draw.shader.is_identity() {
                let r = dl.clip_of(q).visible_in(dl.viewport);
                [r.x, r.y, r.w, r.h]
            } else {
                [0.; 4]
            };
            canvas.uv = sprite.image.uv().map(|v| v as f32);
            let at = (dl.fragments.len() + slot) * align;
            let dst = &mut self.fragment_bytes[at..at + UNIFORM_SIZE];
            dst[..size_of::<Instance>()].copy_from_slice(bytemuck::bytes_of(&canvas));
            dst[size_of::<Instance>()..].copy_from_slice(bytemuck::bytes_of(&sprite.draw.params));
        }
        self.sprites.trim();
        slots
    }

    pub(super) fn draw_sprites(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        dl: &DisplayList,
        prep: &Prepared,
        slot: usize,
    ) {
        let Some(sprite) = dl.sprite_draws.get(slot) else {
            return;
        };
        let Some(buf) = prep.sprite_buffers[slot].get() else {
            return;
        };
        let frame = &self.slots[self.slot];
        let bind = match sprite.image {
            kui_core::FragmentImage::Atlas(_) => &frame.bind,
            kui_core::FragmentImage::Texture { index, .. } => {
                let Some(&Some(group)) = prep.texture_binds.get(index as usize) else {
                    return;
                };
                &prep.image_groups[group]
            }
            kui_core::FragmentImage::None => return,
        };
        pass.set_pipeline(&self.sprites.pipelines[&sprite.draw.shader].0);
        pass.set_bind_group(0, bind, &[]);
        let offset = (dl.fragments.len() + slot) as u32 * self.uniform_align;
        pass.set_bind_group(1, &frame.frag_bind, &[offset]);
        pass.set_vertex_buffer(0, buf.slice(..));
        pass.draw(0..6, 0..sprite.draw.buffer.instances().len() as u32);
        pass.set_vertex_buffer(0, frame.buf.slice(frame.instances_at..));
    }
}
