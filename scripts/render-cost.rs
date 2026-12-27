//! Offscreen wall time, including submission and a blocking GPU wait.
//! Use cargo xtask render-cost from the checkout root.
use kui_core::{
    Clip, Color, Core, DisplayList, Keyframe, NodeSpec, Quad, QuadKind, Rect, Size, Transition,
    atlas::GlyphAtlas,
};
use kui_wgpu::{Gpu, Renderer, wgpu};
use std::{hint::black_box, time::Instant};

fn sample(gpu: &Gpu, dl: &DisplayList, atlas: &mut GlyphAtlas, name: &str) {
    let fmt = wgpu::TextureFormat::Rgba8Unorm;
    let mut r = Renderer::windowless(gpu, fmt).unwrap();
    let dst = gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: dl.viewport.w as u32,
            height: dl.viewport.h as u32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: fmt,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let pixels = r.capture(dl, atlas).unwrap().rgba;
    #[cfg(compare)]
    let mut old = {
        let previous = old_renderer::Gpu::from_parts(
            gpu.instance().clone(),
            gpu.adapter().clone(),
            gpu.device().clone(),
            gpu.queue().clone(),
        );
        let mut renderer = old_renderer::Renderer::windowless(&previous, fmt).unwrap();
        assert!(
            renderer.capture(dl, atlas).unwrap().rgba == pixels,
            "pixel mismatch in {name}"
        );
        renderer
    };
    let hash = pixels.iter().fold(0xcbf29ce484222325_u64, |h, &px| {
        (h ^ u64::from(px)).wrapping_mul(0x100000001b3)
    });
    let mut submit = [vec![], vec![]];
    let mut total = [vec![], vec![]];
    for i in 0..66 {
        #[cfg(compare)]
        let order = [i % 2, 1 - i % 2];
        #[cfg(not(compare))]
        let order = [1];
        for j in order {
            let start = Instant::now();
            match j {
                #[cfg(compare)]
                0 => old.render_to(dl, atlas, &dst).unwrap(),
                _ => r.render_to(dl, atlas, &dst).unwrap(),
            }
            let submitted = start.elapsed();
            gpu.device()
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            if i >= 5 {
                total[j].push(start.elapsed().as_micros());
                submit[j].push(submitted.as_micros());
            }
        }
    }
    #[cfg(compare)]
    println!(
        "{name} {} {} {} {} rgba {hash:016x}",
        median(&mut submit[0]),
        median(&mut submit[1]),
        median(&mut total[0]),
        median(&mut total[1])
    );
    #[cfg(not(compare))]
    println!(
        "{name} quads {} submit_us {} wait_inclusive_us {} rgba {hash:016x}",
        dl.quads.len(),
        median(&mut submit[1]),
        median(&mut total[1])
    );
}

fn main() {
    let gpu = pollster::block_on(Gpu::windowless()).unwrap();
    eprintln!("{:?}", gpu.adapter().get_info());
    run_cycles();
    effects(&gpu);
    overflow(&gpu);
    rows(&gpu);
    // Same quad count as the repeating textures below, each with
    // independent storage and a separate group-0 uniform buffer.
    let mut distinct = Core::new();
    let images: Vec<_> = (0..1000)
        .map(|i| {
            let image = distinct.resources.add_image(1, 1, vec![255; 4]);
            assert!(distinct.update_image(image, 1, 1, vec![i as u8, 128, 0, 255]));
            image
        })
        .collect();
    let mut ui = distinct.frame(Size::new(32., 1000.), 1.);
    for image in images {
        ui.image(image, NodeSpec::column().size(8., 1.));
    }
    ui.finish();
    let (dl, atlas) = distinct.output();
    assert_eq!(dl.textures.len(), 1000);
    sample(&gpu, dl, atlas, "texture-distinct");
    for group in [1000, 10, 1] {
        let mut c = Core::new();
        let ids = [0x20, 0x80].map(|x| {
            let id = c.resources.add_image(2, 1, vec![255; 8]);
            assert!(c.update_image(id, 2, 1, vec![x, 0, 128, 255, 0, x, 0, 255]));
            id
        });
        let mut ui = c.frame(Size::new(32., 1000.), 1.);
        for i in 0..1000 {
            ui.image(ids[(i / group) % 2], NodeSpec::column().size(8., 1.));
        }
        ui.finish();
        let (dl, atlas) = c.output();
        assert_eq!(dl.textures.len(), 1000);
        sample(&gpu, dl, atlas, &format!("texture-run-{group}"));
    }
    let mut c = Core::new();
    c.frame(Size::new(800., 600.), 1.).finish();
    for run in [10000, 20, 1] {
        let mut dl = DisplayList::default();
        dl.viewport = Size::new(800., 600.);
        dl.scale = 1.;
        dl.clips.push(Clip::NONE);
        for i in 0..10000 {
            dl.quads.push(Quad {
                rect: Rect::new((i % 100) as f32 * 8., (i / 100) as f32 * 6., 8., 6.),
                color: Color::hex(0xff1188ff),
                border_color: Color::TRANSPARENT,
                radius: [0.; 4],
                border_w: 0.,
                blur: 0.,
                kind: if i / run % 2 == 0 {
                    QuadKind::Solid
                } else {
                    QuadKind::GlyphMask
                },
                clip: 0,
                uv: [0, 0, 1, 1],
            });
        }
        sample(&gpu, &dl, c.output().1, &format!("solid-mask-run-{run}"));
    }
}

fn rows(gpu: &Gpu) {
    for subpixel in [false, true] {
        let mut c = Core::new();
        c.set_subpixel_text(subpixel);
        let mut ui = c.frame(Size::new(480., 1200.), 1.);
        for i in 0..60 {
            ui.text_in_indexed(
                i,
                NodeSpec::row()
                    .size(480., 20.)
                    .bg(Color::hex(if i % 2 == 0 { 0x102030ff } else { 0x222222ff })),
                "Build status: 19 tasks complete",
                kui_core::TextStyle::new(14.),
            );
        }
        ui.finish();
        let (dl, atlas) = c.output();
        sample(gpu, dl, atlas, &format!("text-rows-lcd-{subpixel}"));
    }
}

fn cycles(c: &mut Core, n: u64, t: f64, last: bool) {
    c.set_time(t);
    let mut ui = c.frame(Size::new(300., 100.), 1.);
    ui.configure_root(NodeSpec::column().fill().clip());
    let pulse = || {
        NodeSpec::row()
            .size(1., 1.)
            .bg(Color::hex(0x1080ffff))
            .transition_with(Transition::ms(1000.))
            .keyframes(vec![Keyframe::default().at(0.5).bg(Color::hex(0xff0080ff))])
    };

    let width = || pulse().keyframes(vec![Keyframe::default().at(0.5).width(2.)]);
    ui.leaf_keyed("space", NodeSpec::row().size(20., 200.));
    if !last {
        ui.leaf_keyed("on", width());
    }
    for i in 0..n {
        ui.leaf_indexed(i, pulse());
    }
    if last {
        ui.leaf_keyed("on", width());
    }
    ui.finish();
}

fn median(v: &mut [u128]) -> u128 {
    v.sort_unstable();
    v[v.len() / 2]
}

fn run_cycles() {
    for n in [500, 1000, 2000, 4000, 8000] {
        let mut c = [Core::new(), Core::new()];
        let mut ts = [vec![], vec![]];
        for j in 0..2 {
            cycles(&mut c[j], n, 0., j > 0);
            cycles(&mut c[j], n, 0.05, j > 0);
        }
        for f in 0..15 {
            for j in [f % 2, 1 - f % 2] {
                let start = Instant::now();
                cycles(&mut c[j], n, 0.1 + 0.01 * f as f64, j > 0);
                ts[j].push(start.elapsed().as_micros());
            }
        }
        println!(
            "cycles {n} first {} last {} us, quads {} {}",
            median(&mut ts[0]),
            median(&mut ts[1]),
            c[0].drawn().0.quads.len(),
            c[1].drawn().0.quads.len()
        );
    }
}

fn overflow(gpu: &Gpu) {
    let mut core = Core::new();
    core.arm_host_hit();
    let mut builds = vec![];
    for i in 0..18 {
        let start = Instant::now();
        let mut ui = core.frame(Size::new(300., 100.), 1.);
        ui.configure_root(NodeSpec::column().fill());
        for i in 0..10000 {
            ui.leaf_indexed(
                i,
                NodeSpec::row()
                    .size(8., 1.)
                    .bg(Color::hex(0xaa4444ff))
                    .on_click("hit"),
            );
        }
        ui.finish();
        if i >= 3 {
            builds.push(start.elapsed().as_micros());
        }
    }
    println!("hit_frame_us {}", median(&mut builds));
    let mut times = vec![];
    for _ in 0..15 {
        let start = Instant::now();
        for _ in 0..100 {
            black_box(core.hit(150., 50.));
        }
        times.push(start.elapsed().as_nanos() / 100);
    }
    println!("hit_miss_ns {}", median(&mut times));
    let (dl, atlas) = core.output();
    sample(gpu, dl, atlas, "overflow");
}

fn effects(gpu: &Gpu) {
    let mut core = Core::new();
    core.set_opacity_groups(true);
    let f = core
        .add_fragment(
            "fn fragment(in: FragmentIn, params: array<vec4<f32>, 4>) -> vec4<f32> {
            return params[0];
        }",
        )
        .unwrap();
    for group in [false, true] {
        let mut ui = core.frame(Size::new(16., 2000.), 1.);
        for i in 0..1000 {
            let spec = NodeSpec::column().size(8., 2.);
            if group {
                ui.with(spec.bg(Color::WHITE).opacity(0.5), |ui| {
                    ui.leaf(NodeSpec::column().size(4., 1.).bg(Color::hex(0xff0000ff)));
                });
            } else {
                ui.fragment(f, &[i as f32 / 1000., 0., 0., 1.], spec);
            }
        }
        ui.finish();
        let (dl, atlas) = core.output();
        sample(gpu, dl, atlas, if group { "groups" } else { "fragments" });
    }
}
