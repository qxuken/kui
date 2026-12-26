use kui_core::{Color, Core, Drawing, Enter, NodeKind, NodeSpec, QuadKind, Rect, Size, Vec2};

const VIEW: Size = Size { w: 100., h: 100. };

#[test]
fn ordered_local_layers_share_one_clipped_node() {
    let mut core = Core::new();
    core.set_inspect(true);
    let back = Drawing::record(|p| {
        p.rect(Rect::new(-4., 3., 8., 5.), Color::WHITE);
        p.rect(Rect::new(-9., 3., 1., 1.), Color::WHITE);
        p.segment(Vec2::new(1., 2.), Vec2::new(10., 4.), 2., Color::WHITE);
    })
    .unwrap();
    let front = Drawing::record(|p| {
        p.rounded_rect(Rect::new(1., 2., 6., 6.), Color::hex(0xff0000ff), 2.);
    })
    .unwrap();
    let mut ui = core.frame(VIEW, 2.);
    ui.configure_root(NodeSpec::column().pad(5.));
    ui.canvas_keyed(
        "map",
        &[back, front],
        NodeSpec::row().size(30., 20.).radius(3.).on_click("hit"),
    );
    ui.finish();
    assert_eq!(
        core.nodes()
            .iter()
            .filter(|n| n.kind == NodeKind::Canvas)
            .count(),
        1
    );
    let dl = core.output().0;
    let q = &dl.quads;
    assert_eq!(q.len(), 3);
    assert_eq!(q[0].rect, Rect::new(2., 16., 16., 10.));
    assert_eq!(q[1].segment_ends(), [12., 14., 30., 18.]);
    assert_eq!(q[2].radius, [4.; 4]);
    assert!(q.iter().all(|item| item.clip == q[0].clip));
    assert_eq!(dl.clip_of(&q[0]).rect, Rect::new(10., 10., 60., 40.));
    assert_eq!(dl.clip_of(&q[0]).radius, [6.; 4]);
}

#[test]
fn a_recorded_sheet_follows_atlas_promotion_resize_and_removal() {
    let mut core = Core::new();
    let id = core.resources.add_image(4, 2, vec![255; 32]);
    let layer = Drawing::record(|p| {
        for x in [0, 2] {
            p.sprite(id, [x, 0, 2, 2], Rect::new(x as f32, 0., 2., 2.));
        }
    })
    .unwrap();
    let show = |core: &mut Core| {
        let mut ui = core.frame(VIEW, 1.);
        ui.canvas(std::slice::from_ref(&layer), NodeSpec::column().fill());
        ui.finish();
    };
    show(&mut core);
    let dl = core.output().0;
    assert_eq!(dl.quads[0].kind, QuadKind::Image);
    assert_eq!(dl.quads[1].uv[0], dl.quads[0].uv[0] + 2);
    assert!(core.update_image(id, 4, 2, vec![127; 32]));
    show(&mut core);
    let dl = core.output().0;
    assert_eq!(dl.quads[1].kind, QuadKind::Texture);
    assert_eq!(dl.textures[1].uv, [2, 0, 2, 2]);
    assert_eq!(dl.texture_pixels[1].rgba[0], 127);
    assert!(core.update_image(id, 2, 2, vec![15; 16]));
    show(&mut core);
    assert_eq!(core.output().0.quads.len(), 1);
    core.remove_image(id);
    show(&mut core);
    assert!(core.output().0.quads.is_empty());
}

#[test]
fn an_atlas_sheet_that_needed_a_texture_retires_it_on_removal() {
    let mut core = Core::new();
    // A page-wide sheet cannot fit the atlas's extra pixel of padding.
    let width = kui_core::atlas::MAX_ATLAS_SIZE;
    let id = core
        .resources
        .add_image(width, 1, vec![255; width as usize * 4]);
    let layer = Drawing::record(|p| p.sprite(id, [0, 0, 1, 1], Rect::new(0., 0., 1., 1.))).unwrap();
    let mut ui = core.frame(VIEW, 1.);
    ui.canvas(&[layer], NodeSpec::column().fill());
    ui.finish();
    assert_eq!(core.output().0.textures[0].id, id);
    core.remove_image(id);
    core.frame(VIEW, 1.).finish();
    assert_eq!(core.output().0.dropped_textures, [id]);
    core.frame(VIEW, 1.).finish();
    assert!(core.output().0.dropped_textures.is_empty());
}

#[test]
fn a_departing_canvas_keeps_its_own_drawings() {
    let mut core = Core::new();
    let mut ui = core.frame(VIEW, 1.);
    let drawing = Drawing::record(|p| p.rect(Rect::new(1., 1., 5., 5.), Color::WHITE)).unwrap();
    ui.canvas_keyed(
        "old",
        &[drawing],
        NodeSpec::row()
            .fill()
            .transition(100.)
            .exit(Enter::default().opacity(0.)),
    );
    ui.finish();
    for time in [0., 0.05, 0.2] {
        core.set_time(time);
        let mut ui = core.frame(VIEW, 1.);
        ui.canvas_keyed("new", &[], NodeSpec::row().fill());
        ui.finish();
        assert_eq!(core.output().0.quads.len(), usize::from(time < 0.1));
    }
}

#[test]
fn rejects_invalid_geometry_atomically() {
    let error = Drawing::record(|p| {
        p.rect(Rect::new(0., 0., 2., 2.), Color::WHITE);
        p.segment(Vec2::ZERO, Vec2::new(f32::NAN, 0.), 1., Color::WHITE);
    })
    .unwrap_err();
    assert_eq!(error.operation, 2);
}

#[test]
fn single_point_areas_count_toward_the_next_operation_without_a_fill() {
    let err = Drawing::record(|p| {
        p.area([], 0., Color::WHITE);
        p.area([Vec2::ZERO], 0., Color::WHITE);
        p.rect(Rect::new(0., 0., -1., 1.), Color::WHITE);
    })
    .unwrap_err();
    assert_eq!(err.operation, 2);
}

#[test]
fn empty_placements_still_count_toward_the_frame_definition_limit() {
    use kui_core::{Recorder, SpriteBuffer, VertexShader};
    let core = Core::new();
    let id = core.resources.add_image(1, 1, vec![255; 4]);
    let frame = [0., 0., 1., 1., 4., 4.];
    let empty = std::sync::Arc::new(SpriteBuffer::from_flat(&frame.repeat(1000), &[]).unwrap());
    let err = Drawing::record(|p| {
        for _ in 0..Recorder::LIMIT / 1000 {
            p.buffer(id, empty.clone(), VertexShader::default(), [0.; 16]);
        }
        p.sprites_flat(id, &frame, &[0., 0., 0.]);
    })
    .unwrap_err();
    assert_eq!(err.reason, "too many sprite frames");
    assert_eq!(err.operation, 1);
}

#[test]
fn empty_sprite_draws_validate_parameters_and_keep_the_first_error() {
    use kui_core::{SpriteBuffer, VertexShader};
    let core = Core::new();
    let id = core.resources.add_image(1, 1, vec![255; 4]);
    let empty = std::sync::Arc::new(SpriteBuffer::from_flat(&[], &[]).unwrap());
    let valid = Drawing::record(|p| {
        p.buffer(id, empty.clone(), VertexShader::default(), [0.; 16]);
    })
    .unwrap();
    assert_eq!(valid.allocated_bytes(), 0);
    for invalid in [f32::INFINITY, f32::NAN] {
        let err = Drawing::record(|p| {
            p.rect(Rect::new(0., 0., 2., 2.), Color::WHITE);
            p.buffer(id, empty.clone(), VertexShader::default(), [invalid; 16]);
        })
        .unwrap_err();
        assert_eq!(err.operation, 2);
        assert_eq!(err.reason, "non-finite sprite parameter");
    }
    let err = Drawing::record(|p| {
        p.rect(Rect::new(0., 0., -1., 2.), Color::WHITE);
        p.buffer(id, empty, VertexShader::default(), [f32::NAN; 16]);
    })
    .unwrap_err();
    assert_eq!(err.reason, "invalid rectangle or radius");
}

#[test]
fn sprite_batch_matches_scalar_instances_in_paint_order() {
    use kui_core::{SpriteFrame, SpriteInstance, gpu};
    let mut core = Core::new();
    core.set_compact_sprites(true); // Small runs still share neighbouring image draws.
    let sheet = core.resources.add_image(6, 4, vec![255; 6 * 4 * 4]);
    let frames = [
        SpriteFrame {
            src: [0, 0, 2, 2],
            size: Size::new(8., 5.),
        },
        SpriteFrame {
            src: [2, 1, 4, 3],
            size: Size::new(9., 7.),
        },
    ];
    let items = [
        SpriteInstance {
            frame: 1,
            position: Vec2::new(2., 3.),
        },
        SpriteInstance {
            frame: 0,
            position: Vec2::new(-1.5, 4.),
        },
        SpriteInstance {
            frame: 1,
            position: Vec2::new(-40., 3.),
        },
    ];
    let record = |bulk| {
        Drawing::record(|p| {
            p.rect(Rect::new(0., 0., 4., 4.), Color::WHITE);
            if bulk {
                p.sprites(sheet, frames, items);
            } else {
                for item in items {
                    let f = frames[item.frame as usize];
                    p.sprite(
                        sheet,
                        f.src,
                        Rect::new(item.position.x, item.position.y, f.size.w, f.size.h),
                    );
                }
            }
            p.sprite(sheet, frames[0].src, Rect::new(0., 1., 4., 4.));
        })
        .unwrap()
    };
    let a = record(false);
    let b = record(true);
    let draw = |core: &mut Core, layer: &Drawing| {
        let mut ui = core.frame(VIEW, 2.);
        ui.canvas(std::slice::from_ref(layer), NodeSpec::row().size(20., 20.));
        ui.finish();
        let dl = core.output().0;
        dl.quads
            .iter()
            .map(|q| gpu::instance_of(q, &dl.clips, &dl.textures))
            .collect::<Vec<_>>()
    };
    let check = |core: &mut Core, expected| {
        let single = draw(core, &a);
        assert_eq!(single.len(), expected);
        assert_eq!(draw(core, &b), single);
    };
    check(&mut core, 4);
    assert!(core.output().0.textures.is_empty());
    assert!(core.update_image(sheet, 6, 4, vec![127; 6 * 4 * 4]));
    check(&mut core, 4);
    assert_eq!(core.output().0.textures.len(), 3);
    assert!(core.update_image(sheet, 2, 2, vec![127; 16]));
    check(&mut core, 3);
    core.remove_image(sheet);
    check(&mut core, 1);
}

#[test]
fn sprite_batch_errors_name_the_expanded_operation() {
    use kui_core::{SpriteFrame, SpriteInstance};
    let core = Core::new();
    let sheet = core.resources.add_image(1, 1, vec![255; 4]);
    let f = SpriteFrame {
        src: [0, 0, 1, 1],
        size: Size::new(1., 1.),
    };
    let good = SpriteInstance {
        frame: 0,
        position: Vec2::ZERO,
    };
    let bad = SpriteInstance { frame: 1, ..good };
    let error = Drawing::record(|p| {
        p.sprites(sheet, [f], [good, good]);
        p.sprites(sheet, [f], [good, bad]);
    })
    .unwrap_err();
    assert_eq!(error.operation, 4);
    let overflow = SpriteFrame {
        src: [u32::MAX, 0, 1, 1],
        ..f
    };
    assert!(Drawing::record(|p| p.sprites(sheet, [overflow], [good])).is_err());
}

#[test]
fn sprite_packets_validate_geometry_and_lengths() {
    use kui_core::{SpriteBuffer, SpriteFrame, SpriteInstance};
    let buffer = SpriteBuffer::new(
        [SpriteFrame {
            src: [7, 4, 12, 8],
            size: Size::new(6., 4.),
        }],
        [SpriteInstance {
            frame: 0,
            position: Vec2::new(-1.25, 18.),
        }],
    )
    .unwrap();
    let mut bytes = buffer.encode();
    assert_eq!(SpriteBuffer::decode(&bytes).unwrap().encode(), bytes);
    assert!(SpriteBuffer::decode(&bytes[..bytes.len() - 1]).is_err());
    assert!(SpriteBuffer::decode(&u32::MAX.to_le_bytes()).is_err());
    bytes[28] = 1; // The only frame is frame zero.
    assert!(SpriteBuffer::decode(&bytes).is_err());
}

#[test]
fn area_cuts_preserve_vertical_steps_and_transformed_positions() {
    let mut core = Core::new();
    for (before, cut, after, scale, expected) in [
        (5.75, 5.75, 7., 1., 5.75),
        // The cut moves back one point to keep both heights together.
        (4., 5.25, 5.25, 1., 4.),
        (4., 5.25, 7., 4., 5.25),
        (4., 5.25, 7., 1., 5.),
    ] {
        let drawing = Drawing::record(|p| {
            p.area(
                [
                    Vec2::new(0., 1.),
                    Vec2::new(1., 2.),
                    Vec2::new(2., 1.),
                    Vec2::new(3., 2.),
                    Vec2::new(before, 1.),
                    Vec2::new(cut, 3.),
                    Vec2::new(after, 1.),
                    Vec2::new(10., 1.),
                ],
                9.,
                Color::WHITE,
            );
        })
        .unwrap();
        let mut ui = core.frame(VIEW, 1.);
        ui.canvas(
            &[drawing],
            NodeSpec::row().fill().scale_x(scale).pivot(0., 0.),
        );
        ui.finish();
        let quads = &core.output().0.quads;
        assert_eq!(quads.len(), 2);
        // The fragment bounds include one pixel of padding on each side.
        assert_eq!(quads[0].rect.w - 2., expected);
        assert_eq!(quads[1].rect.x + 1., expected);
    }
}

#[test]
fn an_area_resolves_the_stock_polygon_in_each_session() {
    let points: Vec<_> = (0..12).map(|i| Vec2::new(i as f32 * 2., 1.)).collect();
    let layer = Drawing::record(|pen| pen.area(points, 8., Color::WHITE)).unwrap();
    for mut core in [Core::new(), Core::new()] {
        for _ in 0..2 {
            let mut ui = core.frame(VIEW, 1.);
            ui.canvas(std::slice::from_ref(&layer), NodeSpec::row().size(50., 10.));
            ui.finish();
            let dl = core.output().0;
            assert_eq!(dl.fragments.len(), 3);
            let id = dl.fragments[0].id;
            assert!(dl.fragments.iter().all(|draw| draw.id == id));
            core.remove_fragment(id);
        }
    }
}

#[test]
fn sprite_trace_compares_static_geometry_and_times_custom_shaders() {
    use kui_core::{SpriteBuffer, VertexShader};
    let mut core = Core::new();
    core.set_frame_trace(true);
    let id = core.resources.add_image(1, 1, vec![255; 4]);
    let show = |core: &mut Core, time, x, shader| {
        let buf = SpriteBuffer::from_flat(&[0., 0., 1., 1., 4., 4.], &[0., x, 0.]).unwrap();
        let scene = Drawing::record(|p| p.buffer(id, buf.into(), shader, [0.; 16])).unwrap();
        core.set_time(time);
        let mut ui = core.frame(VIEW, 1.);
        ui.canvas(&[scene], NodeSpec::column().fill());
        ui.finish();
        core.frame_unchanged()
    };
    show(&mut core, 0., 0., VertexShader::default());
    assert_eq!(show(&mut core, 1., 0., VertexShader::default()), Some(true));
    assert_eq!(
        show(&mut core, 1., 1., VertexShader::default()),
        Some(false)
    );
    let moving = VertexShader::new("fn vertex(v: SpriteVertex, p: array<vec4<f32>, 4>) -> SpriteVertex { var o=v; o.position.x += v.time; return o; }").unwrap();
    show(&mut core, 1., 0., moving.clone());
    assert_eq!(show(&mut core, 2., 0., moving), Some(false));
}

#[test]
fn a_faded_sprite_needs_a_group_only_for_possible_overlap() {
    use kui_core::{SpriteBuffer, VertexShader};
    let mut core = Core::new();
    core.set_opacity_groups(true);
    let id = core.resources.add_image(1, 1, vec![255; 4]);
    let custom = VertexShader::new("fn vertex(v: SpriteVertex, p: array<vec4<f32>, 4>) -> SpriteVertex { var o=v; o.corner.x += v.time; return o; }").unwrap();
    for (n, shader, group) in [
        (1, VertexShader::default(), false),
        (2, VertexShader::default(), true),
        (1, custom, true),
    ] {
        let buf = SpriteBuffer::from_flat(&[0., 0., 1., 1., 4., 4.], &vec![0.; n * 3]).unwrap();
        let scene = Drawing::record(|p| p.buffer(id, buf.into(), shader, [0.; 16])).unwrap();
        let mut ui = core.frame(VIEW, 1.);
        ui.canvas(&[scene], NodeSpec::column().fill().opacity(0.5));
        ui.finish();
        let quads = &core.output().0.quads;
        assert_eq!(quads.iter().any(|q| q.kind == QuadKind::GroupBegin), group);
        let marker = quads.iter().find(|q| q.kind == QuadKind::Sprites).unwrap();
        assert_eq!(marker.color.a, if group { 1. } else { 0.5 });
    }
}

#[test]
fn transformed_canvas_culls_streamed_sprites_against_parent_clip() {
    let mut core = Core::new();
    let sheet = core.resources.add_image(1, 1, vec![255; 4]);
    let layer = Drawing::record(|p| {
        p.sprites_flat(
            sheet,
            &[0., 0., 1., 1., 4., 4.],
            &[0., 1., 1., 0., 80., 80.],
        )
    })
    .unwrap();
    let mut ui = core.frame(VIEW, 1.);
    ui.open(NodeSpec::column().size(20., 20.).clip());
    ui.canvas(&[layer], NodeSpec::column().size(100., 100.).scale(0.9));
    ui.close();
    ui.finish();
    let dl = core.output().0;
    assert_eq!(dl.quads.len(), 1);
    assert!(dl.clip_of(&dl.quads[0]).turned());
}

#[test]
fn a_fully_faded_canvas_defers_sprite_resources_until_visible() {
    let mut core = Core::new();
    core.set_compact_sprites(true);
    let sheet = core.resources.add_image(1, 1, vec![255; 4]);
    let layer = Drawing::record(|p| {
        p.sprites_flat(sheet, &[0., 0., 1., 1., 4., 4.], &[0., 1., 1.].repeat(1024));
    })
    .unwrap();
    for (parent, canvas, visible) in [(1., 0., false), (0., 1., false), (1., 0.5, true)] {
        let mut ui = core.frame(VIEW, 1.);
        ui.open(NodeSpec::column().fill().opacity(parent));
        ui.canvas(
            std::slice::from_ref(&layer),
            NodeSpec::row().fill().opacity(canvas),
        );
        ui.close();
        ui.finish();
        let (dl, atlas) = core.output();
        assert_eq!(atlas.has_image(sheet), visible);
        assert_eq!(dl.sprite_draws.len(), usize::from(visible));
    }
}

#[test]
fn rotated_canvas_under_an_offscreen_parent_needs_no_sheet() {
    let mut core = Core::new();
    core.set_compact_sprites(true);
    let id = core.resources.add_image(1, 1, vec![255; 4]);
    let layer = Drawing::record(|p| {
        p.sprites_flat(id, &[0., 0., 1., 1., 4., 4.], &[0., 20., 70.].repeat(1024));
    })
    .unwrap();
    for left in [110., 20.] {
        let mut ui = core.frame(VIEW, 1.);
        ui.configure_root(NodeSpec::column().fill().padding(kui_core::Edges {
            l: left,
            ..Default::default()
        }));
        ui.open(NodeSpec::column().size(100., 100.).clip());
        ui.canvas(
            std::slice::from_ref(&layer),
            NodeSpec::column().size(100., 100.).rotate(0.125),
        );
        ui.close();
        ui.finish();
        let (dl, atlas) = core.output();
        assert_eq!(atlas.has_image(id), left < VIEW.w);
        assert_eq!(dl.sprite_draws.len(), usize::from(left < VIEW.w));
    }
}

#[test]
fn viewport_culling_uses_the_transformed_canvas_at_device_scale() {
    let mut core = Core::new();
    core.set_compact_sprites(true);
    let sheet = core.resources.add_image(1, 1, vec![255; 4]);
    let layer = Drawing::record(|p| {
        p.sprites_flat(
            sheet,
            &[0., 0., 1., 1., 4., 4.],
            &[0., 110., 10.].repeat(1024),
        );
    })
    .unwrap();
    // x=110 is inside the canvas but beyond the viewport. Halving the
    // canvas about its center brings the sprites back to x=95.
    for (scale, visible) in [(1., false), (0.5, true)] {
        let mut ui = core.frame(VIEW, 2.);
        ui.canvas(
            std::slice::from_ref(&layer),
            NodeSpec::column().size(160., 80.).scale(scale),
        );
        ui.finish();
        let (dl, atlas) = core.output();
        assert_eq!(atlas.has_image(sheet), visible);
        assert_eq!(dl.sprite_draws.len(), usize::from(visible));
    }
}

#[test]
fn hidden_streams_do_not_upload_their_sheet_until_a_visible_draw() {
    let mut core = Core::new();
    core.set_compact_sprites(true);
    let sheet = core.resources.add_image(1, 1, vec![255; 4]);
    for (crop, x, visible) in [(0., -20., false), (1., 0., false), (0., 0., true)] {
        let layer = Drawing::record(|p| {
            p.sprites_flat(
                sheet,
                &[crop, 0., 1., 1., 1., 1.],
                &[0., x, 0.].repeat(1024),
            );
        })
        .unwrap();
        let mut ui = core.frame(VIEW, 1.);
        ui.canvas(&[layer], NodeSpec::column().fill());
        ui.finish();
        let (dl, atlas) = core.output();
        assert_eq!(atlas.has_image(sheet), visible);
        assert_eq!(dl.sprite_draws.len(), usize::from(visible));
    }
}

#[test]
fn invisible_streams_do_not_capture_host_input_at_the_compact_threshold() {
    use kui_core::{SpriteFrame, SpriteInstance, testing::hover};
    let mut core = Core::new();
    core.arm_host_hit();
    let sheet = core.resources.add_image(2, 1, vec![255; 8]);
    for compact in [false, true] {
        core.set_compact_sprites(compact);
        for n in [1023, 1024] {
            for (x, width, painted) in [(-50., 2, false), (1., 2, true), (1., 1, false)] {
                let layer = Drawing::record(|p| {
                    p.sprites(
                        sheet,
                        [SpriteFrame {
                            src: [1, 0, 1, 1],
                            size: Size::new(4., 4.),
                        }],
                        vec![
                            SpriteInstance {
                                frame: 0,
                                position: Vec2::new(x, 1.)
                            };
                            n
                        ],
                    )
                })
                .unwrap();
                assert!(core.update_image(sheet, width, 1, vec![255; 4 * width as usize]));
                let mut ui = core.frame(VIEW, 1.);
                ui.canvas(&[layer], NodeSpec::column().fill());
                ui.finish();
                hover(&mut core, Vec2::new(5., 5.));
                assert_eq!(core.hit(5., 5.).is_some(), painted);
                assert_eq!(core.pointer_wants(), painted);
                assert_eq!(core.output().0.quads.is_empty(), !painted);
            }
        }
    }
}

#[test]
fn painted_canvas_blocks_the_host_unless_it_opts_out() {
    use kui_core::{HostHit, testing::hover};
    let mut core = Core::new();
    core.arm_host_hit();
    let drawn = Drawing::record(|p| p.rect(Rect::new(0., 0., 100., 100.), Color::WHITE)).unwrap();
    for (drawing, hit, blocks) in [
        (drawn.clone(), HostHit::Auto, true),
        (drawn, HostHit::Pass, false),
        (Drawing::default(), HostHit::Auto, false),
    ] {
        let mut ui = core.frame(VIEW, 1.);
        ui.canvas(&[drawing], NodeSpec::column().fill().host_hit(hit));
        ui.finish();
        hover(&mut core, Vec2::new(5., 5.));
        assert_eq!(core.hit(5., 5.).is_some(), blocks);
        assert_eq!(core.pointer_wants(), blocks);
    }
}
