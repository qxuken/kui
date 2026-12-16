//! Count warm allocation requests during memo refill or frame completion.
//! Exclude view construction unless it is part of the operation under test.
use kui_core::{Core, FillAnswer, InputEvent, NodeSpec, Size, Value, Vec2};

#[path = "support/allocations.rs"]
mod allocations;
use allocations::requests;

const VIEW: Size = Size { w: 640.0, h: 480.0 };

fn message(index: i64) -> Value {
    Value::map([("action", Value::str("select")), ("row", Value::Int(index))])
}

#[test]
fn refilling_nested_memos_reuses_ops_reads_and_deps() {
    let mut core = Core::new();
    for revision in 0..5 {
        let mut ui = core.frame(VIEW, 1.0);
        let deps = message(revision);
        let before = requests();
        let answer = ui.memo("table", &deps, |ui| {
            for i in 0..64 {
                ui.memo_indexed(i, &deps, |ui| {
                    std::hint::black_box(ui.focused());
                });
            }
        });
        let allocated = requests() - before;
        ui.finish();
        if revision >= 2 {
            assert_eq!(answer, FillAnswer::Params);
            assert_eq!(allocated, 0);
        }
    }
}

fn emit(mapped: bool) -> usize {
    let mut core = Core::new();
    let mut allocated = 0;
    for revision in 0..4 {
        let mut ui = core.frame(VIEW, 1.0);
        let payload = || {
            if mapped {
                message(revision)
            } else {
                Value::Int(revision)
            }
        };
        ui.with(
            NodeSpec::column()
                .fill()
                .on_drop(payload())
                .on_context_menu(payload()),
            |ui| {
                for _ in 0..24 {
                    ui.leaf(NodeSpec::row().size(30., 4.));
                    ui.leaf(
                        NodeSpec::row()
                            .size(30., 4.)
                            .on_click(payload())
                            .on_drag(payload())
                            .on_key(payload())
                            .on_hover(payload()),
                    );
                }
            },
        );
        let before = requests();
        ui.finish();
        allocated = requests() - before;
    }
    allocated
}

#[test]
fn warm_hit_messages_cost_no_more_requests_than_integers() {
    assert_eq!(emit(false), emit(true));
}

#[test]
fn changing_owners_and_removing_regions_cannot_reuse_old_events() {
    let mut core = Core::new();
    for (owner, rows, revision) in [("left", 4, 1), ("right", 1, 2), ("left", 3, 3)] {
        let mut ui = core.frame(VIEW, 1.0);
        let key = ui.child_key(owner);
        ui.with_keyed(
            owner,
            NodeSpec::column()
                .size(100., 20. * rows as f32)
                .on_drop(message(revision)),
            |ui| {
                for i in 0..rows {
                    ui.leaf(
                        NodeSpec::row()
                            .size(100., 20.)
                            .on_click(message(revision + i)),
                    );
                }
            },
        );
        ui.finish();
        let drop_at = |y| InputEvent::DropFiles {
            paths: Vec::new(),
            at: Vec2::new(10., y),
        };
        let events = core.handle_input(drop_at(10.));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].key, key);
        assert_eq!(events[0].payload.get_int("row"), Some(revision));
        assert!(
            core.handle_input(drop_at(20. * rows as f32 + 5.))
                .is_empty()
        );
    }
}

#[test]
fn moving_tracked_table_reuses_column_storage_and_builds_no_payloads() {
    let mut core = Core::new();
    for step in 0..6 {
        let mut ui = core.frame(VIEW, 1.);
        ui.with(NodeSpec::table().width(320. + step as f32), |ui| {
            for _ in 0..11 {
                ui.with(NodeSpec::row().grow_width().track_layout(), |ui| {
                    for i in 0..4 {
                        let cell = NodeSpec::column().grow_width().height(10.).track_layout();
                        ui.leaf(if i == 0 { cell.max_width(30.) } else { cell });
                    }
                });
            }
        });
        let before = requests();
        ui.finish();
        let allocated = requests() - before;
        if step >= 2 {
            assert_eq!(allocated, 0);
            assert!(core.owed().requested);
            assert!(core.take_pending_events().is_empty());
        }
    }
}

#[test]
fn warm_memo_reuses_declared_boxes_and_text_on_refill_and_replay() {
    use kui_core::{Span, TextStyle};
    let mut core = Core::new();
    let style = TextStyle::new(14.);
    let spans = [Span::new("one"), Span::new("two").bold()];
    for frame in 0..10 {
        // Measure recording and replay, excluding the app's own declarations.
        let spec = NodeSpec::column()
            .label("column")
            .on_click(message(frame))
            .hover_bg(kui_core::Color::hex(0x123456ff));
        let mut ui = core.frame(VIEW, 1.);
        let revision = if frame < 5 { frame } else { 4 };
        let before = requests();
        let answer = ui.memo("cell", &Value::Int(revision), |ui| {
            ui.with(spec, |ui| {
                ui.text("caption", style);
                ui.rich_text(&spans, style);
            });
        });
        let count = requests() - before;
        ui.finish();
        if frame >= 2 && frame != 5 {
            assert_eq!(answer.replayed(), frame > 5);
            assert_eq!(count, 0, "frame {frame}: {answer:?}");
        }
    }
}

#[test]
fn path_hash_uses_no_temporary_heap_buffer() {
    use kui_core::{PathOp, path::hash_ops};
    let ops = [
        PathOp::MoveTo(Vec2::new(2., 1.)),
        PathOp::LineTo(Vec2::new(0., 3.)),
        PathOp::Close,
    ];
    let mut wire = Vec::new();
    for op in &ops {
        op.write(&mut wire);
    }
    let expected = wire
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3)
        });
    let before = requests();
    let hash = hash_ops(std::hint::black_box(&ops));
    assert_eq!(requests() - before, 0);
    assert_eq!(hash, expected);
}
