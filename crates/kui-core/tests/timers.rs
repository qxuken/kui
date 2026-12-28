//! Timers use the same clock and routing as a frame, with no wall-clock sleeps.

use std::{cell::Cell, rc::Rc};

use kui_core::{
    Core, EventKind, Extension, Extensions, InputEvent, Instance, Key, NodeSpec, OriginId, Size,
    Ui, UiEvent, Value, Vec2, WindowId,
};

const VIEW: Size = Size { w: 120.0, h: 80.0 };

fn msg(n: i64) -> Value {
    Value::map([("tick", Value::Int(n))])
}

fn draw(core: &mut Core, f: impl FnOnce(&mut Ui<'_>)) {
    let mut ui = core.frame(VIEW, 1.0);
    ui.configure_root(NodeSpec::column().fill());
    f(&mut ui);
    ui.finish();
}

fn ticks(events: Vec<UiEvent>) -> Vec<UiEvent> {
    events
        .into_iter()
        .filter(|e| e.event == EventKind::Timer)
        .collect()
}

#[test]
fn a_deadline_sleeps_until_due_and_replacement_changes_the_message() {
    let mut core = Core::new();
    core.env.window.id = WindowId(7);
    core.set_time(3.0);
    assert!(core.after("work", 100.0, msg(1)));
    assert!(core.at("work", 4.5, msg(2)));
    assert!(core.after("discard", 10.0, msg(3)));
    assert!(core.cancel_timer("discard"));
    assert!(!core.cancel_timer("discard"));
    assert!(!core.after("work", -1.0, msg(4)));
    assert!(!core.after("work", f64::INFINITY, msg(4)));
    assert!(!core.at("work", f64::NAN, msg(4)));
    assert!(!core.next_frame("", msg(4)));
    assert_eq!(core.next_frame_at(), Some(4.5));
    core.set_time(4.0);
    draw(&mut core, |_| {});
    assert!(!core.animating());
    assert!(ticks(core.take_pending_events()).is_empty());
    core.set_time(4.5);
    draw(&mut core, |_| {});
    assert_eq!(core.next_frame_at(), None);
    let events = ticks(core.take_pending_events());
    assert_eq!(events.len(), 1);
    let e = &events[0];
    assert_eq!(e.origin, OriginId::HOST);
    assert_eq!(e.window, WindowId(7));
    assert_eq!(e.instance, None);
    assert_eq!(e.payload, msg(2));
    draw(&mut core, |_| {});
    assert!(ticks(core.take_pending_events()).is_empty());
}

#[test]
fn next_frame_skips_the_build_in_progress_and_cancellation_releases_the_wakeup() {
    let mut core = Core::new();
    assert!(core.next_frame("outside", msg(1)));
    assert!(core.animating());
    draw(&mut core, |ui| {
        assert!(ui.next_frame("inside", msg(2)));
    });
    assert!(core.animating());
    let events = ticks(core.take_pending_events());
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].payload, msg(1));
    draw(&mut core, |_| {});
    let events = ticks(core.handle_input(InputEvent::CursorMoved(Vec2::new(1., 1.))));
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].payload, msg(2));
    assert!(ticks(core.take_pending_events()).is_empty());
    assert!(!core.animating());
    draw(&mut core, |ui| {
        ui.next_frame("inside", msg(3));
        assert!(ui.cancel_timer("inside"));
    });
    assert!(!core.animating());
}

#[test]
fn host_and_two_fills_own_their_timers_even_without_nodes() {
    let mut core = Core::new();
    let left = Key::ROOT.str("left");
    let right = Key::ROOT.str("right");
    for turn in 0..2 {
        draw(&mut core, |ui| {
            if turn == 0 {
                ui.next_frame("same", msg(1));
            }
            for (key, value) in [(left, 2), (right, 3)] {
                let slot = Instance {
                    name: "tile",
                    namespace: "demo",
                    key,
                    params: &Value::Null,
                    slot: None,
                };
                ui.core().fill(&slot, OriginId(2), |ui| {
                    if turn == 0 {
                        ui.next_frame("same", msg(value));
                    } else if key == right {
                        assert!(ui.cancel_timer("same"));
                    }
                });
            }
        });
    }
    let events = ticks(core.take_pending_events());
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].origin, OriginId::HOST);
    assert_eq!(events[0].instance, None);
    assert_eq!(events[1].origin, OriginId(2));
    assert_eq!(events[1].instance, Some(left));
    assert_eq!(events[1].payload, msg(2));
}

struct Alarm {
    components: [String; 2],
    views: Rc<Cell<u32>>,
}

impl Extension for Alarm {
    fn name(&self) -> &str {
        "demo"
    }
    fn components(&self) -> &[String] {
        &self.components
    }
    fn view(&mut self, slot: &Instance<'_>, ui: &mut Ui<'_>) -> Result<(), String> {
        self.views.set(self.views.get() + 1);
        if slot.name == "alarm" && self.views.get() == 1 {
            ui.after("work", 500., msg(1));
        }
        ui.leaf(NodeSpec::row().size(10., 10.));
        Ok(())
    }
    fn on_event(&mut self, _: &UiEvent) -> Vec<Value> {
        Vec::new()
    }
}

fn rig() -> (Core, Extensions, Rc<Cell<u32>>) {
    let mut exts = Extensions::new();
    let views = Rc::new(Cell::new(0));
    exts.push_as(
        "demo",
        Box::new(Alarm {
            components: ["alarm".into(), "other".into()],
            views: views.clone(),
        }),
    )
    .unwrap();
    (Core::new(), exts, views)
}

fn place(core: &mut Core, exts: &mut Extensions, name: &str, time: f64) {
    core.set_time(time);
    let mut ui = core.frame_with(VIEW, 1.0, exts);
    ui.configure_root(NodeSpec::column().fill());
    if !name.is_empty() {
        ui.component(name, &Value::map([("key", Value::str("position"))]));
    }
    ui.finish();
}

#[test]
fn replay_does_not_restart_the_delay_or_require_a_clock_read() {
    let (mut core, mut exts, views) = rig();
    for t in [10.0, 10.25, 10.5] {
        place(&mut core, &mut exts, "demo/alarm", t);
    }
    assert_eq!(views.get(), 1);
    let events = ticks(core.take_pending_events());
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].payload, msg(1));
    assert_eq!(events[0].instance, Some(events[0].key));
    assert_eq!(core.next_frame_at(), None);
}

#[test]
fn unmount_or_a_different_component_at_the_same_key_drops_even_an_undrained_timer() {
    for replacement in ["", "demo/other"] {
        for ready in [false, true] {
            let (mut core, mut exts, _) = rig();
            place(&mut core, &mut exts, "demo/alarm", 10.0);
            assert_eq!(core.next_frame_at(), Some(10.5));
            if ready {
                place(&mut core, &mut exts, "demo/alarm", 10.5);
            }
            place(&mut core, &mut exts, replacement, 10.5);
            assert_eq!(core.next_frame_at(), None);
            place(&mut core, &mut exts, "demo/alarm", 11.0);
            assert!(ticks(core.take_pending_events()).is_empty());
        }
    }
}

#[test]
fn a_memo_replaces_its_nested_component_on_replay_without_retiring_the_timer() {
    use kui_core::{Color, Keyframe, Transition};

    let (mut core, mut exts, views) = rig();
    let mut builds = 0;
    let mut build = |core: &mut Core, at| {
        core.set_time(at);
        let mut ui = core.frame_with(VIEW, 1., &mut exts);
        ui.configure_root(NodeSpec::column().fill());
        ui.memo("outer", &Value::Null, |ui| {
            builds += 1;
            ui.component("demo/alarm", &Value::Null);
        });
        // A cycle allows a driver to skip the entire build between deadlines.
        ui.leaf(
            NodeSpec::row()
                .size(8., 8.)
                .bg(Color::hex(0x000000ff))
                .transition_with(Transition::ms(1000.))
                .keyframes(vec![Keyframe::default().at(0.5).bg(Color::WHITE)]),
        );
        ui.finish();
    };
    build(&mut core, 2.0);
    assert!(!core.reframe(VIEW, 1.0));
    build(&mut core, 2.1);
    core.set_time(2.2);
    assert!(core.reframe(VIEW, 1.0));
    assert_eq!(core.next_frame_at(), Some(2.5));
    build(&mut core, 2.5);
    assert_eq!(builds, 1);
    assert_eq!(
        views.get(),
        2,
        "the child keeps its own fill on the memo's first replay"
    );
    let events = ticks(core.take_pending_events());
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].payload, msg(1));
}

#[test]
fn children_schedule_for_the_placer_even_beneath_a_nested_fill() {
    let mut core = Core::new();
    let outer = Instance {
        name: "outer",
        namespace: "demo",
        params: &Value::Null,
        key: Key::ROOT.str("outer"),
        slot: None,
    };
    for turn in 0..2 {
        draw(&mut core, |ui| {
            ui.fill(OriginId(4), &outer, |ui| {
                ui.component_by(
                    "demo/inner",
                    &Value::Null,
                    |_, ui| {
                        if turn == 0 {
                            ui.next_frame("same", msg(1));
                        }
                    },
                    |_, ui| {
                        ui.children("");
                        if turn == 0 {
                            ui.next_frame("same", msg(2));
                        }
                    },
                );
            });
        });
    }
    let events = ticks(core.take_pending_events());
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].instance, Some(outer.key));
    assert_eq!(events[0].payload, msg(1));
    assert_ne!(events[1].instance, Some(outer.key));
    assert_eq!(events[1].payload, msg(2));
    assert!(events.iter().all(|ev| ev.origin == OriginId(4)));
}
