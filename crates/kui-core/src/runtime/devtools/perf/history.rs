//! Live history layout regression and a deterministic release-mode timing probe.
use super::*;
use crate::{
    Core, Size, gpu,
    perf::{PerfClock, PerfHost},
    stats::FrameSample,
};
use std::{cell::Cell, hint::black_box, rc::Rc, time::Instant};

fn history() -> Vec<Phases> {
    (0..LIVE_FRAMES)
        .map(|i| Phases {
            handler: 500,
            build: 600 + 50 * i as u64,
            devtools: 400,
            layout: 1200,
            emit: 800,
            render: 1800,
            wait: 6000,
        })
        .collect()
}

/// The previous layout as a reference for the canvas and a repeatable
/// baseline. The three trailing rows reserve the recording's marker area.
fn node_chart(ui: &mut Ui<'_>, t: &Theme, bars: &[Phases], budget: u64) {
    chart(ui, t, budget, |ui, per_us| {
        ui.with_keyed(
            LIVE_KEY,
            NodeSpec::row()
                .fill()
                .pad_xy(BARS_PAD, 4.)
                .main_align(Align::End)
                .cross_align(Align::End),
            |ui| {
                for _ in bars.len()..LIVE_FRAMES {
                    ui.leaf(NodeSpec::row().grow_width().min_width(1.));
                }
                for phases in &bars[bars.len().saturating_sub(LIVE_FRAMES)..] {
                    ui.with(
                        NodeSpec::column()
                            .grow_width()
                            .min_width(1.)
                            .grow_height()
                            .main_align(Align::End)
                            .radius(1.)
                            .role(crate::access::Role::None),
                        |ui| {
                            for (c, h) in stack(t, phases, per_us) {
                                ui.leaf(NodeSpec::row().grow_width().height(h).bg(c));
                            }
                            for _ in 0..3 {
                                ui.leaf(NodeSpec::row().grow_width().height(2.));
                            }
                        },
                    );
                }
            },
        );
    });
}

#[test]
fn live_history_matches_the_row_on_fill_resize_and_rollover() {
    let t = Theme::dark();
    let mut bars = history();
    bars[0] = Phases::default();
    bars[1].build = 100_000;
    bars.push(Phases::default());
    let mut old = Core::new();
    let mut new = Core::new();
    for (n, w, scale) in [
        (0, 340., 1.),
        (1, 340., 1.),
        (2, 311., 2.),
        (120, 368., 1.5),
        (121, 942., 2.),
    ] {
        for (core, draw) in [
            (
                &mut old,
                node_chart as fn(&mut Ui<'_>, &Theme, &[Phases], u64),
            ),
            (&mut new, live_chart),
        ] {
            let mut ui = core.frame(Size::new(w, 78.), scale);
            draw(&mut ui, &t, &bars[..n], 16_000);
            ui.finish();
        }
        let a = old.output().0;
        let b = new.output().0;
        assert_eq!(a.quads.len(), b.quads.len());
        for (x, y) in a.quads.iter().zip(&b.quads) {
            assert_eq!(
                gpu::instance_of(x, &a.clips, &a.textures),
                gpu::instance_of(y, &b.clips, &b.textures),
                "history length {n}"
            );
        }
    }
}

// The measured code must not change the history it measures.
struct Clock(Cell<u64>);
impl PerfClock for Clock {
    fn now_us(&self) -> u64 {
        self.0.replace(self.0.get() + 500)
    }
}

#[test]
#[ignore = "timing probe, run with --release --ignored --nocapture"]
#[allow(
    clippy::disallowed_methods,
    reason = "benchmark wall time independently of the synthetic frame clock"
)]
fn live_history_cost() {
    const WARM: usize = 240;
    const RUN: usize = 1000;
    for case in ["row", "strip", "docked"] {
        let docked = case == "docked";
        let mut core = Core::new();
        let theme = Theme::dark();
        let mut bars = history();
        let size = if docked {
            core.supply_perf_host(PerfHost::new(Some(Rc::new(Clock(Cell::new(0)))), None));
            core.set_devtools(true);
            core.set_devtools_dock(super::super::Dock::Right);
            assert!(core.set_devtools_tab("perf"));
            Size::new(1280., 800.)
        } else {
            Size::new(368., 78.)
        };
        let mut samples = Vec::with_capacity(RUN);
        let mut packed = Vec::new();
        for i in 0..WARM + RUN {
            bars.rotate_left(1);
            let start = Instant::now();
            let mut ui = core.frame(size, 2.);
            if docked {
                ui.leaf(NodeSpec::row().fill());
                ui.request_frame();
            } else if case == "row" {
                node_chart(&mut ui, &theme, &bars, 16_666);
            } else {
                live_chart(&mut ui, &theme, &bars, 16_666);
            }
            ui.finish();
            let list = core.output().0;
            packed.clear();
            packed.extend(
                list.quads
                    .iter()
                    .map(|q| gpu::instance_of(q, &list.clips, &list.textures)),
            );
            black_box(&packed);
            let elapsed = start.elapsed().as_secs_f64() * 1e6;
            if i >= WARM {
                samples.push(elapsed);
            }
            if docked {
                core.push_frame_sample(FrameSample {
                    render_ms: 1. + (i % 20) as f32 * 0.1,
                    wait_ms: 3.,
                    ..Default::default()
                });
            }
        }
        assert!(core.key_of(LIVE_KEY).is_some());
        assert!(packed.len() >= LIVE_FRAMES);
        if docked {
            assert!(core.perf_measuring());
        } else {
            assert_eq!(packed.len(), LIVE_FRAMES * 7 + 2);
        }
        samples.sort_unstable_by(f64::total_cmp);
        println!(
            "{}: {} nodes, {} quads, p50 {:.2} us, p95 {:.2} us",
            case,
            core.tree.len(),
            packed.len(),
            samples[RUN / 2],
            samples[RUN * 95 / 100]
        );
    }
}
