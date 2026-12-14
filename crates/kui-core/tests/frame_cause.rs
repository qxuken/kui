//! Why a frame runs (backlog F111): the reasons a frame is handed
//! (`frame_cause`), who holds an owed frame (`owed_by`, the rest of it in
//! `tests/anim.rs`), and whether a frame changed what is drawn
//! (`frame_unchanged`).

use kui_core::{
    Color, Core, Easing, FileDialog, FrameCause, InputEvent, KeyCode, KeyMods, KeyPress, NodeSpec,
    OwedBy, Size, Transition, Vec2,
};

const VIEW: Size = Size { w: 200.0, h: 100.0 };

/// One frame of a white box `w` wide; returns the cause the view read.
fn frame(core: &mut Core, w: f32) -> FrameCause {
    let mut ui = core.frame(VIEW, 1.0);
    let cause = ui.core().frame_cause();
    ui.leaf_keyed("box", NodeSpec::column().size(w, 20.0).bg(Color::WHITE));
    ui.finish();
    cause
}

/// The input the core is handed is the next frame's reason, by kind; a
/// driver's note joins it; and a frame answers everything since the last
/// one began, once.
#[test]
fn a_frame_is_handed_what_reached_the_window_since_the_last_one() {
    let mut core = Core::new();
    assert!(frame(&mut core, 10.0).is_empty(), "nothing asked");
    core.handle_input(InputEvent::CursorMoved(Vec2::new(5.0, 5.0)));
    core.handle_input(InputEvent::KeyDown(KeyPress::new(
        KeyCode::Char('a'),
        KeyMods::default(),
    )));
    core.note_frame_cause(FrameCause::WAKE | FrameCause::CARET);
    let cause = frame(&mut core, 10.0);
    assert_eq!(
        cause,
        FrameCause::POINTER_MOVE | FrameCause::KEY | FrameCause::WAKE | FrameCause::CARET
    );
    assert_eq!(
        cause.names().collect::<Vec<_>>(),
        ["pointerMove", "key", "wake", "caret"]
    );
    assert_eq!(
        format!("{cause:?}"),
        "FrameCause(pointerMove|key|wake|caret)"
    );
    // Between frames it is still the last frame's.
    assert_eq!(core.frame_cause(), cause);
    assert!(frame(&mut core, 10.0).is_empty(), "answered once");
    // Input that arrives during a build is the next frame's.
    let mut ui = core.frame(VIEW, 1.0);
    ui.core().note_frame_cause(FrameCause::RESIZE);
    assert!(ui.core().frame_cause().is_empty());
    ui.finish();
    assert_eq!(frame(&mut core, 10.0), FrameCause::RESIZE);
    assert_eq!(
        FrameCause::from_bits(u32::MAX).names().count(),
        FrameCause::ALL.len()
    );
}

/// A frame that drew what the one before drew is unchanged; one that
/// moved a quad is not. Only traced, and never the first traced frame.
#[test]
fn frame_unchanged_compares_what_two_frames_drew() {
    let mut core = Core::new();
    frame(&mut core, 10.0);
    frame(&mut core, 10.0);
    assert_eq!(core.frame_unchanged(), None, "off");
    core.set_frame_trace(true);
    frame(&mut core, 10.0);
    assert_eq!(core.frame_unchanged(), None, "nothing to compare with yet");
    frame(&mut core, 10.0);
    assert_eq!(core.frame_unchanged(), Some(true));
    frame(&mut core, 20.0);
    assert_eq!(core.frame_unchanged(), Some(false));
    frame(&mut core, 20.0);
    assert_eq!(core.frame_unchanged(), Some(true));
    core.set_frame_trace(false);
    assert_eq!(core.frame_unchanged(), None);
}

/// A frame of a 100×50 window filled by `ribbon`, four 100 px boxes
/// scrolling sideways with a 100 ms linear transition; `reveal` reveals
/// the last. Returns who held the frame, as the view read it.
fn ribbon(core: &mut Core, reveal: bool) -> OwedBy {
    let mut ui = core.frame(Size::new(100.0, 50.0), 1.0);
    let by = ui.core().owed_by().clone();
    ui.configure_root(NodeSpec::column().fill());
    let spec = NodeSpec::row()
        .fill()
        .scroll_x()
        .transition_with(Transition::ms(100.0).easing(Easing::Linear));
    let mut boxes = Vec::new();
    ui.with_keyed("ribbon", spec, |ui| {
        for i in 0..4 {
            boxes.push(ui.leaf_keyed(
                &format!("b{i}"),
                NodeSpec::column().width(100.0).grow_height(),
            ));
        }
    });
    if reveal {
        ui.reveal(boxes[3]);
    }
    ui.finish();
    by
}

/// A container easing a programmatic scroll holds the frame, by name.
#[test]
fn owed_by_names_an_easing_scroller() {
    let build = ribbon;
    let mut core = Core::new();
    core.set_frame_trace(true);
    core.set_time(0.0);
    build(&mut core, false);
    build(&mut core, true);
    assert!(core.owed().scroll);
    core.set_time(0.05);
    let by = build(&mut core, false);
    let names: Vec<_> = by.scrolls.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["ribbon"]);
    core.set_time(0.2);
    build(&mut core, false);
    let by = build(&mut core, false);
    assert!(by.scrolls.is_empty(), "landed: {by:?}");
}

/// A wheel between two frames ends a reveal's glide in the store, but
/// the frame after is still owed by the container the last layout left
/// easing, and names it: each list names what made its kind true, not
/// what is easing by the time the next frame reads (backlog RG89,
/// from the F111 regression pass).
#[test]
fn owed_by_names_the_scroller_a_wheel_stopped_between_frames() {
    let mut core = Core::new();
    core.set_frame_trace(true);
    core.set_time(0.0);
    ribbon(&mut core, false);
    ribbon(&mut core, true);
    core.set_time(0.05);
    ribbon(&mut core, false);
    assert!(core.owed().scroll, "mid-glide");
    core.handle_input(InputEvent::CursorMoved(Vec2::new(50.0, 25.0)));
    core.handle_input(InputEvent::Scroll(Vec2::new(-10.0, 0.0)));
    assert!(core.owed().scroll, "the last layout left it easing");
    let by = ribbon(&mut core, false);
    assert!(core.frame_cause().contains(FrameCause::OWED));
    let names: Vec<_> = by.scrolls.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["ribbon"]);
}

/// A driver whose view runs before its frame begins (Node's loop) takes
/// the record first: the view reads the frame it is for, that frame keeps
/// what was taken, and what arrives in between is the frame after's
/// (backlog RG81).
#[test]
fn begin_frame_cause_hands_a_view_that_runs_first_its_own_frame() {
    let mut core = Core::new();
    core.set_frame_trace(true);
    frame(&mut core, 10.0);
    core.handle_input(InputEvent::KeyDown(KeyPress::new(
        KeyCode::Char('a'),
        KeyMods::default(),
    )));
    core.request_frame();
    assert!(core.frame_cause().is_empty(), "still the last frame's");
    core.begin_frame_cause();
    // The view, run before the frame: it reads this frame's reasons and
    // the line that asked for it.
    assert_eq!(core.frame_cause(), FrameCause::KEY | FrameCause::OWED);
    let asked: Vec<_> = core
        .owed_by()
        .requests
        .iter()
        .map(|r| (r.why, r.at.file()))
        .collect();
    assert_eq!(asked, [("request_frame", file!())]);
    core.begin_frame_cause();
    assert_eq!(
        core.frame_cause(),
        FrameCause::KEY | FrameCause::OWED,
        "once"
    );
    core.note_frame_cause(FrameCause::WAKE);
    // The frame keeps what was taken.
    assert_eq!(frame(&mut core, 10.0), FrameCause::KEY | FrameCause::OWED);
    assert_eq!(core.owed_by().requests.len(), 1);
    assert_eq!(core.frame_cause(), FrameCause::KEY | FrameCause::OWED);
    // And the note is the next one's.
    assert_eq!(frame(&mut core, 10.0), FrameCause::WAKE);
}

/// kui's own doors that ask for the frame that lands them — a reveal, a
/// scroll, a focus move, a file dialog — name the app's line that called
/// them and what it called, not the line inside kui that asked (backlog
/// RG82).
#[test]
fn a_door_that_asks_for_a_frame_names_the_line_that_called_it() {
    let mut core = Core::new();
    core.set_frame_trace(true);
    fn build(core: &mut Core) -> (kui_core::Ui<'_>, kui_core::Key) {
        let mut ui = core.frame(VIEW, 1.0);
        let key = ui.leaf_keyed("box", NodeSpec::column().size(10.0, 10.0));
        (ui, key)
    }
    let (ui, key) = build(&mut core);
    ui.finish();
    // From a view, through `Ui`.
    let (mut ui, _) = build(&mut core);
    ui.reveal(key);
    ui.reveal_label("box");
    ui.focus_region(None);
    ui.focus_next();
    ui.finish();
    // Between frames, on the core: the ones that ask only there.
    core.set_scroll(key, Vec2::ZERO);
    core.set_scroll_label("box", Vec2::ZERO);
    core.focus_region_by_label("box");
    core.request_files(FileDialog::open());
    let (mut ui, _) = build(&mut core);
    let asked: Vec<_> = ui
        .core()
        .owed_by()
        .requests
        .iter()
        .map(|r| (r.why, r.at.file()))
        .collect();
    ui.finish();
    let here = file!();
    assert_eq!(
        asked,
        [
            ("reveal", here),
            ("reveal_label", here),
            ("focus_region", here),
            ("request_focus_step", here),
            ("set_scroll", here),
            ("set_scroll_label", here),
            ("focus_region_by_label", here),
            ("request_files", here),
        ]
    );
    // A stock widget's own ask is kui's, named for what it is.
    let mut ui = core.frame(VIEW, 1.0);
    kui_core::widgets::uniform_list(&mut ui, "rows", NodeSpec::column(), 10, 10.0, |_, _| {});
    ui.finish();
    let mut ui = core.frame(VIEW, 1.0);
    let asked: Vec<_> = ui.core().owed_by().requests.iter().map(|r| r.why).collect();
    ui.finish();
    // Its read of the scroller before the scroller was laid out owes the
    // same frame again, as the scroll store's own reason.
    assert_eq!(asked, ["list first frame", "resliced"]);
}

#[test]
fn drawing_digest_tracks_transform_changes() {
    let mut c = Core::new();
    c.set_frame_trace(true);
    for (angle, expected) in [(0.1, None), (0.2, Some(false)), (0.2, Some(true))] {
        let mut ui = c.frame(Size::new(640., 480.), 1.);
        ui.leaf(
            NodeSpec::column()
                .size(120., 20.)
                .bg(Color::hex(0x990000ff))
                .rotate(angle),
        );
        ui.finish();
        assert_eq!(c.frame_unchanged(), expected);
    }
}
