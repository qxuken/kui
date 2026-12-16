//! A list whose rows move, change their handlers or disappear. Drive the
//! same history twice, once replaying unchanged rows and once forcing each
//! memo to refill. The keys and the previous frame are equal in both views.
use crate::reuse::Kept;
use kui_core::{
    Color, Core, InputEvent, Keyframe, Message, NodeSpec, Role, Size, Span, TextStyle, Transition,
    Value, Vec2,
};

thread_local! {
    static KEPT: Kept<()> = const { Kept::new() };
}

#[derive(Debug, PartialEq, Message)]
#[message(crate = "kui_core")]
enum Action {
    Pick { row: u64 },
    Move { index: u64, name: String },
}

fn action(row: u64, revision: u8) -> Action {
    if revision & 1 == 0 {
        Action::Pick { row }
    } else {
        Action::Move {
            index: row,
            name: format!("row {row}/{revision}"),
        }
    }
}

// Each triple describes the visible rows, their declarations and the
// viewport. Repeat the last frame to exercise replay even on short inputs.
pub fn run(data: &[u8]) {
    drive(data, None);
}

/// Record each frame for the fresh vs kept session test.
pub fn trace(data: &[u8]) -> Vec<String> {
    let mut lines = Vec::new();
    drive(data, Some(&mut lines));
    lines
}

fn drive(data: &[u8], mut trace: Option<&mut Vec<String>>) {
    if data.len() < 3 {
        return;
    }
    KEPT.with(|kept| {
        let (mut replay, ()) = kept.core(|_| ());
        let mut refill = Core::new_in(replay.session());
        let steps = data[..data.len().min(36)].as_chunks::<3>().0;
        let mut frames = steps.iter().chain(steps.last()).enumerate().peekable();
        // The first call opts into recording. Further calls are only
        // valid when the view, including row order, is unchanged.
        let mut may_reframe = true;
        while let Some((step, bytes)) = frames.next() {
            let [mask, revision, width] = *bytes;
            let size = Size::new(80. + width as f32, 128.);
            let mut rows = (0..4u64)
                .filter(|i| mask & (1 << i) != 0)
                .collect::<Vec<_>>();
            if mask & 16 != 0 {
                rows.reverse();
            }
            let build = |core: &mut Core, deps: Value| {
                let mut ui = core.frame(size, 1.);
                ui.configure_root(NodeSpec::column().fill());
                for &row in &rows {
                    ui.memo_indexed(row, &deps, |ui| {
                        let label = format!("row {row}/{revision}");
                        let mut spec = NodeSpec::row()
                            .grow_width()
                            .height(28.)
                            .role(Role::Button)
                            .label(label.as_str())
                            .on_drop(action(row, revision));
                        if revision & 2 != 0 {
                            spec = spec.track_layout();
                        }
                        if revision & 4 != 0 {
                            spec = spec.on_layout(action(row, revision));
                        }
                        if revision & 8 != 0 {
                            spec = spec
                                .description("Open")
                                .value_text(label.as_str())
                                .on_click(action(row, revision))
                                .bg(Color::WHITE);
                        }
                        ui.with_keyed("button", spec, |ui| {
                            let style = TextStyle::new(12.);
                            if revision & 16 != 0 {
                                ui.rich_text(&[Span::new("→ ").bold(), Span::new(&label)], style);
                            } else {
                                ui.text(&label, style);
                            }
                        });
                    });
                }
                if revision & 32 != 0 {
                    ui.leaf_keyed(
                        "pulse",
                        NodeSpec::row()
                            .size(10., 10.)
                            .bg(Color::WHITE)
                            .transition_with(Transition::ms(1000.))
                            .keyframes(vec![
                                Keyframe::default().at(0.5).bg(Color::hex(0x000000ff)),
                            ]),
                    );
                }
                ui.finish();
            };
            let now = step as f64 / 60.;
            replay.set_time(now);
            refill.set_time(now);
            let reframed = may_reframe && replay.reframe(size, 1.);
            if !reframed {
                build(&mut replay, Value::Int(revision.into()));
            }
            build(&mut refill, Value::Int(step as i64));
            let events = replay.take_pending_events();
            let access = replay.access_tree().hash;
            let paint = crate::reuse::paint(&mut replay);
            assert_eq!(events, refill.take_pending_events());
            assert_eq!(access, refill.access_tree().hash);
            assert_eq!(paint, crate::reuse::paint(&mut refill));
            if let Some(lines) = trace.as_deref_mut() {
                lines.push(format!("reframed={reframed} {events:?} {access} {paint}"));
            }
            // Input itself rules out an animation-only frame. Probe the
            // handlers at the end of each run of identical declarations.
            may_reframe = frames.peek().is_some_and(|(_, next)| *next == bytes);
            if may_reframe {
                continue;
            }
            // Also check both implementations against the logical row, so
            // reusing a stale handler in both trees cannot pass unnoticed.
            for index in 0..=rows.len() {
                let y = index as f32 * 28. + 8.;
                let drop_at = || InputEvent::DropFiles {
                    paths: Vec::new(),
                    at: Vec2::new(8., y),
                };
                let events = replay.handle_input(drop_at());
                assert_eq!(events, refill.handle_input(drop_at()));
                let Some(&row) = rows.get(index) else {
                    assert!(events.is_empty());
                    continue;
                };
                assert_eq!(events.len(), 1);
                assert_eq!(events[0].message::<Action>(), Some(action(row, revision)));
                if revision & 6 != 0 {
                    let key = events[0].key;
                    let rect = replay.layout_of(key).unwrap();
                    assert_eq!(Some(rect), refill.layout_of(key));
                    assert_eq!((rect.y, rect.w), (y - 8., size.w));
                }
            }
        }
        drop(refill);
        kept.done(replay, (), false);
    });
}
