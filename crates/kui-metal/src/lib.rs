//! Encode a single pass of Kui quads into a macOS Metal command buffer.
//! The caller supplies the device, command buffer and target. It owns
//! submission, presentation and the fallback for unsupported frames.
#![cfg(target_os = "macos")]

use block2::RcBlock;
use kui_core::gpu::{Globals, INSTANCE_ATTRIBUTES, INSTANCE_STRIDE, Instance, instance_of};
use kui_core::{DisplayList, QuadKind, atlas::GlyphAtlas};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSString;
use objc2_metal::*;
use std::mem::MaybeUninit;
use std::ptr::NonNull;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

type Device = ProtocolObject<dyn MTLDevice>;
type Command = ProtocolObject<dyn MTLCommandBuffer>;
type Texture = ProtocolObject<dyn MTLTexture>;

fn shader(dual: bool, plain: bool) -> (&'static str, &'static str, &'static str) {
    include!(concat!(env!("OUT_DIR"), "/quads_msl.rs"))
}

struct Pipeline {
    state: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    linear: Retained<ProtocolObject<dyn MTLSamplerState>>,
}

impl Pipeline {
    fn new(device: &Device, format: MTLPixelFormat, dual: bool, plain: bool) -> Option<Self> {
        let (source, vertex_name, fragment_name) = shader(dual, plain);
        let library = device
            .newLibraryWithSource_options_error(&NSString::from_str(source), None)
            .ok()?;
        let vertex_function = library.newFunctionWithName(&NSString::from_str(vertex_name))?;
        let fragment_function = library.newFunctionWithName(&NSString::from_str(fragment_name))?;
        let pipeline = MTLRenderPipelineDescriptor::new();
        pipeline.setVertexFunction(Some(&vertex_function));
        pipeline.setFragmentFunction(Some(&fragment_function));
        let vertex = MTLVertexDescriptor::new();
        // SAFETY: vertex stream 1 and attributes 0..=12 are valid Metal slots.
        let layout = unsafe { vertex.layouts().objectAtIndexedSubscript(1) };
        unsafe {
            layout.setStride(stride(plain));
            layout.setStepFunction(MTLVertexStepFunction::PerInstance);
            layout.setStepRate(1);
        }
        for (index, count, offset) in INSTANCE_ATTRIBUTES {
            if offset >= stride(plain) {
                continue;
            }
            let attr = unsafe { vertex.attributes().objectAtIndexedSubscript(index as usize) };
            unsafe {
                attr.setBufferIndex(1);
                attr.setOffset(offset);
            }
            attr.setFormat(if count == 2 {
                MTLVertexFormat::Float2
            } else {
                MTLVertexFormat::Float4
            });
        }
        pipeline.setVertexDescriptor(Some(&vertex));
        // SAFETY: the pipeline uses exactly one color attachment.
        let attachment = unsafe { pipeline.colorAttachments().objectAtIndexedSubscript(0) };
        attachment.setPixelFormat(format);
        attachment.setBlendingEnabled(true);
        attachment.setSourceRGBBlendFactor(if dual {
            MTLBlendFactor::One
        } else {
            MTLBlendFactor::SourceAlpha
        });
        attachment.setDestinationRGBBlendFactor(if dual {
            MTLBlendFactor::OneMinusSource1Color
        } else {
            MTLBlendFactor::OneMinusSourceAlpha
        });
        attachment.setSourceAlphaBlendFactor(MTLBlendFactor::One);
        attachment.setDestinationAlphaBlendFactor(if dual {
            MTLBlendFactor::OneMinusSource1Alpha
        } else {
            MTLBlendFactor::OneMinusSourceAlpha
        });
        let state = device
            .newRenderPipelineStateWithDescriptor_error(&pipeline)
            .ok()?;
        let sampler = MTLSamplerDescriptor::new();
        // The shader implements nearest filtering at texel centers with
        // the same linear sampler as the wgpu path.
        sampler.setMinFilter(MTLSamplerMinMagFilter::Linear);
        sampler.setMagFilter(MTLSamplerMinMagFilter::Linear);
        let linear = device.newSamplerStateWithDescriptor(&sampler)?;
        Some(Self { state, linear })
    }
}

// At most one working set per drawable. Avoid keeping copies of large
// pages in flight: wgpu can stage uploads for those instead.
const MAX_SLOTS: usize = 3;
const MAX_SHARED_SIDE: usize = 1024;
const OFFSET: usize = 256;
const _: () = assert!(size_of::<Globals>() <= OFFSET && size_of::<Instance>() == INSTANCE_STRIDE);

// The plain Metal vertex input ends just before the transform. Keep
// using the common packer so atlas, clip and kind encoding stay identical.
const PLAIN_STRIDE: usize = std::mem::offset_of!(Instance, xform);
fn stride(plain: bool) -> usize {
    if plain { PLAIN_STRIDE } else { INSTANCE_STRIDE }
}

// SAFETY: dst must be writable for count * N bytes, exclusively.
unsafe fn pack<const N: usize>(dl: &DisplayList, count: usize, dst: *mut u8) {
    // SAFETY: each record has byte alignment, initialized by the loop.
    let records =
        unsafe { std::slice::from_raw_parts_mut(dst.cast::<MaybeUninit<[u8; N]>>(), count) };
    let visible = dl
        .quads
        .iter()
        .filter(|q| count == dl.quads.len() || !dl.outside_viewport(q));
    for (dst, q) in records.iter_mut().zip(visible) {
        let instance = instance_of(q, &dl.clips, &dl.textures);
        dst.write(bytemuck::bytes_of(&instance)[..N].try_into().unwrap());
    }
}

struct Slot {
    buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    ready: Arc<AtomicBool>,
    completed: RcBlock<dyn Fn(NonNull<Command>)>,
}

impl Slot {
    fn new(buffer: Retained<ProtocolObject<dyn MTLBuffer>>, lost: Arc<AtomicBool>) -> Self {
        // One immutable completion block per slot. Its last action releases
        // the slot for reuse. Metal retains it even if the renderer exits.
        let ready = Arc::new(AtomicBool::new(true));
        let signal = ready.clone();
        let completed = RcBlock::new(move |cmd: NonNull<Command>| {
            // SAFETY: Metal supplies the completed command for this call.
            if unsafe { cmd.as_ref() }.status() == MTLCommandBufferStatus::Error {
                lost.store(true, Ordering::Release);
            }
            signal.store(true, Ordering::Release);
        });
        Self {
            buffer,
            ready,
            completed,
        }
    }
}

struct Page {
    texture: Retained<Texture>,
    height: usize,
    id: u64,
    epoch: u64,
    rev: u64,
}

/// Reusable command resources for one device and target format.
pub struct Encoder {
    dual: bool,
    lost: Arc<AtomicBool>,
    general: Option<Pipeline>,
    plain: Option<Pipeline>,
    slots: Vec<Slot>,
    page: Option<Page>,
}

// SAFETY: completion blocks capture only thread-safe atomic flags.
// The remaining fields are thread-independent Metal resources, never
// command encoders or CAMetalDrawables. Only exclusive access can encode
// or write, and completion flags fence all CPU writes against GPU reads.
unsafe impl Send for Encoder {}
unsafe impl Sync for Encoder {}

/// An eligible display list and its matching atlas, ready to encode.
pub struct Pass<'a> {
    submit: &'a mut Encoder,
    dl: &'a DisplayList,
    atlas: &'a GlyphAtlas,
    slot: usize,
    count: usize,
    plain: bool,
}

impl Encoder {
    /// Create an encoder for an Apple GPU with shared texture support.
    /// Set `dual` when the device and target support dual-source blending.
    /// A failed command sets `lost`, allowing the caller to reopen the device.
    pub fn new(device: &Device, dual: bool, lost: Arc<AtomicBool>) -> Option<Self> {
        // Mappable buffers alone do not imply shared texture support.
        if !objc2::available!(macos = 10.15)
            || !device.supportsFamily(MTLGPUFamily::Apple1)
            || !device.hasUnifiedMemory()
        {
            return None;
        }
        Some(Self::empty(dual, lost))
    }

    fn empty(dual: bool, lost: Arc<AtomicBool>) -> Self {
        Self {
            dual,
            lost,
            general: None,
            plain: None,
            slots: Vec::new(),
            page: None,
        }
    }

    /// Decide all temporary fallback conditions before creating a command
    /// buffer. A large page or a busy GPU only rules out this frame.
    pub fn pass<'a>(&'a mut self, dl: &'a DisplayList, atlas: &'a GlyphAtlas) -> Option<Pass<'a>> {
        if atlas.size as usize > MAX_SHARED_SIDE {
            return None;
        }
        let slot = self
            .slots
            .iter()
            .position(|s| s.ready.load(Ordering::Acquire))
            .unwrap_or(self.slots.len());
        if slot == MAX_SLOTS {
            return None;
        }
        if !dl.dropped_textures.is_empty()
            || !dl.dropped_fragments.is_empty()
            || !dl.textures.is_empty()
            || !dl.fragments.is_empty()
            || !dl.sprite_draws.is_empty()
        {
            return None;
        }
        // Omitting unused interpolants avoids a 4 MiB allocation on M3.
        let none = kui_core::display::Clip::NONE;
        let scaled = none.inner.scaled(dl.scale);
        let mut plain = dl.clips.iter().all(|clip| {
            !clip.turned()
                && (clip.inner == none.inner || clip.inner == scaled)
                && clip.inner_radius == none.inner_radius
        });
        let mut count = dl.quads.len();
        for q in &dl.quads {
            match q.kind {
                QuadKind::Solid if dl.outside_viewport(q) => count -= 1,
                QuadKind::Solid => plain &= q.border_w <= 0.,
                QuadKind::GlyphMask
                | QuadKind::GlyphColor
                | QuadKind::GlyphSubpixel
                | QuadKind::Image => {
                    // Replayed or host-supplied pages can have pixels but
                    // no shelf metadata. A short mirror would clamp those
                    // samples to its last row. Use the full wgpu page.
                    if atlas.size == kui_core::atlas::ATLAS_SIZE
                        && q.uv[1].saturating_add(q.uv[3]) > atlas.occupied_rows()
                    {
                        return None;
                    }
                }
                QuadKind::Shadow | QuadKind::Segment => plain = false,
                _ => return None,
            }
        }
        Some(Pass {
            submit: self,
            dl,
            atlas,
            slot,
            count,
            plain,
        })
    }

    /// Discard the atlas mirror when another renderer consumes its dirty
    /// rectangle. The next pass uploads all occupied rows again.
    pub fn reset(&mut self) {
        // In-flight command buffers retain their own references.
        self.page = None;
        self.slots
            .retain(|slot| !slot.ready.load(Ordering::Acquire));
    }

    fn sync_atlas(&mut self, device: &Device, atlas: &GlyphAtlas) -> Option<()> {
        let side = atlas.size as usize;
        if side == 0 || side > MAX_SHARED_SIDE || atlas.pixels.len() != side * side * 4 {
            return None;
        }
        // Keep the CPU shelf layout intact. The first atlas often uses
        // only a few rows. Mirror those plus padding, rounded up so the UV
        // scale stays an exact power of two. A larger page already grew
        // to accommodate a busy working set, so upload it at full height.
        let height = if atlas.size == kui_core::atlas::ATLAS_SIZE {
            atlas.occupied_rows().max(16).next_power_of_two() as usize
        } else {
            side
        };
        if height > side {
            return None;
        }
        let same_page = self.page.as_ref().is_some_and(|p| {
            p.id == atlas.id()
                && p.epoch == atlas.epoch
                && p.texture.width() == side
                && p.height >= height
        });
        if same_page && !atlas.dirty && self.page.as_ref()?.rev == atlas.rev {
            return Some(());
        }
        // A CPU texture upload is not ordered on the command queue. Never
        // overwrite texels still sampled by an earlier frame.
        let reuse = same_page && self.slots.iter().all(|s| s.ready.load(Ordering::Acquire));
        let rect = if reuse { atlas.dirty_rect() } else { None };
        if !reuse {
            let desc = MTLTextureDescriptor::new();
            // SAFETY: dimensions checked against the atlas limit above.
            unsafe {
                desc.setWidth(side);
                desc.setHeight(height);
            }
            desc.setPixelFormat(MTLPixelFormat::RGBA8Unorm);
            desc.setStorageMode(MTLStorageMode::Shared);
            desc.setUsage(MTLTextureUsage::ShaderRead);
            self.page = Some(Page {
                texture: device.newTextureWithDescriptor(&desc)?,
                height,
                id: atlas.id(),
                epoch: atlas.epoch,
                rev: atlas.rev,
            });
        }
        let page = self.page.as_mut()?;
        let [x, y, w, h] = rect
            .unwrap_or([0, 0, atlas.size, page.height as u32])
            .map(|v| v as usize);
        if w == 0 || h == 0 || x + w > side || y + h > page.height {
            return None;
        }
        let bytes = NonNull::from(atlas.pixels.get((y * side + x) * 4)?).cast();
        // SAFETY: checked 4-byte RGBA page and bounds above. Metal reads
        // these rows synchronously into a shared, CPU-writable texture.
        unsafe {
            page.texture
                .replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                    MTLRegion {
                        origin: MTLOrigin { x, y, z: 0 },
                        size: MTLSize {
                            width: w,
                            height: h,
                            depth: 1,
                        },
                    },
                    0,
                    bytes,
                    side * 4,
                );
        }
        page.rev = atlas.rev;
        Some(())
    }
}

impl Pass<'_> {
    /// Encode without committing the command. On success the caller must
    /// commit it and acknowledge the upload with `GlyphAtlas::mark_uploaded`.
    /// On failure discard this encoder and fall back to another renderer.
    ///
    /// # Safety
    /// Use a fresh command buffer that retains its resources and a writable,
    /// single-sample 2D color target. Both must belong to the device passed
    /// to [`Encoder::new`]. Keep the pixel format fixed for this encoder.
    pub unsafe fn encode(
        self,
        command: &Command,
        target: &Texture,
        clear: MTLClearColor,
    ) -> Option<()> {
        let Pass {
            submit,
            dl,
            atlas,
            slot,
            count,
            plain,
        } = self;
        let device = target.device();
        let size = count.checked_mul(stride(plain))?.checked_add(OFFSET)?;
        if size > isize::MAX as usize {
            return None;
        }
        submit.sync_atlas(&device, atlas)?;
        let variant = if plain {
            &mut submit.plain
        } else {
            &mut submit.general
        };
        if variant.is_none() {
            *variant = Some(Pipeline::new(
                &device,
                target.pixelFormat(),
                submit.dual,
                plain,
            )?);
        }
        let pipeline = variant.as_ref()?;
        let page = submit.page.as_ref()?;
        let capacity = submit.slots.get(slot).map_or(0, |s| s.buffer.length());
        if capacity < size || (capacity > 1024 * 1024 && size < capacity / 4) {
            let length = size.next_multiple_of(4096);
            if length > device.maxBufferLength() {
                return None;
            }
            let buffer = device
                .newBufferWithLength_options(length, MTLResourceOptions::StorageModeShared)?;
            let fresh = Slot::new(buffer, submit.lost.clone());
            if slot == submit.slots.len() {
                submit.slots.push(fresh);
            } else {
                submit.slots[slot] = fresh;
            }
        }
        let slot = &submit.slots[slot];
        let globals = Globals {
            viewport: [dl.viewport.w.max(1.), dl.viewport.h.max(1.)],
            atlas_size: [atlas.size as f32, page.height as f32],
            time: dl.time,
            scale: dl.scale,
            _pad: [0.; 2],
        };
        let ptr = slot.buffer.contents().cast::<u8>().as_ptr();
        // SAFETY: shared allocation of at least size bytes, not in use by
        // any earlier command. Globals fit the header, instances follow.
        unsafe {
            ptr.cast::<Globals>().write_unaligned(globals);
            if plain {
                pack::<PLAIN_STRIDE>(dl, count, ptr.add(OFFSET));
            } else {
                pack::<INSTANCE_STRIDE>(dl, count, ptr.add(OFFSET));
            }
        }
        let pass = MTLRenderPassDescriptor::new();
        // SAFETY: as in the pipeline, there is one attachment.
        let color = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        color.setTexture(Some(target));
        color.setLoadAction(MTLLoadAction::Clear);
        color.setStoreAction(MTLStoreAction::Store);
        color.setClearColor(clear);
        let encoder = command.renderCommandEncoderWithDescriptor(&pass)?;
        if count != 0 {
            encoder.setRenderPipelineState(&pipeline.state);
            // SAFETY: indices correspond to the validated shader layout.
            // The draw reads exactly the instances and globals written above.
            unsafe {
                encoder.setVertexBuffer_offset_atIndex(Some(&slot.buffer), 0, 0);
                encoder.setVertexBuffer_offset_atIndex(Some(&slot.buffer), OFFSET, 1);
                encoder.setFragmentBuffer_offset_atIndex(Some(&slot.buffer), 0, 0);
                encoder.setFragmentTexture_atIndex(Some(&page.texture), 0);
                encoder.setFragmentSamplerState_atIndex(Some(&pipeline.linear), 0);
                encoder.drawPrimitives_vertexStart_vertexCount_instanceCount(
                    MTLPrimitiveType::Triangle,
                    0,
                    6,
                    count,
                );
            }
        }
        encoder.endEncoding();
        slot.ready.store(false, Ordering::Release);
        // SAFETY: Metal copies the block. Its only captures are shared
        // atomics that outlive the command, including on renderer drop.
        unsafe { command.addCompletedHandler(RcBlock::as_ptr(&slot.completed)) };
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kui_core::{Core, Size, TextStyle};

    #[test]
    fn a_large_atlas_only_disqualifies_its_own_frame() {
        let mut submit = Encoder::empty(false, Default::default());
        let dl = DisplayList::default();
        let mut atlas = GlyphAtlas::new();
        let initial = atlas.size;
        atlas.size = MAX_SHARED_SIDE as u32 + 1;
        assert!(submit.pass(&dl, &atlas).is_none());
        atlas.size = initial;
        assert!(submit.pass(&dl, &atlas).is_some());
    }

    #[test]
    fn a_replayed_atlas_without_shelf_metadata_uses_the_full_page() {
        let mut submit = Encoder::empty(false, Default::default());
        let mut core = Core::new();
        let mut ui = core.frame(Size::new(100., 100.), 1.);
        ui.text("A", TextStyle::new(20.));
        ui.finish();
        let (dl, atlas) = core.output();
        assert!(submit.pass(dl, atlas).is_some());
        let mut replay = GlyphAtlas::with_size(atlas.size);
        replay.pixels.clone_from(&atlas.pixels);
        replay.dirty = true;
        replay.rev = 1;
        assert_eq!(replay.occupied_rows(), 0);
        assert!(submit.pass(dl, &replay).is_none());
    }

    #[test]
    fn offscreen_rows_do_not_reserve_instance_space() {
        use kui_core::{Color, NodeSpec};
        let mut submit = Encoder::empty(false, Default::default());
        let mut core = Core::new();
        let mut ui = core.frame(Size::new(300., 100.), 1.);
        ui.configure_root(NodeSpec::column().fill());
        for i in 0..10_000 {
            ui.leaf_indexed(
                i,
                NodeSpec::row()
                    .size(8., 1.)
                    .bg(Color::WHITE)
                    .on_click("hit"),
            );
        }
        ui.finish();
        let (dl, atlas) = core.output();
        assert_eq!(dl.quads.len(), 10_000);
        assert_eq!(submit.pass(dl, atlas).unwrap().count, 100);
        let (dl, atlas) = core.output_for_surface(Size::new(300., 180.));
        assert_eq!(submit.pass(dl, atlas).unwrap().count, 180);
    }

    #[test]
    fn compact_records_require_identity_and_no_inner_clip() {
        let mut dl = DisplayList::default();
        let mut submit = Encoder::empty(false, Default::default());
        let atlas = GlyphAtlas::new();
        let none = kui_core::display::Clip::NONE;
        dl.clips.push(none);
        assert!(submit.pass(&dl, &atlas).unwrap().plain);
        dl.clips[0].transform.sx = 2.;
        assert!(!submit.pass(&dl, &atlas).unwrap().plain);
        dl.clips[0] = none;
        dl.clips[0].transform.angle = 0.25;
        assert!(!submit.pass(&dl, &atlas).unwrap().plain);
        dl.clips[0] = none;
        dl.clips[0].inner = kui_core::Rect::new(1., 2., 12., 14.);
        assert!(!submit.pass(&dl, &atlas).unwrap().plain);
        dl.clips[0] = none;
        dl.clips[0].inner_radius = [4.; 4];
        assert!(!submit.pass(&dl, &atlas).unwrap().plain);
    }

    #[test]
    fn atlas_growth_and_in_flight_uploads() {
        let required = std::env::var("KUI_REQUIRE_GPU").unwrap_or_default();
        let Some(device) = MTLCreateSystemDefaultDevice() else {
            assert!(required.is_empty(), "required GPU {required} unavailable");
            eprintln!("skipped Metal test, no default device");
            return;
        };
        let name = device.name().to_string();
        assert!(
            required == "1" || name.contains(&required),
            "required GPU {required}, found {name}"
        );
        let Some(mut submit) = Encoder::new(&device, false, Default::default()) else {
            eprintln!("skipped direct encoding on {name}");
            return;
        };
        let queue = device.newCommandQueue().unwrap();
        let desc = MTLTextureDescriptor::new();
        const WIDTH: usize = 320;
        const HEIGHT: usize = 128;
        // SAFETY: small nonzero test dimensions.
        unsafe {
            desc.setWidth(WIDTH);
            desc.setHeight(HEIGHT);
        }
        desc.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        desc.setUsage(MTLTextureUsage::RenderTarget);
        desc.setStorageMode(MTLStorageMode::Shared);
        let target = device.newTextureWithDescriptor(&desc).unwrap();
        // Growing into a previously absent shelf needs a full upload,
        // even if another consumer cleared the dirty rectangle.
        let mut mirror = Encoder::empty(false, Default::default());
        let mut sheet = GlyphAtlas::new();
        sheet.get_or_insert_path(1, 8, 8, || vec![127; 64]).unwrap();
        mirror.sync_atlas(&device, &sheet).unwrap();
        let initial = mirror.page.as_ref().unwrap();
        assert_eq!(initial.height, 16);
        assert_eq!(initial.texture.height(), initial.height);
        let first = initial.texture.clone();
        sheet.mark_uploaded();
        sheet
            .get_or_insert_path(2, 32, 64, || vec![255; 2048])
            .unwrap();
        sheet.mark_uploaded();
        mirror.sync_atlas(&device, &sheet).unwrap();
        let grown = mirror.page.as_ref().unwrap();
        assert_eq!(grown.height, 128);
        assert_eq!(grown.texture.height(), grown.height);
        assert_ne!(Retained::as_ptr(&first), Retained::as_ptr(&grown.texture));
        let mut core = Core::new();
        let mut ui = core.frame(Size::new(160., 64.), 2.);
        ui.text("atlas", TextStyle::new(13.));
        ui.finish();
        submit.sync_atlas(&device, &core.atlas).unwrap();
        core.atlas.mark_uploaded();
        // Hold the encoded commands so the GPU can't make a slot ready
        // before the next atlas edit. Each edit needs a private page.
        let mut pending = Vec::new();
        for i in 0..=MAX_SLOTS {
            let (dl, atlas) = core.output();
            atlas
                .get_or_insert_path(i as u64, 1, 1, || vec![128])
                .unwrap();
            let old_page = submit.page.as_ref().unwrap().texture.clone();
            let command = queue.commandBuffer().unwrap();
            if i == MAX_SLOTS {
                assert!(
                    submit.pass(dl, atlas).is_none(),
                    "busy frame needs a fallback"
                );
            } else {
                let pass = submit.pass(dl, atlas).unwrap();
                let clear = MTLClearColor {
                    red: 0.,
                    green: 0.,
                    blue: 0.,
                    alpha: 1.,
                };
                // SAFETY: fresh retaining commands, one queue and device,
                // with a private test target used only on that queue.
                unsafe { pass.encode(&command, &target, clear) }.unwrap();
                if i > 0 {
                    assert_ne!(
                        Retained::as_ptr(&old_page),
                        Retained::as_ptr(&submit.page.as_ref().unwrap().texture)
                    );
                }
                atlas.mark_uploaded();
                pending.push(command);
            }
        }
        assert_eq!(submit.slots.len(), MAX_SLOTS);
        for command in pending {
            command.commit();
            command.waitUntilCompleted();
            assert!(command.error().is_none());
        }
        let (dl, atlas) = core.output();
        assert!(
            submit.pass(dl, atlas).is_some(),
            "slots reusable after completion"
        );
        submit.reset();
        assert!(submit.page.is_none());
        assert!(submit.slots.is_empty());
        submit.sync_atlas(&device, atlas).unwrap();
        assert_eq!(submit.page.as_ref().unwrap().rev, atlas.rev);
    }
}
