//! Drawables acquired off the UI thread, sharing the ordinary painter.
use super::*;
#[cfg(test)]
mod tests;
use objc2::rc::Retained;
use objc2_metal::{MTLCommandBuffer, MTLCommandQueue, MTLResource, MTLTexture, MTLTextureType};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};

pub(super) fn encoder(gpu: &Gpu) -> Option<kui_metal::Encoder> {
    // SAFETY: only query device capabilities while the HAL guard is held.
    let device = unsafe { gpu.device().as_hal::<wgpu::hal::api::Metal>() }?;
    kui_metal::Encoder::new(device.raw_device(), gpu.dual_source(), gpu.0.lost.clone())
}

fn clear_color(c: wgpu::Color) -> objc2_metal::MTLClearColor {
    objc2_metal::MTLClearColor {
        red: c.r,
        green: c.g,
        blue: c.b,
        alpha: c.a,
    }
}

/// The three variants use the same immutable shader and layout. Compile
/// the general path here while Metal works on the solid and mask paths.
/// Join before drawing so the first frame uses the same pipeline as later
/// frames, even on a cold shader cache.
pub(super) fn compile_pipelines(
    build: impl Fn(i32) -> wgpu::RenderPipeline + Sync,
) -> (wgpu::RenderPipeline, Option<[wgpu::RenderPipeline; 2]>) {
    std::thread::scope(|scope| {
        let workers = [0, 1].map(|kind| {
            let build = &build;
            std::thread::Builder::new()
                .name(format!("kui pipeline {kind}"))
                .spawn_scoped(scope, move || build(kind))
                .map_err(|_| kind)
        });
        let general = build(-1);
        let specialized = workers.map(|worker| match worker {
            Ok(thread) => thread
                .join()
                .unwrap_or_else(|err| std::panic::resume_unwind(err)),
            Err(kind) => build(kind),
        });
        (general, Some(specialized))
    })
}

impl Renderer {
    // Only consuming edits invalidates the other mirror. Switching paths
    // on a clean page needs no upload.
    fn finish_metal_upload(&mut self, atlas: &mut GlyphAtlas) {
        if atlas.dirty {
            self.atlas_epoch = u64::MAX;
            atlas.mark_uploaded();
        }
    }

    /// The configured Metal surface layer, if this renderer owns one.
    pub fn metal_layer(&self) -> Option<Retained<CAMetalLayer>> {
        // SAFETY: retain the live layer while holding the HAL guard. It is
        // neither reconfigured nor destroyed through this handle.
        let surface = unsafe { self.surface.as_ref()?.as_hal::<wgpu::hal::api::Metal>() }?;
        let layer = surface.render_layer().lock().clone();
        Some(layer)
    }

    /// Draws and presents a drawable acquired from this surface’s Metal layer.
    ///
    /// # Safety
    /// The drawable must come from `metal_layer()` on this renderer, must
    /// not have been presented, and must not be used by another encoder.
    pub unsafe fn render_metal_drawable(
        &mut self,
        dl: &DisplayList,
        atlas: &mut GlyphAtlas,
        drawable: &objc2::runtime::ProtocolObject<dyn CAMetalDrawable>,
    ) -> Result<RenderReport, RenderError> {
        self.check_frame()?;
        let _ = self.gpu.device().poll(wgpu::PollType::Poll);
        let raw = drawable.texture();
        let device = unsafe { self.gpu.device().as_hal::<wgpu::hal::api::Metal>() }
            .ok_or(RenderError::DeviceLost)?;
        if Retained::as_ptr(&raw.device()) != Retained::as_ptr(device.raw_device()) {
            return Err(RenderError::DeviceLost);
        }
        drop(device);
        let layer = self.metal_layer().ok_or(RenderError::Reconfigure)?;
        if raw.pixelFormat() != layer.pixelFormat()
            || raw.textureType() != MTLTextureType::Type2D
            || raw.mipmapLevelCount() != 1
            || raw.sampleCount() != 1
        {
            return Err(RenderError::Validation);
        }
        let size = wgpu::Extent3d {
            width: raw.width() as u32,
            height: raw.height() as u32,
            depth_or_array_layers: 1,
        };
        if size.width != self.config.width || size.height != self.config.height {
            return Err(RenderError::Reconfigure);
        }
        let mut storage = [0; 64];
        let label = self.frame_label(&mut storage);
        if let Some(native) = &mut self.metal_encoder
            && self.ground.is_none()
            && let Some(pass) = native.pass(dl, atlas)
        {
            let queue = unsafe { self.gpu.queue().as_hal::<wgpu::hal::api::Metal>() }
                .ok_or(RenderError::DeviceLost)?;
            let command = queue
                .as_raw()
                .commandBuffer()
                .ok_or(RenderError::DeviceLost)?;
            drop(queue);
            if let Some(name) = label {
                command.setLabel(Some(&objc2_foundation::NSString::from_str(name)));
            }
            // SAFETY: fresh retaining command on this device's queue. The
            // exclusive drawable and its fixed format were checked above.
            if unsafe { pass.encode(&command, &raw, clear_color(self.clear_color)) }.is_some() {
                command.presentDrawable(objc2::runtime::ProtocolObject::from_ref(drawable));
                command.commit();
                // Native passes never contain sprite draws. Retire
                // geometry whose last owner left since the wgpu pass.
                drop(self.prepare_sprites(dl));
                self.finish_metal_upload(atlas);
                self.plan_backdrops(dl, None);
                self.plan_groups(dl, false);
                self.gpu
                    .refresh_texture_binds(&mut self.texture_epoch, &mut self.texture_binds);
                return Ok(RenderReport { vsync_wait_ms: 0.0 });
            }
            // Compilation or allocation failure. Don't retry every frame.
            self.metal_encoder = None;
        }
        let desc = wgpu::TextureDescriptor {
            label: Some("kui acquired drawable"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        };
        // SAFETY: the layer uses this renderer's device/format and supplies
        // a single-level 2D drawable. The clear discards its old contents.
        let texture = unsafe {
            let hal = wgpu::hal::metal::Device::texture_from_raw(
                raw,
                self.config.format,
                MTLTextureType::Type2D,
                1,
                1,
                size.into(),
                None,
            );
            self.gpu
                .device()
                .create_texture_from_hal::<wgpu::hal::api::Metal>(
                    hal,
                    &desc,
                    wgpu::TextureUses::UNINITIALIZED,
                )
        };
        self.sync_atlas(atlas, true);
        atlas.mark_uploaded();
        let prep = self.prepare(dl)?;
        let view = texture.create_view(&Default::default());
        let mut encoder = self
            .gpu
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label });
        self.draw(&mut encoder, dl, &prep, &view);
        self.submit(encoder.finish());
        // SAFETY: the rendering work has been committed on this same queue.
        // Match wgpu HAL's presentation ordering without acquiring again.
        let queue = unsafe { self.gpu.queue().as_hal::<wgpu::hal::api::Metal>() }
            .ok_or(RenderError::DeviceLost)?;
        let present = queue
            .as_raw()
            .commandBuffer()
            .ok_or(RenderError::DeviceLost)?;
        present.presentDrawable(objc2::runtime::ProtocolObject::from_ref(drawable));
        present.commit();
        Ok(RenderReport { vsync_wait_ms: 0.0 })
    }
}
