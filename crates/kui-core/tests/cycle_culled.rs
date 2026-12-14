//! A keyframe cycle whose node the frame culled owes no frame (backlog
//! C137): a pulse scrolled out of its scroller stops asking for frames at
//! the display's rate, and is sampled again — and asks again — the frame
//! that brings it back.

use kui_core::{Color, Core, Key, Keyframe, NodeSpec, Size, Sizing, Transition, Vec2};

/// A 100 px scroller holding `above` px of rows, then a 20 px node whose
/// keyframes are `frames`, then more rows. Returns the scroller's key.
fn frame(core: &mut Core, now: f64, above: f32, frames: Vec<Keyframe>) -> Key {
    core.set_time(now);
    let mut ui = core.frame(Size::new(200.0, 300.0), 1.0);
    ui.configure_root(NodeSpec::column().fill());
    let page = ui.with_keyed(
        "page",
        NodeSpec::column()
            .width(Sizing::Fixed(200.0))
            .height(Sizing::Fixed(100.0))
            .scroll_y(),
        |ui| {
            ui.leaf(NodeSpec::column().size(10.0, above));
            ui.leaf_keyed(
                "pulse",
                NodeSpec::column()
                    .size(20.0, 20.0)
                    .bg(Color::WHITE)
                    .transition_with(Transition::ms(800.0))
                    .keyframes(frames),
            );
            ui.leaf(NodeSpec::column().size(10.0, 1000.0));
        },
    );
    ui.finish();
    page
}

fn pulse() -> Vec<Keyframe> {
    vec![Keyframe::default().at(0.5).bg(Color::hex(0xd43b3bff))]
}

#[test]
fn a_pulse_in_view_owes_frames() {
    let mut core = Core::new();
    frame(&mut core, 0.0, 10.0, pulse());
    assert!(core.owed().cycle, "a cycle on screen runs");
}

#[test]
fn a_pulse_scrolled_out_owes_none_and_runs_again_when_it_comes_back() {
    let mut core = Core::new();
    let page = frame(&mut core, 0.0, 300.0, pulse());
    assert!(!core.owed().cycle, "out of the scroller: no frame owed");
    assert!(!core.animating());
    core.set_scroll(page, Vec2::new(0.0, 280.0));
    frame(&mut core, 0.1, 300.0, pulse());
    frame(&mut core, 0.2, 300.0, pulse());
    assert!(core.owed().cycle, "scrolled back into view, it runs");
}

#[test]
fn a_cycle_that_moves_its_node_counts_where_its_stops_reach() {
    // Just below the scroller's edge, but its stops carry it 40 px up.
    let mut core = Core::new();
    frame(
        &mut core,
        0.0,
        110.0,
        vec![Keyframe::default().at(0.5).dy(-40.0)],
    );
    assert!(core.owed().cycle, "its stops bring it into view");
}

#[test]
fn a_cycle_of_a_size_always_counts() {
    // Laid out above what is on screen, a height that cycles moves what
    // is drawn below it.
    let mut core = Core::new();
    frame(
        &mut core,
        0.0,
        300.0,
        vec![Keyframe::default().at(0.5).height(Sizing::Fixed(40.0))],
    );
    assert!(core.owed().cycle);
}

#[test]
fn a_late_layout_cycle_is_found_after_many_clipped_colors() {
    for layout in [false, true] {
        let mut core = Core::new();
        core.set_time(0.0);
        let mut ui = core.frame(Size::new(100., 100.), 1.);
        ui.configure_root(NodeSpec::column().fill().clip());
        ui.leaf_keyed("spacer", NodeSpec::column().size(10., 200.));
        for i in 0..512 {
            let frames = if layout && i == 511 {
                vec![Keyframe::default().at(0.5).width(2.)]
            } else {
                pulse()
            };
            ui.leaf_indexed(
                i,
                NodeSpec::column()
                    .size(1., 1.)
                    .bg(Color::WHITE)
                    .transition_with(Transition::ms(800.))
                    .keyframes(frames),
            );
        }
        ui.finish();
        assert!(core.drawn().0.quads.is_empty());
        assert_eq!(core.owed().cycle, layout);
    }
}

#[test]
fn a_rotated_pulse_outside_the_window_can_sleep() {
    let mut core = Core::new();
    for (i, above) in [300., 5.].into_iter().enumerate() {
        core.set_time(i as f64);
        let mut ui = core.frame(Size::new(100., 100.), 1.);
        ui.configure_root(NodeSpec::column().fill());
        ui.leaf(NodeSpec::column().size(5., above));
        ui.leaf_keyed(
            "pulse",
            NodeSpec::column()
                .size(20., 20.)
                .rotate(0.125)
                .bg(Color::WHITE)
                .transition_with(Transition::ms(800.))
                .keyframes(pulse()),
        );
        ui.finish();
        assert_eq!(core.owed().cycle, i == 1);
    }
}

#[test]
fn a_hidden_parent_does_not_suppress_a_child_that_can_move_into_view() {
    let mut core = Core::new();
    core.set_time(0.);
    let mut ui = core.frame(Size::new(100., 100.), 1.);
    ui.configure_root(NodeSpec::column().fill().clip());
    ui.leaf(NodeSpec::column().size(5., 110.));
    let animated = || {
        NodeSpec::column()
            .size(20., 20.)
            .bg(Color::WHITE)
            .transition_with(Transition::ms(800.))
    };
    ui.with_keyed("parent", animated().keyframes(pulse()), |ui| {
        ui.leaf_keyed(
            "child",
            animated().keyframes(vec![Keyframe::default().at(0.5).dy(-40.)]),
        );
    });
    ui.finish();
    assert!(core.owed().cycle);
}

#[test]
fn a_pulse_clipped_inside_a_rotated_parent_stays_hidden() {
    let mut core = Core::new();
    core.set_time(0.);
    let mut ui = core.frame(Size::new(200., 200.), 1.);
    ui.configure_root(NodeSpec::column().fill().pad(40.));
    ui.with_keyed(
        "card",
        NodeSpec::column().size(50., 50.).rotate(0.125).clip(),
        |ui| {
            ui.leaf(NodeSpec::column().size(10., 60.));
            ui.leaf_keyed(
                "pulse",
                NodeSpec::column()
                    .size(20., 20.)
                    .bg(Color::WHITE)
                    .transition_with(Transition::ms(800.))
                    .keyframes(pulse()),
            );
        },
    );
    ui.finish();
    assert!(!core.owed().cycle);
}

#[test]
fn an_offscreen_box_keeps_cycling_while_its_rotated_shadow_is_visible() {
    let mut core = Core::new();
    core.set_time(0.);
    let mut ui = core.frame(Size::new(100., 100.), 1.);
    ui.configure_root(NodeSpec::column().fill());
    ui.leaf(NodeSpec::column().size(5., 110.));
    ui.leaf_keyed(
        "pulse",
        NodeSpec::column()
            .size(20., 20.)
            .rotate(0.5)
            .shadow_y(40.)
            .shadow_color(Color::WHITE)
            .transition_with(Transition::ms(800.))
            .keyframes(vec![Keyframe::default().at(0.5).opacity(0.)]),
    );
    ui.finish();
    let dl = core.drawn().0;
    let shadow = dl
        .quads
        .iter()
        .find(|q| q.kind == kui_core::QuadKind::Shadow)
        .unwrap();
    let shown = dl.clip_of(shadow).shown(shadow.rect);
    assert!(shown.y > 0. && shown.y + shown.h < 100., "{shown:?}");
    assert!(core.owed().cycle);
}

#[test]
fn a_zero_size_parent_can_scale_an_overflowing_child_into_view() {
    let mut core = Core::new();
    core.set_time(0.);
    let mut ui = core.frame(Size::new(100., 100.), 1.);
    ui.configure_root(NodeSpec::column().fill());
    ui.with_keyed(
        "parent",
        NodeSpec::column()
            .size(0., 0.)
            .scale(0.)
            .transition_with(Transition::ms(800.))
            .keyframes(vec![Keyframe::default().at(0.5).scale(1.)]),
        |ui| {
            ui.leaf(NodeSpec::column().size(20., 20.).bg(Color::WHITE));
        },
    );
    ui.finish();
    assert!(core.owed().cycle);
}

#[test]
fn a_shadow_clipped_to_a_line_before_rotation_can_sleep() {
    let mut core = Core::new();
    core.set_time(0.);
    let mut ui = core.frame(Size::new(300., 300.), 1.);
    ui.with_keyed(
        "card",
        NodeSpec::column().size(200., 200.).rotate(0.125).clip(),
        |ui| {
            // The top left corner rotates above the window. The shadow
            // would land inside, but lies entirely beyond the card's right edge.
            ui.leaf_keyed(
                "pulse",
                NodeSpec::column()
                    .size(20., 20.)
                    .shadow_x(210.)
                    .shadow_color(Color::WHITE)
                    .transition_with(Transition::ms(800.))
                    .keyframes(vec![Keyframe::default().at(0.5).opacity(0.)]),
            );
        },
    );
    ui.finish();
    assert!(!core.owed().cycle);
}
