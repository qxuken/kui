//! A frame only an animation of the core's asks for, built from the last
//! tree rather than from the view (backlog C138): `Core::reframe`.

use kui_core::{Color, Core, FrameCause, Keyframe, NodeSpec, Size, Transition};

fn view() -> Size {
    Size::new(200.0, 100.0)
}

/// A pulsing box and a plain one; `read_clock` has the view read the
/// frame clock, as a view animating by hand does.
fn build(core: &mut Core, now: f64, read_clock: bool) {
    core.set_time(now);
    let mut ui = core.frame(view(), 1.0);
    ui.configure_root(NodeSpec::column().fill());
    if read_clock {
        let _ = ui.core().now();
    }
    ui.leaf_keyed(
        "pulse",
        NodeSpec::column()
            .size(40.0, 40.0)
            .bg(Color::hex(0x000000ff))
            .transition_with(Transition::ms(1000.0))
            .keyframes(vec![Keyframe::default().at(0.5).bg(Color::hex(0xffffffff))]),
    );
    ui.leaf_keyed(
        "still",
        NodeSpec::column()
            .size(40.0, 40.0)
            .bg(Color::hex(0x00ff00ff)),
    );
    ui.finish();
}

/// The pulse's colour as drawn: the first 40 px quad's red.
fn pulse_red(core: &mut Core) -> f32 {
    let (dl, _) = core.output();
    dl.quads
        .iter()
        .find(|q| q.rect.w == 40.0 && q.rect.y == 0.0)
        .map_or(-1.0, |q| q.color.r)
}

#[test]
fn an_animation_frame_is_built_from_the_last_tree_with_the_cycle_sampled_again() {
    let mut core = Core::new();
    build(&mut core, 0.0, false);
    // Nothing is kept until a driver asks: the first ask is refused.
    assert!(!core.reframe(view(), 1.0));
    // A frame needs a frame owed by the animation before it.
    build(&mut core, 0.05, false);
    let before = pulse_red(&mut core);
    core.set_time(0.5);
    assert!(
        core.reframe(view(), 1.0),
        "only the cycle asks: built again"
    );
    let after = pulse_red(&mut core);
    assert!(
        after > before + 0.3,
        "the cycle sampled at the new clock: {before} → {after}"
    );
    assert!(core.owed().cycle, "and it still owes the next");
    // Again, and again: a frame built again may be built again.
    core.set_time(0.9);
    assert!(core.reframe(view(), 1.0));
    assert!(pulse_red(&mut core) < after, "on its way back");
    // The plain box is still there.
    let (dl, _) = core.output();
    assert!(
        dl.quads
            .iter()
            .any(|q| q.color.g > 0.99 && q.color.r == 0.0)
    );
}

#[test]
fn a_frame_something_else_asks_for_runs_the_view() {
    let mut core = Core::new();
    build(&mut core, 0.0, false);
    assert!(!core.reframe(view(), 1.0));
    build(&mut core, 0.05, false);
    core.set_time(0.1);
    core.note_frame_cause(FrameCause::WAKE);
    assert!(!core.reframe(view(), 1.0), "a wake is the app's");
    // Nor a resize.
    build(&mut core, 0.15, false);
    core.set_time(0.2);
    assert!(!core.reframe(Size::new(300.0, 100.0), 1.0));
}

#[test]
fn a_view_that_read_the_clock_runs_again() {
    let mut core = Core::new();
    build(&mut core, 0.0, true);
    assert!(!core.reframe(view(), 1.0));
    build(&mut core, 0.05, true);
    core.set_time(0.1);
    assert!(!core.reframe(view(), 1.0), "the clock never reads the same");
}

#[test]
fn a_view_writing_a_shared_image_runs_again_after_another_window_draws() {
    let session = kui_core::Session::new();
    let mut a = Core::new_in(&session);
    let mut b = Core::new_in(&session);
    let sheet = a.resources.add_image(1, 1, vec![0; 4]);
    build(&mut a, 0., false);
    assert!(!a.reframe(view(), 1.));
    for (step, recycle) in [false, true].into_iter().enumerate() {
        a.set_time(0.1 + step as f64 * 0.2);
        let mut ui = a.frame(view(), 1.);
        let red = [255, 0, 0, 255];
        if recycle {
            assert!(
                ui.core()
                    .update_image_with(sheet, 1, 1, |p| p.copy_from_slice(&red))
            );
        } else {
            assert!(ui.core().update_image(sheet, 1, 1, red.to_vec()));
        }
        ui.image(sheet, NodeSpec::column().size(10., 10.));
        ui.leaf_keyed(
            "pulse",
            NodeSpec::column()
                .size(40., 40.)
                .transition_with(Transition::ms(1000.))
                .keyframes(vec![Keyframe::default().at(0.5).bg(Color::WHITE)]),
        );
        ui.finish();
        assert!(a.owed().cycle);
        assert_eq!(a.output().0.texture_pixels[0].rgba.as_slice(), red);
        assert!(b.update_image(sheet, 1, 1, vec![0, 0, 255, 255]));
        a.set_time(0.2 + step as f64 * 0.2);
        assert!(
            !a.reframe(view(), 1.),
            "replaying would show window B's blue pixels"
        );
    }
}

#[test]
fn nothing_animating_keeps_nothing() {
    let mut core = Core::new();
    let frame = |core: &mut Core| {
        let mut ui = core.frame(view(), 1.0);
        ui.leaf_keyed("still", NodeSpec::column().size(40.0, 40.0));
        ui.finish();
    };
    frame(&mut core);
    frame(&mut core);
    assert!(!core.reframe(view(), 1.0));
}

#[test]
fn a_frame_built_again_reports_no_layout_or_range_that_did_not_move() {
    // A frame built again lays out under the number of the build it
    // repeats, and every `on_layout` and `on_range` node was reported
    // again as new on it (backlog F259): a Kit chart hearing its own
    // layout drew fresh on every view after a glide frame.
    use kui_core::{EventKind, Value};
    let build = |core: &mut Core, now: f64| {
        core.set_time(now);
        let mut ui = core.frame(view(), 1.0);
        ui.configure_root(NodeSpec::column().fill());
        ui.leaf_keyed(
            "pulse",
            NodeSpec::column()
                .size(40.0, 40.0)
                .bg(Color::hex(0x000000ff))
                .transition_with(Transition::ms(1000.0))
                .keyframes(vec![Keyframe::default().at(0.5).bg(Color::hex(0xffffffff))]),
        );
        ui.with_keyed(
            "rows",
            NodeSpec::column()
                .size(100.0, 40.0)
                .on_range(Value::str("rows"))
                .on_layout("laid"),
            |ui| {
                for i in 0..2u64 {
                    ui.open_indexed(i, NodeSpec::row().size(100.0, 20.0));
                    ui.close();
                }
            },
        );
        ui.finish();
    };
    let heard = |core: &mut Core| -> usize {
        core.take_pending_events()
            .iter()
            .filter(|e| e.event == EventKind::Layout || e.event == EventKind::Range)
            .count()
    };
    let mut core = Core::new();
    build(&mut core, 0.0);
    assert_eq!(heard(&mut core), 2, "the first frame reports both");
    assert!(!core.reframe(view(), 1.0));
    build(&mut core, 0.05);
    assert_eq!(
        heard(&mut core),
        0,
        "a build that moved nothing reports nothing"
    );
    core.set_time(0.5);
    assert!(
        core.reframe(view(), 1.0),
        "only the cycle asks: built again"
    );
    assert_eq!(heard(&mut core), 0, "nor does a frame built again");
    core.set_time(0.6);
    assert!(core.reframe(view(), 1.0));
    build(&mut core, 0.7);
    assert_eq!(heard(&mut core), 0, "nor the build after it");
}

/// Build the same view twice, then advance one core by replay and one by
/// full builds. Read both outputs at each clock, including the warm frame.
fn paired(
    mut declare: impl FnMut(&mut kui_core::Ui<'_>),
    mut check: impl FnMut(&mut Core, &mut Core),
) {
    let (mut full, mut replay) = (Core::new(), Core::new());
    let mut draw = |c: &mut Core, t| {
        c.set_time(t);
        let mut ui = c.frame(view(), 1.);
        ui.leaf_keyed(
            "pulse",
            NodeSpec::column()
                .size(20., 20.)
                .bg(Color::hex(0xff0000ff))
                .on_click("click")
                .label("pulse")
                .transition_with(Transition::ms(1000.))
                .keyframes(vec![Keyframe::default().at(0.5).width(100.)]),
        );
        declare(&mut ui);
        ui.finish();
    };
    for c in [&mut full, &mut replay] {
        c.arm_host_hit();
        c.set_perf_recording(true);
        draw(c, 0.);
        assert!(!c.reframe(view(), 1.));
        draw(c, 0.05);
    }
    check(&mut full, &mut replay);
    for t in [0.25, 0.5] {
        draw(&mut full, t);
        replay.set_time(t);
        assert!(replay.reframe(view(), 1.));
        check(&mut full, &mut replay);
    }
    for c in [&mut full, &mut replay] {
        c.take_pending_events();
        c.set_focused(!c.env.focused);
    }
    assert_eq!(
        full.take_pending_events().len(),
        replay.take_pending_events().len()
    );
}

#[test]
fn window_handlers_survive_replay() {
    paired(
        |ui| ui.window_events(kui_core::WindowEvents::default().on_focus("focus")),
        |a, b| {
            assert!(a.window_events().is_some());
            assert!(b.window_events().is_some());
        },
    );
}

#[test]
fn replay_keeps_a_loop_until_a_real_unmount() {
    use kui_core::{AudioCommand, AudioSpec};
    let mut c = Core::new();
    let sound = c.resources.add_sound(vec![0; 4]);
    for i in 0..4 {
        c.set_time(i as f64 / 10.);
        if i < 2 {
            assert!(!c.reframe(view(), 1.));
            let mut ui = c.frame(view(), 1.);
            ui.audio_keyed("music", AudioSpec::new(sound).looped());
            ui.leaf(
                NodeSpec::column()
                    .size(20., 20.)
                    .bg(Color::hex(0x000000ff))
                    .transition_with(Transition::ms(1000.))
                    .keyframes(vec![Keyframe::default().at(0.5).bg(Color::hex(0xffffffff))]),
            );
            ui.finish();
        } else {
            assert!(c.reframe(view(), 1.));
        }
        let commands = c.take_audio_commands();
        if i == 0 {
            assert!(matches!(commands.as_slice(), [AudioCommand::Play { .. }]));
        } else {
            assert!(commands.is_empty(), "{commands:?}");
        }
    }
    c.frame(view(), 1.).finish();
    assert!(matches!(
        c.take_audio_commands().as_slice(),
        [AudioCommand::Stop { .. }]
    ));
    c.frame(view(), 1.).finish();
    assert!(c.take_audio_commands().is_empty());
}

#[test]
fn replay_matches_placed_shapes_and_hits() {
    use kui_core::{Path, Stroke, Vec2};
    paired(
        |ui| {
            let color = Color::hex(0xff0000ff);
            let spec = || {
                NodeSpec::default()
                    .bg(color)
                    .on_click("shape")
                    .transition_with(Transition::ms(1000.))
            };
            ui.line_keyed(
                "line",
                Vec2::new(120., 10.),
                Vec2::new(160., 50.),
                Stroke::new(2., color),
                spec(),
            );
            ui.polygon_keyed(
                "polygon",
                &[
                    Vec2::new(20., 40.),
                    Vec2::new(50., 40.),
                    Vec2::new(20., 80.),
                ],
                spec(),
            );
            ui.path_keyed(
                "path",
                &Path::parse("M80 40 H110 V80 H80 Z").unwrap(),
                spec(),
            );
        },
        |a, b| {
            let geometry = |c: &Core| {
                c.drawn()
                    .0
                    .quads
                    .iter()
                    .map(|q| (q.kind, q.rect, q.color, q.clip))
                    .collect::<Vec<_>>()
            };
            assert_eq!(geometry(a), geometry(b));
            assert_eq!(a.drawn().0.clips, b.drawn().0.clips);
            for (x, y) in [(140., 30.), (25., 45.), (90., 60.)] {
                assert!(a.hit(x, y).is_some());
                assert_eq!(a.hit(x, y), b.hit(x, y));
            }
        },
    );
}

#[test]
fn replay_publishes_fresh_bounds_and_trace_ids() {
    paired(
        |_| {},
        |a, b| {
            let width = |c: &mut Core| {
                c.access_tree()
                    .nodes
                    .iter()
                    .find(|n| n.role == kui_core::Role::Button)
                    .unwrap()
                    .rect
                    .w
            };
            assert_eq!(width(a), width(b));
            let frames = |c: &mut Core| {
                let trace = c.perf_trace_read();
                let timeline = trace.timeline();
                let explorer = kui_trace::query::Explorer::new(&trace, &timeline);
                for (i, f) in timeline.frames.iter().enumerate() {
                    assert_eq!(explorer.frame_index(f.frame), Some(i));
                }
                timeline.frames.iter().map(|f| f.frame).collect::<Vec<_>>()
            };
            assert_eq!(frames(a), frames(b));
        },
    );
}

#[test]
fn a_second_window_cannot_validate_a_stale_root() {
    use kui_core::{
        Color, Core, Extension, Extensions, Instance, Keyframe, NodeSpec, Size, Transition, Ui,
        UiEvent, Value, WindowId,
    };
    use std::{cell::Cell, rc::Rc};
    struct Root(Rc<Cell<u64>>);
    impl Extension for Root {
        fn name(&self) -> &str {
            "revision"
        }
        fn root_state(&self) -> Option<u64> {
            Some(self.0.get())
        }
        fn view(&mut self, _: &Instance<'_>, ui: &mut Ui<'_>) -> Result<(), String> {
            ui.leaf(
                NodeSpec::column()
                    .size(self.0.get() as f32 * 40., 30.)
                    .bg(Color::hex(0xdd0000ff)),
            );
            Ok(())
        }
        fn on_event(&mut self, _: &UiEvent) -> Vec<Value> {
            vec![]
        }
    }

    let mut a = Core::new();
    let mut b = Core::new_in(a.session());
    b.env.window.id = WindowId(1);
    let rev = Rc::new(Cell::new(1));
    let mut ext = Box::<Extensions>::default();
    ext.push(Box::new(Root(rev.clone()))).unwrap();
    let s = Size::new(640., 480.);
    let build = |c: &mut Core, t: f64, mut ext: &mut Box<Extensions>| {
        c.set_time(t);
        let mut ui = c.frame_with(s, 1., &mut ext);
        ui.leaf(
            NodeSpec::column()
                .size(20., 20.)
                .bg(Color::hex(0x000000ff))
                .transition_with(Transition::ms(1000.))
                .keyframes(vec![Keyframe::default().at(0.5).bg(Color::hex(0xffffffff))]),
        );
        ui.finish();
    };
    let width = |c: &Core| c.drawn().0.quads.last().unwrap().rect.w;
    build(&mut a, 0., &mut ext);
    assert!(!a.reframe(s, 1.));
    build(&mut a, 0.05, &mut ext);
    rev.set(2);
    assert!(!ext.roots_unchanged());
    build(&mut b, 0.1, &mut ext);
    assert_eq!(width(&b), 80.);
    assert!(ext.roots_unchanged_for(b.env.window.id));
    assert!(!ext.roots_unchanged_for(a.env.window.id));
    assert!(!ext.roots_unchanged());
    build(&mut a, 0.2, &mut ext);
    assert!(ext.roots_unchanged());
    assert_eq!(width(&a), 80.);
    ext.forget_window(b.env.window.id);
    assert!(!ext.roots_unchanged_for(b.env.window.id));
    assert!(ext.roots_unchanged_for(a.env.window.id));
    rev.set(3);
    build(&mut a, 0.3, &mut ext);
    build(&mut b, 0.4, &mut ext);
    assert!(ext.roots_unchanged());
    assert_eq!(width(&b), 120.);
}

#[test]
fn rebuilt_tree_rebinds_transition_indices_after_insertion() {
    let mut c = Core::new();
    for (i, t) in [0., 0.05, 0.1].into_iter().enumerate() {
        c.set_time(t);
        if i == 0 {
            assert!(!c.reframe(view(), 1.));
        }
        let mut ui = c.frame(view(), 1.);
        if i == 2 {
            ui.leaf_keyed(
                "added",
                NodeSpec::column().size(5., 5.).bg(Color::hex(0x00ff00ff)),
            );
        }
        ui.leaf_keyed(
            "animated",
            NodeSpec::column()
                .size(20., 20.)
                .bg(Color::hex(0xff0000ff))
                .transition_with(Transition::ms(1000.))
                .keyframes(vec![Keyframe::default().at(0.5).width(100.)]),
        );
        ui.finish();
    }
    c.set_time(0.5);
    assert!(c.reframe(view(), 1.));
    let q = &c.drawn().0.quads;
    assert_eq!((q[0].rect.w, q[1].rect.w), (5., 100.));
}
