//! Layout as data: an `on_layout` node reports the rect layout gave it —
//! on its first frame and whenever it changes, never on a frame that left
//! it alone — through the same pending queue a `resize` uses.

use kui_core::{Core, Easing, InputEvent, Key, NodeSpec, Size, Transition, UiEvent, Value};

/// A row root with an optional 50px spacer before a keyed `panel` of
/// `panel_w` px; returns the panel's key.
fn frame(core: &mut Core, panel_w: f32, spacer: bool, tag: Value, slide: bool) -> Key {
    let mut ui = core.frame(Size::new(400.0, 300.0), 1.0);
    ui.configure_root(NodeSpec::row().fill());
    if spacer {
        ui.leaf_keyed("spacer", NodeSpec::column().width(50.0).grow_height());
    }
    let mut spec = NodeSpec::column()
        .width(panel_w)
        .grow_height()
        .on_layout(tag);
    if slide {
        spec = spec
            .transition_with(Transition::ms(100.0).easing(Easing::Linear))
            .slide();
    }
    let key = ui.leaf_keyed("panel", spec);
    ui.finish();
    key
}

/// `(x, y, w, h)` of every layout event in `evs`.
fn rects(evs: &[UiEvent]) -> Vec<(f64, f64, f64, f64)> {
    evs.iter()
        .filter(|ev| ev.event.name() == "layout")
        .map(|ev| {
            let f = |k| {
                ev.data()
                    .and_then(|d| d.get(k))
                    .and_then(Value::as_float)
                    .unwrap()
            };
            (f("x"), f("y"), f("w"), f("h"))
        })
        .collect()
}

#[test]
fn first_sight_reports_the_rect_then_silence() {
    let mut core = Core::new();
    let panel = frame(&mut core, 100.0, false, Value::str("panel"), false);
    let evs = core.take_pending_events();
    assert_eq!(rects(&evs), [(0.0, 0.0, 100.0, 300.0)]);
    let ev = &evs[0];
    assert_eq!(ev.key, panel);
    assert_eq!(ev.payload.get_str("tag"), Some("panel"));
    // The parent rect rides along, as it does on drag events.
    let parent = ev
        .data()
        .and_then(|d| d.get("parent"))
        .expect("parent rect");
    assert_eq!(parent.get_float("w"), Some(400.0));
    assert_eq!(parent.get_float("h"), Some(300.0));

    // Same layout again: nothing.
    frame(&mut core, 100.0, false, Value::str("panel"), false);
    assert!(rects(&core.take_pending_events()).is_empty());
}

#[test]
fn a_changed_rect_reports_again() {
    let mut core = Core::new();
    frame(&mut core, 100.0, false, Value::Null, false);
    core.take_pending_events();

    frame(&mut core, 150.0, false, Value::Null, false);
    assert_eq!(
        rects(&core.take_pending_events()),
        [(0.0, 0.0, 150.0, 300.0)]
    );

    // A sibling appearing before it moves it.
    frame(&mut core, 150.0, true, Value::Null, false);
    assert_eq!(
        rects(&core.take_pending_events()),
        [(50.0, 0.0, 150.0, 300.0)]
    );
}

#[test]
fn a_null_tag_leaves_tag_off_the_payload() {
    let mut core = Core::new();
    frame(&mut core, 100.0, false, Value::Null, false);
    let evs = core.take_pending_events();
    assert_eq!(evs.len(), 1);
    assert!(evs[0].payload.get("tag").is_none());
}

#[test]
fn a_node_that_leaves_and_returns_reports_again() {
    let mut core = Core::new();
    frame(&mut core, 100.0, false, Value::Null, false);
    core.take_pending_events();

    // A frame without the panel at all.
    let mut ui = core.frame(Size::new(400.0, 300.0), 1.0);
    ui.leaf(NodeSpec::column());
    ui.finish();
    assert!(rects(&core.take_pending_events()).is_empty());

    frame(&mut core, 100.0, false, Value::Null, false);
    assert_eq!(
        rects(&core.take_pending_events()),
        [(0.0, 0.0, 100.0, 300.0)]
    );
}

#[test]
fn undrained_layout_events_ride_along_with_the_next_input() {
    let mut core = Core::new();
    frame(&mut core, 100.0, false, Value::Null, false);
    let evs = core.handle_input(InputEvent::mouse_down(1));
    assert_eq!(rects(&evs).len(), 1);
    assert!(rects(&core.take_pending_events()).is_empty());
}

#[test]
fn an_easing_position_reports_every_frame_it_moves() {
    let mut core = Core::new();
    core.set_time(0.0);
    frame(&mut core, 100.0, false, Value::Null, true);
    core.take_pending_events();

    // The spacer appears: the panel's target moves to x=50 and it slides.
    core.set_time(0.0);
    frame(&mut core, 100.0, true, Value::Null, true);
    assert!(
        rects(&core.take_pending_events()).is_empty(),
        "the retarget frame itself still draws at x=0"
    );
    core.set_time(0.05);
    frame(&mut core, 100.0, true, Value::Null, true);
    assert_eq!(
        rects(&core.take_pending_events()),
        [(25.0, 0.0, 100.0, 300.0)]
    );
    core.set_time(0.2);
    frame(&mut core, 100.0, true, Value::Null, true);
    assert_eq!(
        rects(&core.take_pending_events()),
        [(50.0, 0.0, 100.0, 300.0)]
    );
    core.set_time(0.3);
    frame(&mut core, 100.0, true, Value::Null, true);
    assert!(rects(&core.take_pending_events()).is_empty(), "settled");
}

/// The inspector's reading of a frame (`Core::nodes`): off until asked,
/// then every node with its kind, label, rect and flags, in tree order.
#[test]
fn the_inspector_reads_the_frame_back_when_asked() {
    use kui_core::{NodeKind, TextStyle};
    let mut core = Core::new();
    let build = |core: &mut Core| {
        let mut ui = core.frame(Size::new(200.0, 100.0), 1.0);
        ui.text_in_keyed(
            "card",
            NodeSpec::column().pad(10.0).on_click("go"),
            "hello world",
            TextStyle::new(12.0),
        );
        ui.finish();
    };
    build(&mut core);
    assert!(
        core.nodes().is_empty(),
        "nothing is copied until a tool asks"
    );
    core.set_inspect(true);
    build(&mut core);
    let nodes = core.nodes();
    assert_eq!(nodes.len(), 3, "root, card, text");
    assert_eq!(nodes[0].depth, 0);
    assert_eq!(nodes[1].label.as_deref(), Some("card"));
    assert_eq!(nodes[1].depth, 1);
    assert!(nodes[1].flags.contains(&"click"));
    assert_eq!(
        nodes[1].role,
        Some(kui_core::Role::Button),
        "the role is the access tree's reading, derived from the click"
    );
    assert_eq!(nodes[0].role, Some(kui_core::Role::Window));
    assert_eq!(nodes[1].parent, Some(nodes[0].key));
    assert_eq!(nodes[2].kind, NodeKind::Text);
    assert_eq!(nodes[2].text.as_deref(), Some("hello world"));
    assert!(
        nodes[2].rect.x >= 10.0 && nodes[2].rect.w > 0.0,
        "laid out: {:?}",
        nodes[2].rect
    );
    core.set_inspect(false);
    assert!(core.nodes().is_empty());
}

/// The query shape of the event (backlog C26 step 2): `layout_of(key)`
/// reads the rect the last frame laid an `on_layout` node out at, during
/// the next build, with no event — the same numbers the event carries,
/// answered for that frame only, and for no other node.
#[test]
fn layout_of_reads_the_last_frames_rect_without_the_event() {
    let mut core = Core::new();
    assert_eq!(
        core.layout_of(Key::ROOT.str("panel")),
        None,
        "nothing laid out yet"
    );
    let key = frame(&mut core, 120.0, true, Value::str("p"), false);
    let evs = core.take_pending_events();
    assert_eq!(rects(&evs), vec![(50.0, 0.0, 120.0, 300.0)]);
    let r = core.layout_of(key).expect("kept for the on_layout key");
    assert_eq!((r.x, r.y, r.w, r.h), (50.0, 0.0, 120.0, 300.0));
    assert_eq!(
        core.layout_of(Key::ROOT.str("spacer")),
        None,
        "no on_layout, no rect"
    );
    // A frame that leaves it in place posts nothing and still answers;
    // one that moves it answers the new rect; and the answer is readable
    // during a build, describing the previous frame.
    frame(&mut core, 120.0, true, Value::str("p"), false);
    assert!(rects(&core.take_pending_events()).is_empty());
    assert_eq!(core.layout_of(key).map(|r| r.x), Some(50.0));
    frame(&mut core, 120.0, false, Value::str("p"), false);
    assert_eq!(core.layout_of(key).map(|r| r.x), Some(0.0));
    // A frame that stops declaring `on_layout` is the last frame as soon
    // as it is finished: during its build the answer is still the frame
    // before's; read between frames after it — where an event handler
    // reads — the node is gone, and it stays gone.
    let mut ui = core.frame(Size::new(400.0, 300.0), 1.0);
    assert_eq!(
        ui.layout_of(key).map(|r| r.x),
        Some(0.0),
        "during the build it is the frame before"
    );
    ui.leaf_keyed("panel", NodeSpec::column().width(10.0));
    ui.finish();
    assert_eq!(core.layout_of(key), None, "gone once that frame finished");
    let mut ui = core.frame(Size::new(400.0, 300.0), 1.0);
    assert_eq!(ui.layout_of(key), None);
    ui.leaf_keyed("panel", NodeSpec::column().width(10.0));
    ui.finish();
    assert_eq!(core.layout_of(key), None);
}

/// A still node's `on_layout` is silent on every frame that leaves its rect
/// alone, however many of them an animation inside it or beside it asks
/// for (backlog C124): Kit's under-way progress track, a keyframe loop
/// sliding a bar across it under `clip`, a sibling easing its width, and
/// the frames those owe one after another.
#[test]
fn a_still_track_is_silent_while_its_bar_and_its_sibling_animate() {
    use kui_core::keyframes::Keyframe;
    let build = |core: &mut Core, now: f64, wide: bool| {
        core.set_time(now);
        let mut ui = core.frame(Size::new(400.0, 300.0), 2.0);
        ui.configure_root(NodeSpec::column().fill().pad(20.0));
        ui.leaf_keyed(
            "spinner",
            NodeSpec::row()
                .width(if wide { 200.0 } else { 40.0 })
                .height(10.0)
                .transition_with(Transition::ms(400.0).easing(Easing::Linear)),
        );
        ui.with_keyed(
            "track",
            NodeSpec::row()
                .grow_width()
                .height(4.0)
                .clip()
                .on_layout("track"),
            |ui| {
                ui.leaf(
                    NodeSpec::row()
                        .width(100.0)
                        .grow_height()
                        .transition_with(Transition::ms(1400.0).easing(Easing::Linear))
                        .keyframes(vec![
                            Keyframe::default().dx(-100.0),
                            Keyframe::default().dx(360.0),
                        ]),
                );
            },
        );
        ui.finish();
    };
    let mut core = Core::new();
    build(&mut core, 0.0, false);
    assert_eq!(rects(&core.take_pending_events()).len(), 1, "first sight");
    let mut fired = 0;
    for f in 1..=120 {
        build(&mut core, f as f64 / 60.0, f > 30);
        assert!(core.animating(), "the loop keeps frames coming");
        fired += rects(&core.take_pending_events()).len();
    }
    assert_eq!(fired, 0, "the track never moved, so it never reported");
}

#[test]
fn tracked_geometry_wakes_only_on_change_and_preserves_explicit_events() {
    let mut core = Core::new();
    let build = |core: &mut Core, width, spec: NodeSpec| {
        let mut ui = core.frame(Size::new(400., 300.), 1.);
        let key = ui.leaf_keyed("panel", spec.size(width, 10.));
        ui.layout_of(key);
        ui.finish();
        key
    };
    for (w, wake) in [(20., true), (20., false), (25., true), (25., false)] {
        let key = build(&mut core, w, NodeSpec::row().track_layout());
        assert_eq!(core.layout_of(key).unwrap().w, w);
        assert_eq!(core.owed().requested, wake);
        assert!(rects(&core.take_pending_events()).is_empty());
        assert!(core.take_warnings().is_empty());
    }
    // Adding a listener to a tracked key must deliver its initial rect.
    build(
        &mut core,
        25.,
        NodeSpec::row().track_layout().on_layout(Value::Null),
    );
    assert_eq!(rects(&core.take_pending_events()), [(0., 0., 25., 10.)]);
    let key = build(&mut core, 25., NodeSpec::row());
    assert_eq!(core.layout_of(key), None);
    build(&mut core, 25., NodeSpec::row().track_layout());
    assert!(core.owed().requested);
    assert!(rects(&core.take_pending_events()).is_empty());
}

#[test]
fn replayed_nodes_keep_tracking_when_the_parent_resizes() {
    let mut core = Core::new();
    let mut key = None;
    let mut builds = 0;
    for width in [300., 320., 320.] {
        let mut ui = core.frame(Size::new(width, 100.), 1.);
        ui.memo("row", &Value::Null, |ui| {
            builds += 1;
            key = Some(ui.leaf_keyed(
                "panel",
                NodeSpec::row().grow_width().height(10.).track_layout(),
            ));
        });
        ui.finish();
        assert_eq!(core.layout_of(key.unwrap()).unwrap().w, width);
        assert!(rects(&core.take_pending_events()).is_empty());
    }
    assert_eq!(builds, 1);
}
