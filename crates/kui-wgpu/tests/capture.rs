//! A frame drawn with no window (backlog C55): a windowless renderer on a
//! windowless device reads back what a window would show, and draws into
//! a texture a host owns. On the machine's GPU; skipped, saying so, where
//! there is no adapter.

#[path = "../../kui-core/tests/support/mod.rs"]
mod font_fixture;

use kui_core::{Color, Core, NodeSpec, Size, TextStyle};
use kui_wgpu::{Gpu, RenderError, Renderer, wgpu};

// Opt-in F244 diagnostics. The single-test process brackets the calls
// individually, so loader warnings can be attributed despite parallel load.
fn stage(call: &str) {
    if std::env::var_os("KUI_CAPTURE_DIAGNOSTIC").is_some() {
        eprintln!(
            "[F244] {} {call}",
            std::thread::current().name().unwrap_or("?")
        );
    }
}

fn gpu() -> Option<Gpu> {
    stage("Gpu::windowless");
    match pollster::block_on(Gpu::windowless()) {
        Ok(g) => {
            required(g.adapter());
            Some(g)
        }
        Err(e) => {
            skip(&format!("no adapter ({e})"));
            None
        }
    }
}

/// What `KUI_REQUIRE_GPU` asks of the adapter a test found: a name
/// containing its value, unless that is `1`.
fn required(adapter: &wgpu::Adapter) {
    let info = adapter.get_info();
    if let Ok(expected) = std::env::var("KUI_CAPTURE_DIAGNOSTIC") {
        eprintln!(
            "[F244] adapter={:04x}:{:04x} {info:?}",
            info.vendor, info.device
        );
        assert_eq!(format!("{:?}", info.backend).to_ascii_lowercase(), expected);
        assert_ne!(info.device_type, wgpu::DeviceType::Cpu);
    }
    let name = info.name;
    if let Ok(want) = std::env::var("KUI_REQUIRE_GPU")
        && !want.is_empty()
        && want != "1"
    {
        assert!(
            name.contains(&want),
            "KUI_REQUIRE_GPU={want}, but the adapter is {name}"
        );
    }
}

/// A skip, saying why, or a failure where `KUI_REQUIRE_GPU` is set.
fn skip(why: &str) {
    if std::env::var_os("KUI_REQUIRE_GPU").is_some_and(|v| !v.is_empty()) {
        panic!("KUI_REQUIRE_GPU is set, but {why}");
    }
    eprintln!("skipped: {why}");
}

/// A 40x30 frame at scale 2: a blue root padded 5, a red 10x10 box in
/// its corner, and a word, so the atlas has something on it.
fn frame(core: &mut Core) {
    let mut ui = core.frame(Size::new(40.0, 30.0), 2.0);
    ui.configure_root(
        NodeSpec::column()
            .fill()
            .pad(5.0)
            .bg(Color::hex(0x0000ffff)),
    );
    ui.leaf_keyed(
        "red",
        NodeSpec::column()
            .size(10.0, 10.0)
            .bg(Color::hex(0xff0000ff)),
    );
    ui.text("Hi", TextStyle::new(8.0));
    ui.finish();
}

fn at(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let o = ((y * width + x) * 4) as usize;
    rgba[o..o + 4].try_into().unwrap()
}

#[test]
fn a_capture_is_the_frame_in_physical_px_as_rgba() {
    let Some(gpu) = gpu() else { return };
    let mut core = Core::new();
    core.set_subpixel_text(gpu.dual_source());
    frame(&mut core);
    for format in [
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureFormat::Bgra8Unorm,
    ] {
        let mut r = Renderer::windowless(&gpu, format).expect("a renderer");
        let (dl, atlas) = core.output();
        let c = r.capture(dl, atlas).expect("a capture");
        assert_eq!((c.width, c.height), (80, 60), "{format:?}: 40x30 at 2x");
        assert_eq!(c.rgba.len(), 80 * 60 * 4);
        // The box is (10, 10)..(30, 30) in physical px, the root around it.
        assert_eq!(
            at(&c.rgba, 80, 20, 20),
            [255, 0, 0, 255],
            "{format:?}: red, as RGBA"
        );
        assert_eq!(
            at(&c.rgba, 80, 70, 55),
            [0, 0, 255, 255],
            "{format:?}: the root's blue"
        );
    }
}

#[test]
fn a_translucent_frame_comes_back_straight() {
    let Some(gpu) = gpu() else { return };
    let mut core = Core::new();
    let mut ui = core.frame(Size::new(20.0, 20.0), 1.0);
    ui.configure_root(NodeSpec::column().fill().bg(Color::hex(0xff000080)));
    ui.finish();
    let mut r = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).expect("a renderer");
    r.clear_color = wgpu::Color::TRANSPARENT;
    let (dl, atlas) = core.output();
    let c = r.capture(dl, atlas).expect("a capture");
    let [red, g, b, a] = at(&c.rgba, 20, 10, 10);
    assert!((127..=129).contains(&a), "half alpha: {a}");
    assert!(
        red >= 253 && g == 0 && b == 0,
        "full red, not premultiplied: {red} {g} {b}"
    );
}

/// The windowless renderer beside a window's must not take the atlas's
/// changes from it: a capture leaves `dirty` as it found it, and draws
/// the glyphs anyway.
#[test]
fn a_capture_leaves_the_atlas_dirty_for_the_core_s_own_renderer() {
    let Some(gpu) = gpu() else { return };
    let mut core = Core::new();
    frame(&mut core);
    let (dl, atlas) = core.output();
    assert!(atlas.dirty, "the first frame rasterized a word");
    let mut r = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).expect("a renderer");
    r.capture(dl, atlas).expect("a capture");
    assert!(atlas.dirty, "still the window renderer's to upload");
}

/// A host's texture: drawn into, nothing presented, the atlas taken as
/// the core's own renderer takes it.
#[test]
fn render_to_draws_into_the_host_s_texture() {
    let Some(gpu) = gpu() else { return };
    let mut core = Core::new();
    frame(&mut core);
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut r = Renderer::windowless(&gpu, format).expect("a renderer");
    let device = gpu.device();
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("host"),
        size: wgpu::Extent3d {
            width: 80,
            height: 60,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let (dl, atlas) = core.output();
    r.render_to(dl, atlas, &target).expect("drawn");
    assert!(!atlas.dirty, "uploaded and cleared, as render does");

    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 512 * 60,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(512),
                rows_per_image: Some(60),
            },
        },
        target.size(),
    );
    gpu.queue().submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
    let data = buf.slice(..).get_mapped_range().expect("mapped");
    let px = |x: usize, y: usize| &data[y * 512 + x * 4..y * 512 + x * 4 + 4];
    assert_eq!(px(20, 20), [255, 0, 0, 255]);
    assert_eq!(px(70, 55), [0, 0, 255, 255]);
    drop(data);

    // Another format is refused, not drawn into.
    let other = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("bgra"),
        format: wgpu::TextureFormat::Bgra8Unorm,
        ..target_desc(80, 60)
    });
    let (dl, atlas) = core.output();
    assert!(matches!(
        r.render_to(dl, atlas, &other),
        Err(RenderError::Validation)
    ));
}

/// A host pass keeps what was already in the target, and its commands submit
/// through the renderer's mapped-frame lifecycle.
#[test]
fn render_into_loads_the_host_s_existing_pass() {
    let Some(gpu) = gpu() else { return };
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut r = Renderer::windowless(&gpu, format).expect("a renderer");
    use wgpu::{
        Color as C,
        LoadOp::{Clear, Load},
    };
    for (blur, width, host, load, expected) in [
        (0., 80, C::GREEN, Load, [0, 255, 0, 255]),
        (4., 80, C::GREEN, Load, [0, 255, 0, 255]),
        (4., 80, C::BLUE, Load, [0, 0, 255, 255]),
        (4., 96, C::GREEN, Load, [0, 255, 0, 255]),
        (4., 96, C::GREEN, Clear(C::BLUE), [0, 0, 255, 255]),
    ] {
        let mut core = Core::new();
        let mut ui = core.frame(Size::new(width as f32 / 2., 30.0), 2.0);
        ui.leaf_keyed(
            "red",
            NodeSpec::column()
                .size(10.0, 10.0)
                .backdrop_blur(blur)
                .bg(Color::hex(0xff0000ff)),
        );
        ui.text("Hi", TextStyle::new(8.0));
        ui.finish();
        let device = gpu.device();
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("host pass"),
            size: wgpu::Extent3d {
                width,
                height: 60,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = device.create_command_encoder(&Default::default());
        let host_pass = wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: Clear(host),
                store: wgpu::StoreOp::Store,
            },
        };
        drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("host world"),
            color_attachments: &[Some(host_pass)],
            ..Default::default()
        }));
        let (dl, atlas) = core.output();
        r.render_into(dl, atlas, &mut enc, &view, load)
            .expect("drawn into the host pass");
        r.submit(enc.finish());
        assert!(!atlas.dirty, "uploaded and cleared, as render_to does");

        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 512 * 60,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(512),
                    rows_per_image: Some(60),
                },
            },
            target.size(),
        );
        gpu.queue().submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        let data = buf.slice(..).get_mapped_range().expect("mapped");
        let px = |x: usize, y: usize| &data[y * 512 + x * 4..y * 512 + x * 4 + 4];
        assert_eq!(
            px(width as usize - 1, 59),
            expected,
            "the load operation applies to the host pass"
        );
        assert_eq!(px(10, 10), [255, 0, 0, 255]);
        assert_eq!(px(70, 55), expected, "and outside kui's box");
    }
}

#[test]
fn host_recording_owns_its_frame_until_submission_or_discard() {
    let Some(gpu) = gpu() else { return };
    let device = gpu.device();
    let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
    let target = device.create_texture(&wgpu::TextureDescriptor {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        ..target_desc(8, 8)
    });
    let other = device.create_texture(&target_desc(8, 8));
    let view = target.create_view(&Default::default());
    let load = wgpu::LoadOp::Clear(wgpu::Color::BLACK);
    let mut core = Core::new();
    let id = core.resources.add_image(1, 1, vec![255; 4]);
    let draw = |core: &mut Core, pixel: [u8; 4]| {
        assert!(core.update_image(id, 1, 1, pixel.to_vec()));
        let mut ui = core.frame(Size::new(8., 8.), 1.);
        ui.image(id, NodeSpec::column().size(8., 8.));
        ui.finish();
    };
    draw(&mut core, [255, 0, 0, 255]);
    let mut enc = device.create_command_encoder(&Default::default());
    let (dl, atlas) = core.output();
    renderer
        .render_into(dl, atlas, &mut enc, &view, load)
        .unwrap();
    draw(&mut core, [0, 0, 255, 255]);
    let (dl, atlas) = core.output();
    atlas.dirty = true;
    let second = other.create_view(&Default::default());
    assert!(matches!(
        renderer.render_into(dl, atlas, &mut enc, &second, load),
        Err(RenderError::Validation)
    ));
    assert!(renderer.render_to(dl, atlas, &other).is_err());
    assert!(renderer.capture_begin(dl, atlas).is_err());
    assert!(renderer.render(dl, atlas).is_err());
    assert!(atlas.dirty);
    // Shared textures must also survive another window submitting the
    // newer revision while the host is still recording the old one.
    let mut peer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
    assert_eq!(peer.capture(dl, atlas).unwrap().rgba[..4], [0, 0, 255, 255]);
    assert_eq!(
        submit_row(device, &mut renderer, enc, &target, 1),
        [255, 0, 0, 255]
    );

    let mut abandoned = device.create_command_encoder(&Default::default());
    renderer
        .render_into(dl, atlas, &mut abandoned, &second, load)
        .unwrap();
    drop(abandoned);
    renderer.discard_recording();
    assert_eq!(
        renderer.capture(dl, atlas).unwrap().rgba[..4],
        [0, 0, 255, 255]
    );
}

fn submit_row(
    device: &wgpu::Device,
    renderer: &mut Renderer,
    mut enc: wgpu::CommandEncoder,
    target: &wgpu::Texture,
    width: u32,
) -> Vec<u8> {
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(width) * 4,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: Default::default(),
        },
        wgpu::Extent3d {
            width,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    renderer.submit(enc.finish());
    buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    buf.slice(..).get_mapped_range().unwrap().to_vec()
}

#[test]
fn an_unsubmitted_frame_keeps_its_atlas_texel_and_ground_crop() {
    use kui_core::{Clip, DisplayList, Quad, QuadKind, Rect, atlas::GlyphAtlas};
    let Some(gpu) = gpu() else { return };
    let device = gpu.device();
    let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
    let target = device.create_texture(&wgpu::TextureDescriptor {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        ..target_desc(2, 1)
    });
    let view = target.create_view(&Default::default());
    let mut dl = DisplayList {
        viewport: Size::new(2., 1.),
        scale: 1.,
        clips: vec![Clip::NONE],
        ..Default::default()
    };
    dl.quads.push(Quad {
        rect: Rect::new(0., 0., 1., 1.),
        color: Color::WHITE,
        border_color: Color::TRANSPARENT,
        radius: [0.; 4],
        border_w: 1.,
        blur: 0.,
        kind: QuadKind::Image,
        clip: 0,
        uv: [0, 0, 1, 1],
    });
    let red = [255, 0, 0, 255];
    let blue = [0, 0, 255, 255];
    let mut atlas = GlyphAtlas::with_size(8);
    atlas.clear();
    atlas.pixels[..4].copy_from_slice(&red);
    renderer.set_ground(&[blue, red].concat(), 2, 1);
    renderer.set_ground_uv([0.25, 0.5, 0.25, 0.5]);
    let mut enc = device.create_command_encoder(&Default::default());
    renderer
        .render_into(
            &dl,
            &mut atlas,
            &mut enc,
            &view,
            wgpu::LoadOp::Clear(wgpu::Color::BLACK),
        )
        .unwrap();
    atlas.clear();
    atlas.pixels[..4].copy_from_slice(&blue);
    renderer.set_ground_uv([0.75, 0.5, 0.75, 0.5]);
    assert!(matches!(
        renderer.capture_begin(&dl, &atlas),
        Err(RenderError::Validation)
    ));
    assert_eq!(
        submit_row(device, &mut renderer, enc, &target, 2),
        [red, blue].concat()
    );
    assert_eq!(
        renderer.capture(&dl, &atlas).unwrap().rgba,
        [blue, red].concat()
    );
}

#[test]
fn offscreen_solids_preserve_scrolled_selection_floats_and_shadows() {
    use kui_core::{Align, DisplayList, FloatConfig, Quad, QuadKind, Rect, Vec2};
    let Some(gpu) = gpu() else { return };
    let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
    let mut core = Core::new();
    let build = |core: &mut Core| {
        let mut ui = core.frame(Size::new(96., 64.), 1.);
        let scope = ui.with_keyed(
            "list",
            NodeSpec::column().size(60., 40.).scroll_y().selectable(),
            |ui| {
                for _ in 0..6 {
                    ui.text("row", TextStyle::new(14.));
                }
                // The float escapes its parent's scroll clip. Its shadow reaches
                // back into the viewport from beyond the right edge.
                ui.leaf(
                    NodeSpec::row()
                        .size(8., 16.)
                        .bg(Color::WHITE)
                        .shadow_color(Color::WHITE)
                        .shadow_offset(-14., 0.)
                        .shadow_blur(2.)
                        .float(
                            FloatConfig::parent()
                                .escaping()
                                .inside(Align::Start, Align::Start)
                                .offset(98., 25.),
                        ),
                );
            },
        );
        ui.finish();
        scope
    };
    let scope = build(&mut core);
    core.set_scroll(scope, Vec2::new(0., 12.));
    assert!(core.select_all_in(scope));
    build(&mut core);
    assert!(core.scroll_offset(scope).y > 0.);
    assert!(core.selection_text().is_some());
    let (src, atlas) = core.drawn();
    assert!(src.quads.iter().any(|q| q.kind == QuadKind::Shadow));
    renderer.clear_color = wgpu::Color::TRANSPARENT;
    let expected = renderer.capture(src, atlas).unwrap();
    assert!((0..64).any(|y| at(&expected.rgba, 96, 87, y)[3] != 0));
    let hidden = Quad {
        kind: QuadKind::Solid,
        color: Color::WHITE,
        rect: Rect::new(-20., 0., 10., 10.),
        clip: 0,
        ..src.quads[0]
    };
    let dl = DisplayList {
        viewport: src.viewport,
        scale: src.scale,
        clips: src.clips.clone(),
        quads: src.quads.iter().flat_map(|&q| [hidden, q]).collect(),
        fragments: src.fragments.clone(),
        fragment_sources: src.fragment_sources.clone(),
        ..Default::default()
    };
    let actual = renderer.capture(&dl, atlas).unwrap();
    assert!(actual.rgba == expected.rgba);
}

#[test]
fn a_list_with_no_viewport_is_refused() {
    let Some(gpu) = gpu() else { return };
    let mut core = Core::new();
    let mut r = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).expect("a renderer");
    let (dl, atlas) = core.output();
    assert!(matches!(r.capture(dl, atlas), Err(RenderError::Validation)));
    // And a windowless renderer has nothing to present.
    assert!(matches!(r.render(dl, atlas), Err(RenderError::Skip)));
}

fn target_desc(width: u32, height: u32) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    }
}

/// A device the host opened itself, handed to kui whole: the renderer on
/// it draws into the host's texture.
#[test]
fn a_host_s_own_device_takes_a_windowless_renderer() {
    stage("Instance::new");
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    stage("request_adapter");
    let adapter =
        match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        {
            Ok(adapter) => adapter,
            Err(e) => {
                skip(&format!("no adapter ({e})"));
                return;
            }
        };
    required(&adapter);
    stage("request_device");
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("a device");
    stage("device ready");
    let gpu = Gpu::from_parts(instance, adapter, device.clone(), queue);
    assert!(
        !gpu.dual_source(),
        "the host enabled no dual-source blending"
    );
    let mut core = Core::new();
    frame(&mut core);
    let mut r = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).expect("a renderer");
    let (dl, atlas) = core.output();
    let c = r.capture(dl, atlas).expect("a capture");
    assert_eq!(at(&c.rgba, 80, 20, 20), [255, 0, 0, 255]);
    let target = device.create_texture(&target_desc(80, 60));
    let (dl, atlas) = core.output();
    r.render_to(dl, atlas, &target)
        .expect("into the host's texture");
}

/// One renderer shown several cores' atlases in turn — the process's
/// capture renderer is — uploads a page when it is another atlas, or the
/// same one changed, and only then: each capture is the frame a fresh
/// renderer draws.
#[test]
fn a_shared_capture_renderer_follows_each_core_s_atlas() {
    let Some(gpu) = gpu() else { return };
    let words = |core: &mut Core, text: &str| {
        let mut ui = core.frame(Size::new(120.0, 30.0), 2.0);
        ui.configure_root(NodeSpec::column().fill().bg(Color::hex(0xffffffff)));
        ui.text(text, TextStyle::new(14.0));
        ui.finish();
    };
    let fresh = |core: &mut Core| {
        let mut r = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
        let (dl, atlas) = core.output();
        r.capture(dl, atlas).unwrap().rgba
    };
    let mut shared = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
    let (mut a, mut b) = (Core::new(), Core::new());
    words(&mut a, "abc");
    words(&mut b, "xyz");
    for (core, what) in [(&mut a, "a"), (&mut b, "b")] {
        let (dl, atlas) = core.output();
        let got = shared.capture(dl, atlas).unwrap().rgba;
        assert!(
            got == fresh(core),
            "{what}: the shared renderer drew another atlas"
        );
    }
    // The same core, its page grown by new glyphs since the last capture.
    words(&mut a, "abc qrs");
    let (dl, atlas) = a.output();
    let got = shared.capture(dl, atlas).unwrap().rgba;
    assert!(
        got == fresh(&mut a),
        "the shared renderer kept a stale page"
    );
}

/// A word in a 60x20 frame at scale 2, for the partial upload below.
fn word(core: &mut Core, text: &str) {
    let mut ui = core.frame(Size::new(60.0, 20.0), 2.0);
    ui.configure_root(NodeSpec::column().fill().bg(Color::hex(0x000000ff)));
    ui.text(text, TextStyle::new(10.0).color(Color::WHITE));
    ui.finish();
}

/// The core's own renderer uploads only the atlas's dirty rect once it
/// holds the page (backlog F228): a glyph added on the second frame lands
/// in its texture exactly as a whole upload puts it in a fresh one.
#[test]
fn a_new_glyph_is_uploaded_as_its_rect_and_draws_as_a_whole_upload_does() {
    let Some(gpu) = gpu() else { return };
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let device = gpu.device();
    let target = device.create_texture(&wgpu::TextureDescriptor {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        ..target_desc(120, 40)
    });
    let mut core = font_fixture::fonts();
    let mut own = Renderer::windowless(&gpu, format).expect("a renderer");
    word(&mut core, "Hi");
    let (dl, atlas) = core.output();
    own.render_to(dl, atlas, &target).expect("drawn");
    let epoch = atlas.epoch;

    word(&mut core, "Hi WX");
    let (dl, atlas) = core.output();
    assert_eq!(atlas.epoch, epoch, "the same page, so a partial upload");
    let [_, _, w, h] = atlas.dirty_rect().expect("two new glyphs");
    assert!(
        w < atlas.size || h < atlas.size,
        "a rect, not the page: {w}x{h} of {}",
        atlas.size
    );
    own.render_to(dl, atlas, &target).expect("drawn");
    assert_eq!(atlas.dirty_rect(), None, "uploaded and cleared");

    // The owner's texture, current by `rev`, is not uploaded again here.
    let partial = own.capture(dl, atlas).expect("a capture");
    let mut fresh = Renderer::windowless(&gpu, format).expect("a renderer");
    let whole = fresh.capture(dl, atlas).expect("a capture");
    assert!(
        partial.rgba.iter().any(|&b| b != 0 && b != 255),
        "the word drew something"
    );
    assert!(
        partial.rgba == whole.rgba,
        "the partial upload drew what a whole one does"
    );
}

/// The frame can blend LCD channels separately. Intermediate RGBA pictures
/// must retain one coverage even inside nested opacity groups.
#[test]
fn opacity_groups_keep_lcd_text_gray_and_leave_frame_text_subpixel() {
    let Some(gpu) = gpu() else { return };
    if !gpu.dual_source() {
        eprintln!("no dual-source blending on this adapter");
        return;
    }
    let mut core = font_fixture::fonts();
    core.set_subpixel_text(true);
    core.set_opacity_groups(true);
    let mut ui = core.frame(Size::new(200.0, 120.0), 1.0);
    ui.configure_root(NodeSpec::column().fill().bg(Color::BLACK));
    for dim in [false, true, false] {
        let row = NodeSpec::column().size(200.0, 40.0).bg(Color::BLACK);
        let opacity = if dim { 0.7 } else { 1.0 };
        ui.with(row.opacity(opacity), |ui| {
            ui.with(NodeSpec::column().fill().opacity(opacity), |ui| {
                ui.text("Reading text", TextStyle::new(23.0).color(Color::WHITE));
            });
        });
    }
    ui.finish();
    let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
    let (dl, atlas) = core.output();
    assert!(
        dl.quads
            .iter()
            .filter(|q| q.kind == kui_core::QuadKind::GroupBegin)
            .count()
            >= 2
    );
    assert!(
        dl.quads
            .iter()
            .any(|q| q.kind == kui_core::QuadKind::GlyphSubpixel)
    );
    let capture = renderer.capture(dl, atlas).unwrap();
    for (row, band) in capture
        .rgba
        .as_chunks::<{ 200 * 40 * 4 }>()
        .0
        .iter()
        .enumerate()
    {
        assert!(
            band.as_chunks::<4>().0.iter().any(|p| p[0] > 10),
            "visible text in band {row}"
        );
        let colored = band
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0].abs_diff(p[1]) > 2 || p[1].abs_diff(p[2]) > 2);
        assert_eq!(colored, row != 1, "subpixel coverage in band {row}");
    }
}

/// The reference has an imperceptible fill, which prevents hollow-outline
/// optimization. It exercises the unchanged full-quad shader and blend.
#[test]
fn a_large_hollow_outline_matches_the_full_quad_through_clips_and_after_it() {
    let Some(gpu) = gpu() else { return };
    fn scene(core: &mut Core, alpha: f32, variant: u32, scale: f32) {
        let mut ui = core.frame(Size::new(800.0, 640.0), scale);
        ui.configure_root(
            NodeSpec::column()
                .fill()
                .pad(20.25)
                .bg(Color::hex(0x294057ff)),
        );
        ui.with(
            NodeSpec::column().size(720.0, 560.0).clip().radius(19.0),
            |ui| {
                let spec = NodeSpec::column()
                    .size(704.0, if variant == 1 { 10000.0 } else { 536.0 })
                    .bg(Color {
                        r: 0.6,
                        g: 0.2,
                        b: 0.8,
                        a: alpha,
                    })
                    .border(2.25, Color::hex(0xe9c19ab0))
                    .radius(27.5);
                let spec = if variant == 2 {
                    spec.rotate(0.03)
                } else if variant == 3 {
                    spec.opacity(0.5)
                } else {
                    spec
                };
                ui.leaf(spec);
            },
        );
        // A following draw must see the restored scissor, not the last strip.
        ui.leaf(
            NodeSpec::column()
                .size(720.0, 32.0)
                .bg(Color::hex(0xc05080ff)),
        );
        ui.text(
            "After the outline",
            TextStyle::new(14.0).color(Color::WHITE),
        );
        ui.finish();
    }
    for scale in [1.0, 2.0] {
        for variant in 0..4 {
            let mut core = Core::new();
            core.set_subpixel_text(gpu.dual_source());
            let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
            scene(&mut core, 0.0, variant, scale);
            let (dl, atlas) = core.output();
            assert!(
                dl.quads.iter().any(|q| q.border_w > 0.0
                    && q.color.a == 0.0
                    && q.rect.w * q.rect.h > 300000.0)
            );
            let actual = renderer.capture(dl, atlas).unwrap();
            scene(&mut core, 1e-6, variant, scale);
            let (dl, atlas) = core.output();
            assert!(
                dl.quads
                    .iter()
                    .any(|q| q.border_w > 0.0 && q.color.a > 0.0 && q.color.a < 0.001)
            );
            let reference = renderer.capture(dl, atlas).unwrap();
            let worst = actual
                .rgba
                .iter()
                .zip(&reference.rgba)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(
                worst <= 1,
                "variant {variant}, scale {scale}: maximum channel difference {worst}"
            );
        }
    }
}

#[test]
fn a_large_outline_can_draw_into_a_hosts_smaller_mip_view() {
    let Some(gpu) = gpu() else { return };
    let device = gpu.device();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut core = Core::new();
    let mut ui = core.frame(Size::new(800.0, 640.0), 1.0);
    ui.leaf(
        NodeSpec::column()
            .size(720.0, 560.0)
            .border(2.0, Color::WHITE)
            .radius(20.0),
    );
    ui.finish();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut renderer = Renderer::windowless(&gpu, format).unwrap();
    renderer.resize(800, 640);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("host mip"),
        size: wgpu::Extent3d {
            width: 512,
            height: 512,
            depth_or_array_layers: 1,
        },
        mip_level_count: 2,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor {
        base_mip_level: 1,
        mip_level_count: Some(1),
        ..Default::default()
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    let (dl, atlas) = core.output();
    renderer
        .render_into(
            dl,
            atlas,
            &mut encoder,
            &view,
            wgpu::LoadOp::Clear(wgpu::Color::BLACK),
        )
        .unwrap();
    renderer.submit(encoder.finish());
    assert!(
        pollster::block_on(scope.pop()).is_none(),
        "scissors must fit the actual attachment, including a host mip"
    );
}

#[test]
fn image_uniforms_follow_the_surface_and_the_fragment_clock() {
    let Some(gpu) = gpu() else { return };
    let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
    let mut core = Core::new();
    let image = core.resources.add_image(1, 1, vec![255; 4]);
    assert!(core.update_image(image, 1, 1, vec![255; 4]));
    let shader = core
        .add_fragment(
            "fn fragment(in: FragmentIn, params: array<vec4<f32>, 4>) -> vec4<f32> {
            return kui_sample(vec2<f32>(0.5)) * vec4<f32>(in.time % 2.0, 0., 0., 1.);
        }",
        )
        .unwrap();
    for (width, time, fragment, expected) in [
        (16, 0., false, [255; 4]),
        (32, 1., false, [255; 4]),
        (32, 2., false, [255; 4]),
        (32, 3., true, [255, 0, 0, 255]),
        (32, 4., true, [0, 0, 0, 255]),
    ] {
        core.set_time(time);
        let mut ui = core.frame(Size::new(width as f32, 8.), 1.);
        ui.configure_root(NodeSpec::column().fill().bg(Color::rgb8(0, 255, 0)));
        let spec = NodeSpec::column().size(8., 8.);
        if fragment {
            ui.fragment(shader.with_image(image), &[], spec);
        } else {
            ui.image(image, spec);
        }
        ui.finish();
        let (dl, atlas) = core.output();
        let c = renderer.capture(dl, atlas).unwrap();
        assert_eq!(&c.rgba[4 * 4..4 * 5], &expected);
        assert_eq!(&c.rgba[12 * 4..13 * 4], &[0, 255, 0, 255]);
    }
}

#[test]
fn nearest_image_sampling_does_not_depend_on_atlas_growth() {
    use kui_core::{DisplayList, Quad, QuadKind, Rect, atlas::GlyphAtlas};
    let Some(gpu) = gpu() else { return };
    let mut renderer = Renderer::windowless(&gpu, wgpu::TextureFormat::Rgba8Unorm).unwrap();
    // Two texels squeezed into one pixel. Its center is on the boundary
    // at x=4. The nearest rule is floor in texel space, regardless of page size.
    let mut dl = DisplayList {
        viewport: Size::new(1., 1.),
        scale: 1.,
        ..Default::default()
    };
    dl.quads.push(Quad {
        kind: QuadKind::Image,
        color: Color::WHITE,
        rect: Rect::new(0., 0., 1., 1.),
        uv: [3, 0, 2, 1],
        clip: 0,
        radius: [0.; 4],
        blur: 0.,
        border_w: 1.,
        border_color: Color::WHITE,
    });
    for size in [256, 384, 512] {
        let mut atlas = GlyphAtlas::with_size(size);
        atlas.pixels[12..20].copy_from_slice(&[255, 0, 0, 255, 0, 255, 0, 255]);
        let image = renderer.capture(&dl, &atlas).unwrap();
        assert_eq!(&image.rgba[..3], &[0, 255, 0], "page {size}");
    }
}
