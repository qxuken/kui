//! Warm CPU workloads. Use cargo xtask audit-cost at the repository root.
//! Count requested bytes on the driving thread, excluding the sample storage.
use kui_core::{
    Color, Core, EditKey, EditOptions, InputEvent, Keyframe, NodeSpec, Size, Span, TextStyle,
    Transition, Vec2,
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    hint::black_box,
    time::Instant,
};

struct Meter;
thread_local! {
    static COUNTS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}
fn count(bytes: usize) {
    COUNTS.with(|v| {
        let (c, b) = v.get();
        v.set((c + 1, b + bytes))
    });
}
// SAFETY: no allocation in count, and each operation forwards the original
// pointer, layout and size unchanged to the system allocator.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, n: usize) -> *mut u8 {
        count(n);
        unsafe { System.realloc(p, layout, n) }
    }
}
#[global_allocator]
static M: Meter = Meter;

fn sample(name: &str, mut f: impl FnMut(usize)) {
    let mut times = [0u128; 101];
    let mut allocs = [0; 101];
    let mut bytes = [0; 101];
    for i in 0..8 {
        f(i);
    }
    for i in 0..times.len() {
        COUNTS.set((0, 0));
        let t = Instant::now();
        f(i + 8);
        times[i] = t.elapsed().as_nanos();
        (allocs[i], bytes[i]) = COUNTS.get();
    }
    times.sort_unstable();
    allocs.sort_unstable();
    bytes.sort_unstable();
    println!(
        "{name} {} {} {} {} {}",
        times[50], times[95], times[99], allocs[50], bytes[50]
    );
}

fn main() {
    println!(
        "bytes NodeSpec={} EventSpec={} AccessRun={} Quad={} Instance={}",
        size_of::<NodeSpec>(),
        size_of::<kui_core::spec::EventSpec>(),
        size_of::<kui_core::access::AccessRun>(),
        size_of::<kui_core::Quad>(),
        size_of::<kui_core::gpu::Instance>(),
    );
    println!("workload median_ns p95_ns p99_ns allocations bytes");
    for case in ["plain", "click", "number", "label", "resize"] {
        let mut c = Core::new();
        sample(case, |i| {
            let w = if case == "resize" && i % 2 == 0 {
                720.
            } else {
                800.
            };
            let mut ui = c.frame(Size::new(w, 600.), 1.);
            ui.configure_root(NodeSpec::column().fill());
            for row in 0..100 {
                ui.with_indexed(row, NodeSpec::row().grow_width().height(12.), |ui| {
                    for col in 0..100 {
                        let spec = NodeSpec::column().size(8., 12.).bg(Color::WHITE);
                        match case {
                            "label" if col % 10 == 0 => {
                                ui.text_in_indexed(col, spec, "OK", TextStyle::new(10.))
                            }
                            "click" => ui.leaf_indexed(col, spec.on_click("open")),
                            "number" => ui.leaf_indexed(col, spec.on_click(col as i64)),
                            _ => ui.leaf_indexed(col, spec),
                        };
                    }
                });
            }
            ui.finish();
            black_box(c.drawn().0.quads.len());
        });
        if case == "click" {
            sample("pointer", |i| {
                black_box(c.handle_input(InputEvent::CursorMoved(Vec2::new(
                    10.,
                    (i % 50) as f32 * 12.,
                ))));
            });
        }
    }
    // Kawoosh's scroll probe hashes 34 rows and 741 spans per frame.
    // Prepare the highlighted rows outside the timer to isolate cache hits.
    let names: Vec<_> = (0..34).map(|i| format!("item_{i}")).collect();
    let rows: Vec<_> = names
        .iter()
        .map(|name| {
            [
                "fn",
                " ",
                name.as_str(),
                "(",
                "x",
                ": ",
                "u32",
                ")",
                " -> ",
                "u32",
                " { ",
                "x",
                " + ",
                "1",
                " + ",
                "2",
                " + ",
                "3",
                " + ",
                "4",
                " ",
                "}",
            ]
            .map(|token| {
                Span::new(token).color(if token == "u32" {
                    Color::WHITE
                } else {
                    Color::BLACK
                })
            })
        })
        .collect();
    let mut rich = Core::new();
    sample("rich_rows", |_| {
        let mut ui = rich.frame(Size::new(1100., 760.), 1.);
        for row in &rows {
            ui.rich_text(row, TextStyle::new(14.).mono());
        }
        ui.finish();
        black_box(rich.drawn().0.quads.len());
    });
    let mut cycles = Core::new();
    sample("nested_cycles", |i| {
        cycles.set_time(i as f64 * 0.01);
        let mut ui = cycles.frame(Size::new(100., 100.), 1.);
        ui.configure_root(NodeSpec::column().fill().clip());
        ui.leaf_keyed("spacer", NodeSpec::column().size(10., 200.));
        for k in 0..256 {
            ui.open_indexed(
                k,
                NodeSpec::column()
                    .size(10., 10.)
                    .bg(Color::WHITE)
                    .transition_with(Transition::ms(800.))
                    .keyframes(vec![Keyframe::default().at(0.5).bg(Color::BLACK)]),
            );
        }
        for _ in 0..256 {
            ui.close();
        }
        ui.finish();
        assert!(!cycles.owed().cycle, "frame {i}");
    });
    let mut c = Core::new();
    let text = "one two three four five six seven eight nine ten\n".repeat(10000);
    let editor = |c: &mut Core| {
        let mut ui = c.frame(Size::new(900., 600.), 1.);
        ui.configure_root(NodeSpec::column().fill().scroll_y());
        ui.text_edit(
            "doc",
            &text,
            &EditOptions {
                multiline: true,
                autofocus: true,
                ..Default::default()
            },
            NodeSpec::column().grow_width(),
        );
        ui.finish();
    };
    sample("editor", |_| editor(&mut c));
    sample("access_100", |_| {
        for _ in 0..100 {
            black_box(c.access_tree().hash);
        }
    });
    sample("edit", |_| {
        black_box(c.handle_input(InputEvent::Commit("a".into())));
        editor(&mut c);
    });
    sample("undo_redo", |_| {
        for key in [EditKey::Undo, EditKey::Redo] {
            black_box(c.handle_input(InputEvent::Key(key, Default::default())));
            editor(&mut c);
        }
    });
    sample("edit_access", |_| {
        black_box(c.handle_input(InputEvent::Commit("a".into())));
        editor(&mut c);
        black_box(c.access_tree().hash);
    });
}
