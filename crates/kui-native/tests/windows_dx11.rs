//! Compare the same frames, including the same rasterized glyphs and images.
#![cfg(all(windows, feature = "dx11"))]
use kui_dx11::Renderer;
use kui_native::{Color, Core, NodeSpec as N, Size, Stroke, TextStyle, Vec2};
use kui_wgpu::{Gpu, wgpu};

fn paint(
    core: &mut Core,
    scale: f32,
    index: usize,
    tex: kui_native::ImageId,
    img: kui_native::ImageId,
) {
    let mut u = core.frame(Size::new(640., 400.), scale);
    u.with(N::column().fill().bg(Color::hex(0x172237ff)), |u| {
        u.with(
            N::row()
                .size(431.25, 116.5)
                .bg(Color::hex(0x68f3d7b3))
                .radius(28.)
                .border(2., Color::hex(0x4370c9ff))
                .clip(),
            |u| {
                u.leaf(
                    N::row()
                        .size(130., 120.)
                        .bg(Color::hex(0xec6973dc))
                        .radius_tr(16.)
                        .rotate(0.04),
                );
                u.image(img, N::row().size(182., 93.).radius(19.));
                u.image(tex, N::row().size(112., 128.).radius(12.));
            },
        );
        u.text(
            &format!("Grüße • Kui 123 {index} 測試 — gjQ"),
            TextStyle::new(20.).color(Color::hex(0xf1d89fff)),
        );
        u.with(N::row().size(520., 94.), |u| {
            u.image(tex, N::row().size(180., 79.));
            u.leaf(
                N::row()
                    .size(81., 65.)
                    .bg(Color::hex(0xe73a45f0))
                    .radius(11.)
                    .shadow_color(Color::hex(0x000000af))
                    .shadow_blur(11.)
                    .shadow_offset(4., 4.),
            );
            u.image(img, N::row().size(135., 55.).radius_tl(25.));
        });
        u.line(
            Vec2::new(15., 10.),
            Vec2::new(290., 37.),
            Stroke::new(3.5, Color::hex(0xf2b339e0)),
            N::row().size(310., 48.),
        );
    });
    u.finish();
}

#[test]
fn dx11_matches_the_same_display_list_on_wgpu() {
    let mut r = match Renderer::new() {
        Ok(r) => r,
        Err(e) if std::env::var_os("KUI_REQUIRE_GPU").is_some() => panic!("D3D11 required: {e}"),
        Err(e) => {
            eprintln!("Skipping D3D11 parity test: {e}");
            return;
        }
    };
    let gpu = pollster::block_on(Gpu::windowless()).expect("wgpu reference device");
    let mut reference =
        kui_wgpu::Renderer::windowless(&gpu, wgpu::TextureFormat::Bgra8Unorm).unwrap();
    if !reference.subpixel_text() {
        assert!(
            std::env::var_os("KUI_REQUIRE_GPU").is_none(),
            "reference device lacks dual source blending"
        );
        eprintln!("Skipping D3D11 parity test without reference dual source blending");
        return;
    }
    reference.clear_color = wgpu::Color::BLACK;
    let mut c = kui_native::system::new_core();
    let mut rgba = vec![0; 32 * 32 * 4];
    for (i, p) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        *p = [
            (i * 7) as u8,
            (i >> 2) as u8,
            134,
            ((i * 13) % 229 + 26) as u8,
        ];
    }
    let img = c.resources.add_image(32, 32, rgba.clone());
    let tex = c.resources.add_image(32, 32, rgba.clone());
    c.set_opacity_groups(true);
    let shader = c
        .add_fragment(
            r#"
        fn fragment(in: FragmentIn, params: array<vec4<f32>, 4>) -> vec4<f32> {
            let pos = in.local/in.size;
            let a = mix(kui_sample(pos),kui_sample_nearest(pos),params[0].x);
            let b = vec4<f32>(pos.y,in.time * 0.1,in.scale * 0.4,params[0].y);
            return mix(a,b,params[0].z);
        }"#,
        )
        .unwrap();
    let solid = c
        .add_fragment(
            "fn fragment(in: FragmentIn, params: array<vec4<f32>, 4>) -> vec4<f32> {
            return params[0];
        }",
        )
        .unwrap();
    let polygon = c.add_fragment(kui_core::fragment::POLYGON).unwrap();
    let join = c.add_fragment(kui_core::fragment::JOIN).unwrap();
    for i in 0..18 {
        c.set_subpixel_text(i % 2 == 0);
        rgba.rotate_left(20);
        if i % 3 != 2 {
            assert!(c.update_image(tex, 32, 32, rgba.clone()));
        }
        let scale = [1., 1.5, 2.][i / 3 % 3];
        if i < 9 {
            paint(&mut c, scale, i, tex, img);
        } else {
            use kui_native::display::QuadKind;
            c.set_time(i as f64 * 0.25);
            let mut ui = c.frame(Size::new(640., 400.), scale);
            ui.with(N::column().fill().bg(Color::hex(0x142847ff)), |u| {
                u.with(N::row().size(590., 100.).radius(11.).clip(), |u| {
                    u.fragment(solid, &[1., 0.08, 0.18, 0.98], N::row().size(156., 72.));
                    u.fragment(
                        shader.with_image(tex),
                        &[0., 0.8, 0.35],
                        N::row().size(123., 81.).rotate(0.15),
                    );
                    u.fragment(
                        shader.with_image(img),
                        &[1., 0.65, 0.3],
                        N::row().size(159., 79.),
                    );
                    u.fragment(shader, &[0., 0.7, 1.], N::row().size(100., 72.));
                });
                u.with(
                    N::row()
                        .size(518., 124.)
                        .opacity(0.75)
                        .bg(Color::hex(0xf8e932dd))
                        .radius(22.),
                    |u| {
                        u.with(
                            N::column()
                                .size(176., 111.)
                                .opacity(0.41)
                                .bg(Color::hex(0xff33b3cc)),
                            |u| {
                                u.text(
                                    "Nested gQ",
                                    TextStyle::new(22.).color(Color::hex(0x304070ff)),
                                );
                                u.fragment(
                                    shader.with_image(tex),
                                    &[0.25, 0.7, 0.39],
                                    N::row().size(132., 58.).radius(14.),
                                );
                            },
                        );
                        u.with(
                            N::row()
                                .size(172., 99.)
                                .opacity(0.33)
                                .bg(Color::hex(0x0acefcff)),
                            |u| {
                                u.leaf(
                                    N::row()
                                        .size(92., 74.)
                                        .bg(Color::hex(0xf95929ea))
                                        .radius(14.),
                                );
                            },
                        );
                        u.image(img, N::row().size(95., 106.));
                    },
                );
                u.with(N::row().size(530., 120.).radius(33.).clip(), |u| {
                    u.leaf(
                        N::row()
                            .size(132., 120.)
                            .bg(Color::hex(0xff2e11ff))
                            .radius(12.),
                    );
                    u.leaf(
                        N::row()
                            .size(126., 100.)
                            .backdrop_blur([1.3, 5., 18.][i % 3])
                            .radius(19.),
                    );
                    u.leaf(N::row().size(178., 106.).backdrop_blur(8.5).radius(12.));
                });
                u.with(N::row().size(400., 48.), |u| {
                    u.fragment(
                        polygon,
                        &[
                            0.1, 0.9, 0.5, 0.1, 0.9, 0.9, 0.1, 0.9, 0.1, 0.9, 0.1, 0.9, 0.1, 0.9,
                            0.1, 0.9,
                        ],
                        N::row().size(130., 46.),
                    );
                    u.fragment(
                        join,
                        &[12., 144., 26., 159., 7., 140., 12., 3.],
                        N::row().size(170., 42.),
                    );
                });
            });
            ui.finish();
            let list = c.drawn().0;
            let count = |kind| list.quads.iter().filter(|q| q.kind == kind).count();
            assert_eq!(count(QuadKind::Backdrop), 2);
            assert!(count(QuadKind::GroupBegin) >= 3);
            assert!(count(QuadKind::Fragment) >= 7);
        }
        let (dl, a) = c.output();
        assert!(Renderer::supports(dl));
        if i < 9 {
            assert_eq!(dl.textures.len(), 2);
        }
        let ours = r.capture(dl, a, [0., 0., 0., 1.]).unwrap();
        let theirs = reference.capture(dl, a).unwrap().rgba;
        assert_eq!(ours.len(), theirs.len());
        assert!(ours.as_chunks::<4>().0.iter().any(|p| p[0] != 0));
        let worst = ours
            .iter()
            .zip(&theirs)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap();
        let different = ours
            .as_chunks::<4>()
            .0
            .iter()
            .zip(theirs.as_chunks::<4>().0)
            .filter(|(a, b)| a != b)
            .count();
        eprintln!(
            "frame {i} scale {scale} pixels {} different {different} max {worst}",
            ours.len() / 4
        );
        assert!(
            worst <= 1,
            "scale {scale} frame {i}, max channel error {worst}"
        );
        a.mark_uploaded();
    }

    // A recording may submit another frame before its worker reads this
    // one. Reuse the device across independent cores with different images
    // and finish in reverse order.
    let mut pending = Vec::new();
    for rgb in [[0xff, 0x11, 0x00], [0x00, 0x44, 0xaa]] {
        let mut c = Core::new();
        let mut pixel = rgb.to_vec();
        pixel.push(0xff);
        let img = c.resources.add_image(1, 1, vec![0; 4]);
        assert!(c.update_image(img, 1, 1, pixel.clone()));
        let mut ui = c.frame(Size::new(23., 13.), 1.);
        ui.image(img, N::row().size(23., 13.));
        ui.finish();
        let (dl, atlas) = c.drawn();
        let dirty = atlas.dirty;
        let copy = r.capture_begin(dl, atlas, [0.; 4]).unwrap();
        assert_eq!(dirty, atlas.dirty);
        pending.push((copy, pixel));
    }
    for (copy, pixel) in pending.into_iter().rev() {
        let rgba = r.finish_capture(copy).unwrap();
        assert_eq!(&rgba[(6 * 23 + 11) * 4..][..4], pixel);
    }
}
