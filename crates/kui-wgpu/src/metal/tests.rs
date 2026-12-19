use super::*;
use kui_core::{Color, Core, NodeSpec, Size, TextStyle};
use objc2_metal::*;
use std::ptr::NonNull;

#[test]
fn metal_single_pass_matches_wgpu_after_atlas_edits() {
    let required = std::env::var("KUI_REQUIRE_GPU").unwrap_or_default();
    let gpu = match pollster::block_on(Gpu::windowless()) {
        Ok(gpu) => gpu,
        Err(e) => {
            assert!(
                required.is_empty(),
                "required GPU {required} unavailable: {e}"
            );
            eprintln!("skipped Metal parity test, no adapter ({e})");
            return;
        }
    };
    let name = gpu.adapter().get_info().name;
    assert!(
        required == "1" || name.contains(&required),
        "required GPU {required}, found {name}"
    );
    let Some(mut submit) = encoder(&gpu) else {
        assert!(required.is_empty(), "direct encoding unavailable on {name}");
        eprintln!("skipped direct encoding on {name}");
        return;
    };
    // SAFETY: retain Metal objects while the corresponding HAL guards are held.
    let device = unsafe { gpu.device().as_hal::<wgpu::hal::api::Metal>() }
        .unwrap()
        .raw_device()
        .clone();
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
    let mut reference = Renderer::windowless(&gpu, wgpu::TextureFormat::Bgra8Unorm).unwrap();
    let mut fallback = Renderer::windowless(&gpu, wgpu::TextureFormat::Bgra8Unorm).unwrap();
    let mut core = Core::new();
    // Each switch follows a font change consumed by just one renderer.
    // The next renderer sees only a disjoint one-pixel edit in the dirty
    // rect. A stale mirror will lose the text in either direction.
    for (i, (text, size, use_wgpu)) in [
        ("alpha", 13., false),
        ("beta! 0123456789", 13., false),
        ("beta! 0123456789", 13., false),
        ("charlie", 13., false),
        ("delta", 13., false),
        ("delta", 15., true),
        ("delta", 15., false),
        ("delta", 17., false),
        ("delta", 17., true),
    ]
    .into_iter()
    .enumerate()
    {
        if i == 3 {
            core.set_subpixel_text(gpu.dual_source());
        }
        if i == 4 {
            core.atlas = GlyphAtlas::with_size(512);
            reference.clear_color = wgpu::Color::TRANSPARENT;
        }
        let mut ui = core.frame(Size::new(WIDTH as f32 / 2., HEIGHT as f32 / 2.), 2.);
        ui.with(
            NodeSpec::column()
                .size(155., 53.)
                .bg(Color::hex(0x193087ba))
                .radius(5.)
                .border(if i % 2 == 0 { 0. } else { 1. }, Color::hex(0x4567a8ff)),
            |ui| {
                ui.text(text, TextStyle::new(size).color(Color::hex(0xff6080ff)));
            },
        );
        ui.finish();
        let (dl, atlas) = core.output();

        assert!(
            dl.quads
                .iter()
                .any(|q| matches!(q.kind, QuadKind::GlyphMask | QuadKind::GlyphSubpixel))
        );
        if matches!(i, 5 | 7) {
            assert!(atlas.dirty);
        }
        if matches!(i, 6 | 8) {
            assert!(!atlas.dirty);
            atlas
                .get_or_insert_path(i as u64, 1, 1, || vec![255])
                .unwrap();
            let [_, _, w, h] = atlas.dirty_rect().unwrap();
            assert_eq!((w, h), (1, 1));
        }
        let expected = reference.capture(dl, atlas).unwrap().rgba;
        if use_wgpu {
            fallback.clear_color = reference.clear_color;
            fallback.metal_encoder = Some(submit);
            fallback.sync_atlas(atlas, true);
            atlas.mark_uploaded();
            submit = fallback.metal_encoder.take().unwrap();
            assert!(
                fallback.capture(dl, atlas).unwrap().rgba == expected,
                "fallback frame {i}"
            );
            continue;
        }
        let command = unsafe { gpu.queue().as_hal::<wgpu::hal::api::Metal>() }
            .unwrap()
            .as_raw()
            .commandBuffer()
            .unwrap();
        let pass = submit.pass(dl, atlas).unwrap();
        // SAFETY: fresh retaining command and exclusive shared color
        // target on the same device. Each read waits for completion.
        unsafe { pass.encode(&command, &target, clear_color(reference.clear_color)) }.unwrap();
        command.commit();
        command.waitUntilCompleted();
        assert!(command.error().is_none(), "{:?}", command.error());
        let mut got = vec![0u8; WIDTH * HEIGHT * 4];
        // SAFETY: completed GPU writes, shared texture, full-size destination.
        unsafe {
            target.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::new(got.as_mut_ptr().cast()).unwrap(),
                WIDTH * 4,
                MTLRegion {
                    origin: MTLOrigin { x: 0, y: 0, z: 0 },
                    size: MTLSize {
                        width: WIDTH,
                        height: HEIGHT,
                        depth: 1,
                    },
                },
                0,
            )
        };
        straighten(&mut got, true);
        let differences = got.iter().zip(&expected).filter(|(a, b)| a != b).count();
        assert_eq!(differences, 0, "frame {i}");
        fallback.finish_metal_upload(atlas);
    }
    let mut ui = core.frame(Size::new(32., 32.), 1.);
    ui.leaf(NodeSpec::column().size(16., 16.).backdrop_blur(3.));
    ui.finish();
    let (dl, atlas) = core.output();
    assert!(submit.pass(dl, atlas).is_none());
}
